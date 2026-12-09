"""Shared pieces of the agent benchmark: task loading, running a program, checking output."""
from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import tempfile
import time
from dataclasses import dataclass, field
from pathlib import Path

HERE = Path(__file__).resolve().parent
TASKS_DIR = HERE / "tasks"
REPO = HERE.parent.parent

RUN_TIMEOUT = float(os.environ.get("BENCH_RUN_TIMEOUT", "20"))


# --------------------------------------------------------------------------- tasks

@dataclass
class Test:
    name: str
    input: str
    expected: str


@dataclass
class Task:
    id: str
    path: Path
    spec: str
    meta: dict
    tests: list[Test] = field(default_factory=list)

    @property
    def category(self) -> str:
        return self.meta.get("category", "?")


def load_task(path: Path) -> Task:
    meta = json.loads((path / "task.json").read_text(encoding="utf-8"))
    tests = []
    for inp in sorted((path / "tests").glob("*.in")):
        out = inp.with_suffix(".out")
        tests.append(Test(inp.stem, inp.read_text(encoding="utf-8"), out.read_text(encoding="utf-8")))
    return Task(path.name, path, (path / "task.md").read_text(encoding="utf-8"), meta, tests)


def load_tasks(selector: str | None = None) -> list[Task]:
    """selector: None/'all', a comma list of ids or id prefixes, or 'cat:<category>'."""
    tasks = [load_task(p) for p in sorted(TASKS_DIR.iterdir()) if (p / "task.json").exists()]
    if not selector or selector == "all":
        return tasks
    if selector.startswith("cat:"):
        cats = set(selector[4:].split(","))
        return [t for t in tasks if t.category in cats]
    wanted = [s.strip() for s in selector.split(",") if s.strip()]
    return [t for t in tasks if any(t.id == w or t.id.startswith(w) for w in wanted)]


# --------------------------------------------------------------------------- comparison

def _norm_lines(s: str) -> list[str]:
    lines = [ln.rstrip() for ln in s.replace("\r\n", "\n").split("\n")]
    while lines and lines[-1] == "":
        lines.pop()
    return lines


_NUM = re.compile(r"^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$")


def outputs_match(got: str, expected: str, meta: dict) -> tuple[bool, str]:
    """Return (ok, short reason). Trailing spaces per line and trailing blank lines are ignored.
    compare == 'float': whitespace-separated tokens; numeric tokens compared with abs/rel tol."""
    g, e = _norm_lines(got), _norm_lines(expected)
    mode = meta.get("compare", "exact")
    if mode == "exact":
        if g == e:
            return True, ""
    else:
        tol = float(meta.get("tol", 1e-6))
        if len(g) == len(e):
            bad = None
            for i, (gl, el) in enumerate(zip(g, e)):
                gt, et = gl.split(), el.split()
                if len(gt) != len(et):
                    bad = i
                    break
                for a, b in zip(gt, et):
                    if a == b:
                        continue
                    if _NUM.match(a) and _NUM.match(b):
                        fa, fb = float(a), float(b)
                        if abs(fa - fb) <= tol * max(1.0, abs(fb)):
                            continue
                    bad = i
                    break
                if bad is not None:
                    break
            if bad is None:
                return True, ""
    # find first differing line for the reason
    for i in range(max(len(g), len(e))):
        gl = g[i] if i < len(g) else "<missing>"
        el = e[i] if i < len(e) else "<missing>"
        if gl != el:
            return False, f"line {i + 1}: expected {el!r}, got {gl!r}"
    return False, "output differs"


# --------------------------------------------------------------------------- running programs

def potato_bin() -> str:
    env = os.environ.get("POTATO_BIN")
    if env:
        return env
    for cand in (REPO / "potato_lang/target/release/potato", REPO / "potato_lang/target/debug/potato"):
        if cand.exists():
            return str(cand)
    found = shutil.which("potato")
    if found:
        return found
    raise FileNotFoundError("potato binary not found; set POTATO_BIN")


LANG_EXT = {"python": ".py", "ptl": ".ptl"}


def run_cmd(lang: str, src: Path) -> list[str]:
    if lang == "python":
        return [os.environ.get("BENCH_PYTHON", "python3"), "-I", str(src)]
    if lang == "ptl":
        return [potato_bin(), "run", "--no-color", "--no-sleep", str(src)]
    raise ValueError(lang)


@dataclass
class RunResult:
    test: str
    ok: bool
    reason: str
    exit_code: int | None
    seconds: float
    stdout: str = ""
    stderr: str = ""


def run_one(lang: str, src: Path, test: Test, meta: dict, timeout: float = RUN_TIMEOUT) -> RunResult:
    env = {**os.environ, "PYTHONUTF8": "1", "PYTHONIOENCODING": "utf-8", "NO_COLOR": "1", "POTATO_NO_SLEEP": "1"}
    t0 = time.monotonic()
    try:
        p = subprocess.run(run_cmd(lang, src), input=test.input.encode("utf-8"), capture_output=True,
                           timeout=timeout, env=env, cwd=src.parent)
    except subprocess.TimeoutExpired:
        return RunResult(test.name, False, f"timeout after {timeout:.0f}s", None, time.monotonic() - t0)
    dt = time.monotonic() - t0
    out = p.stdout.decode("utf-8", "replace")
    err = p.stderr.decode("utf-8", "replace")
    if p.returncode != 0:
        return RunResult(test.name, False, f"exit code {p.returncode}", p.returncode, dt, out, err)
    ok, reason = outputs_match(out, test.expected, meta)
    return RunResult(test.name, ok, reason, p.returncode, dt, out, err)


def run_tests(lang: str, code: str, task: Task, workdir: Path | None = None) -> list[RunResult]:
    tmp = Path(workdir or tempfile.mkdtemp(prefix=f"bench_{task.id}_"))
    tmp.mkdir(parents=True, exist_ok=True)
    src = tmp / ("main" + LANG_EXT[lang])
    src.write_text(code, encoding="utf-8")
    return [run_one(lang, src, t, task.meta) for t in task.tests]


def potato_json(sub: str, src: Path, timeout: float = 20) -> dict | None:
    """Run `potato <sub> --json <file>`; return parsed JSON or None if unavailable."""
    try:
        p = subprocess.run([potato_bin(), sub, "--json", str(src)], capture_output=True, timeout=timeout,
                           env={**os.environ, "NO_COLOR": "1"}, cwd=src.parent)
        return json.loads(p.stdout.decode("utf-8", "replace").strip() or "null")
    except (subprocess.TimeoutExpired, json.JSONDecodeError, FileNotFoundError, OSError):
        return None
