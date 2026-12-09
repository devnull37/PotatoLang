"""Model adapters for the agent benchmark.

An adapter turns a prompt into a completion. The runner only needs `complete()`.

Built in:
  dummy            python: returns the task's ref.py. ptl: returns a tiny wrong program
                   (exercises the failure + repair path).
  dummy:repair     like dummy, but round 0 returns broken code and later rounds the ref
                   (python), so the repair loop is exercised end to end.
  cmd              shells out to a CLI. The command template comes from $BENCH_CMD
                   (or `cmd:<template>`). See CmdAdapter for placeholders.

Add your own: subclass Adapter, register it in ADAPTERS.
"""
from __future__ import annotations

import json
import os
import shlex
import subprocess
import tempfile
import time
from dataclasses import dataclass, field
from pathlib import Path


@dataclass
class Completion:
    text: str
    prompt_tokens: int
    completion_tokens: int
    latency_s: float
    tokens_estimated: bool = False   # True when the backend gave no usage numbers
    cost_usd: float | None = None
    raw: dict = field(default_factory=dict)  # small backend-specific extras (never the full stdout)
    error: str | None = None


def estimate_tokens(text: str) -> int:
    """Rough fallback (about 4 characters per token). Only used when the backend reports nothing."""
    return max(1, round(len(text) / 4))


@dataclass
class Request:
    prompt: str          # the full prompt for this round (stateless: includes earlier rounds)
    lang: str            # "python" | "ptl"
    task_id: str
    task_path: Path
    round: int           # 0 = first try, 1..3 = repairs
    workdir: Path        # a scratch directory the adapter may use as cwd


class Adapter:
    name = "base"

    def complete(self, req: Request) -> Completion:  # pragma: no cover - interface
        raise NotImplementedError


# --------------------------------------------------------------------------- dummy

class DummyAdapter(Adapter):
    """Self-test adapter. Never calls a model."""

    def __init__(self, mode: str = ""):
        self.mode = mode
        self.name = "dummy" + (f":{mode}" if mode else "")

    def complete(self, req: Request) -> Completion:
        t0 = time.monotonic()
        if req.lang == "python":
            code = (req.task_path / "ref.py").read_text(encoding="utf-8")
            if self.mode == "repair" and req.round == 0:
                code = "import sys\nprint('not the answer')\n"
            text = f"Here is the program.\n\n```python\n{code}```\n"
        else:
            if self.mode == "repair" and req.round == 0:
                code = 'say (1 +\n'                      # a syntax error: exercises check --json
            else:
                code = 'say "I am a potato"\n'          # runs, but gives the wrong output
            text = f"```ptl\n{code}```\n"
        return Completion(text, estimate_tokens(req.prompt), estimate_tokens(text),
                          time.monotonic() - t0, tokens_estimated=True)


# --------------------------------------------------------------------------- CLI command

def _find_usage(obj) -> tuple[int | None, int | None, float | None]:
    """Search a JSON value for token usage; returns (prompt, completion, cost)."""
    pin = pout = None
    cost = None

    def walk(o):
        nonlocal pin, pout, cost
        if isinstance(o, dict):
            u = o.get("usage")
            if isinstance(u, dict):
                i = sum(int(u.get(k) or 0) for k in ("input_tokens", "prompt_tokens",
                                                       "cache_creation_input_tokens", "cache_read_input_tokens",
                                                       "cached_input_tokens") if isinstance(u.get(k), (int, float)))
                # codex reports cached_input_tokens as a subset of input_tokens: do not double count
                if "cached_input_tokens" in u and "input_tokens" in u:
                    i -= int(u.get("cached_input_tokens") or 0)
                out = int(u.get("output_tokens") or u.get("completion_tokens") or 0)
                if i or out:
                    pin = (pin or 0) + i
                    pout = (pout or 0) + out
            for k in ("total_cost_usd", "cost_usd", "cost"):
                if isinstance(o.get(k), (int, float)):
                    cost = float(o[k])
            for k, v in o.items():
                if k != "usage":
                    walk(v)
        elif isinstance(o, list):
            for v in o:
                walk(v)

    walk(obj)
    return pin, pout, cost


def _find_text(obj) -> str | None:
    """Best-effort: the final assistant text inside a JSON value."""
    if isinstance(obj, dict):
        for k in ("result", "response", "content", "text", "message", "output"):
            v = obj.get(k)
            if isinstance(v, str) and v.strip():
                return v
        for k in ("item", "message", "part", "data"):
            if k in obj:
                t = _find_text(obj[k])
                if t:
                    return t
    if isinstance(obj, list):
        for v in reversed(obj):
            t = _find_text(v)
            if t:
                return t
    return None


def parse_cli_output(stdout: str) -> tuple[str, int | None, int | None, float | None]:
    """Understands plain text, one JSON object (claude -p --output-format json) or JSON lines
    (codex exec --json, opencode run --format json). Returns (text, prompt_tok, completion_tok, cost)."""
    s = stdout.strip()
    if not s:
        return "", None, None, None
    try:
        obj = json.loads(s)
        text = _find_text(obj)
        pin, pout, cost = _find_usage(obj)
        return (text if text is not None else s), pin, pout, cost
    except json.JSONDecodeError:
        pass
    objs = []
    for line in s.splitlines():
        line = line.strip()
        if line.startswith("{"):
            try:
                objs.append(json.loads(line))
            except json.JSONDecodeError:
                pass
    if objs and len(objs) >= len([ln for ln in s.splitlines() if ln.strip()]) * 0.5:
        # final text: last agent message-like object; joined text parts as a fallback
        text = None
        for o in reversed(objs):
            t = _find_text(o)
            if t:
                text = t
                break
        pin, pout, cost = _find_usage(objs)
        return (text if text is not None else s), pin, pout, cost
    return s, None, None, None


class CmdAdapter(Adapter):
    """Run a shell command per model call.

    Template (from $BENCH_CMD, or `cmd:<template>`), placeholders:
      {prompt_file}   path of a file holding the prompt
      {prompt}        the prompt, shell-quoted
      {output_file}   a path; if the template uses it, the reply is read from that file
      {workdir}       scratch directory (also the command's cwd)
    If neither {prompt} nor {prompt_file} appears, the prompt is sent on stdin.

    Examples:
      BENCH_CMD='claude -p --output-format json --model sonnet'
      BENCH_CMD='codex exec --json --skip-git-repo-check -o {output_file} -'
      BENCH_CMD='opencode run --format json -m opencode/some-model "$(cat {prompt_file})"'
    Model label: $BENCH_MODEL_NAME (default: first word(s) of the template).
    Timeout: $BENCH_MODEL_TIMEOUT seconds (default 900).
    """

    def __init__(self, template: str | None = None, label: str | None = None):
        self.template = template or os.environ.get("BENCH_CMD")
        if not self.template:
            raise SystemExit("cmd adapter: set BENCH_CMD (a command template) or use cmd:<template>")
        self.name = label or os.environ.get("BENCH_MODEL_NAME") or " ".join(shlex.split(self.template)[:2])
        self.timeout = float(os.environ.get("BENCH_MODEL_TIMEOUT", "900"))

    def complete(self, req: Request) -> Completion:
        wd = req.workdir
        wd.mkdir(parents=True, exist_ok=True)
        pfile = wd / f"prompt_r{req.round}.txt"
        ofile = wd / f"reply_r{req.round}.txt"
        pfile.write_text(req.prompt, encoding="utf-8")
        tpl = self.template
        cmd = (tpl.replace("{prompt_file}", shlex.quote(str(pfile)))
                  .replace("{output_file}", shlex.quote(str(ofile)))
                  .replace("{workdir}", shlex.quote(str(wd)))
                  .replace("{prompt}", shlex.quote(req.prompt)))
        use_stdin = "{prompt}" not in tpl and "{prompt_file}" not in tpl
        t0 = time.monotonic()
        err = None
        try:
            io = {"input": req.prompt.encode("utf-8")} if use_stdin else {"stdin": subprocess.DEVNULL}
            p = subprocess.run(cmd, shell=True, cwd=wd, capture_output=True, timeout=self.timeout, **io)
            stdout = p.stdout.decode("utf-8", "replace")
            stderr = p.stderr.decode("utf-8", "replace")
            if p.returncode != 0:
                err = f"command exited {p.returncode}: {stderr.strip()[-500:]}"
        except subprocess.TimeoutExpired:
            stdout, stderr, err = "", "", f"model command timed out after {self.timeout:.0f}s"
        dt = time.monotonic() - t0
        text, pin, pout, cost = parse_cli_output(stdout)
        if "{output_file}" in tpl and ofile.exists():
            text = ofile.read_text(encoding="utf-8", errors="replace")
        (wd / f"stdout_r{req.round}.txt").write_text(stdout, encoding="utf-8")
        est = pin is None or pout is None
        return Completion(text, pin if pin is not None else estimate_tokens(req.prompt),
                          pout if pout is not None else estimate_tokens(text), dt,
                          tokens_estimated=est, cost_usd=cost, error=err)


# --------------------------------------------------------------------------- registry

ADAPTERS = {
    "dummy": lambda arg: DummyAdapter(arg or ""),
    "cmd": lambda arg: CmdAdapter(arg or None),
}


def make_adapter(spec: str) -> Adapter:
    """'dummy', 'dummy:repair', 'cmd', or 'cmd:<template>'."""
    kind, _, arg = spec.partition(":")
    if kind not in ADAPTERS:
        raise SystemExit(f"unknown adapter {kind!r}; known: {', '.join(ADAPTERS)}")
    return ADAPTERS[kind](arg)
