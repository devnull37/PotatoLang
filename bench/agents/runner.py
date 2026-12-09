#!/usr/bin/env python3
"""Agent benchmark runner: ask a model to solve each task in Python or PotatoLang, run the
answer against the hidden tests, feed failures back for up to N repair rounds, and record
the outcome as one JSON line per (task, language, model, repeat) in results/*.jsonl.

usage:
  python3 runner.py --lang python --model dummy
  python3 runner.py --lang ptl --model cmd --tasks t01,t02 --jobs 4
  BENCH_CMD='claude -p --output-format json' BENCH_MODEL_NAME=claude-sonnet \\
      python3 runner.py --lang ptl python --model cmd --repeat 2 --shuffle 7

Equal tool budget for both languages: each round, the answer is first statically checked
(python: py_compile; ptl: `potato check --json`), then run on every test. Feedback for a
repair round has the check diagnostics, or up to --show-failures failing tests (input,
expected, got, error). For ptl, runtime errors come from `potato run --json` and, if the
answer has `test` blocks, `potato test --json`.
"""
from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
import platform
import random
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path

from adapters import Request, make_adapter
from harness import HERE, Task, load_tasks, potato_bin, potato_json, run_tests

RESULTS = HERE / "results"
ARMS_FILE = HERE / "arms.json"

# --------------------------------------------------------------------------- prompt

LANG_NAME = {"python": "Python 3", "ptl": "PotatoLang"}
FENCE = {"python": "python", "ptl": "ptl"}


def potato_version() -> str:
    try:
        out = subprocess.run([potato_bin(), "--version"], capture_output=True, timeout=10).stdout.decode()
        for line in out.splitlines():
            if "PotatoLang" in line:
                return re.sub(r".*(PotatoLang.*)$", r"\1", line).strip()
        return out.strip().splitlines()[-1] if out.strip() else "?"
    except Exception:
        return "?"


def potato_spec() -> str:
    return subprocess.run([potato_bin(), "spec"], capture_output=True, timeout=10).stdout.decode("utf-8").strip()


def base_prompt(task: Task, lang: str, spec: str | None, version: str, arm_cfg: dict | None = None) -> str:
    arm_cfg = arm_cfg or {}
    parts = []
    if lang == "ptl" and arm_cfg.get("include_spec", True):
        max_chars = arm_cfg.get("spec_max_chars")
        if isinstance(max_chars, int) and max_chars > 0 and spec:
            spec = spec[:max_chars]
        parts.append(
            f"You are writing a program in PotatoLang ({version}). The complete language reference "
            "(the output of `potato spec`) is below; it is the only documentation you get.\n\n"
            "<potato-spec>\n" + (spec or "") + "\n</potato-spec>\n")
        run = "potato run main.ptl"
    elif lang == "ptl" and arm_cfg.get("brief"):
        # Phase A elicitation (DESIGN-YUKON E4): a few-line description instead of the spec.
        brief = arm_cfg["brief"]
        brief = "\n".join(brief) if isinstance(brief, list) else str(brief)
        parts.append(
            "You are writing a program in PotatoLang. There is no other documentation; this short "
            "description is all you get.\n\n<potato-brief>\n" + brief.strip() + "\n</potato-brief>\n")
        run = "potato run main.ptl"
    elif lang == "ptl":
        run = "potato run main.ptl"
    else:
        run = "python3 main.py"
    parts.append(
        f"Solve the task below in {LANG_NAME[lang]}. Your program is saved as a single file and run "
        f"as `{run}` with the test input on standard input; its standard output is compared with "
        "the expected output (trailing spaces at line ends and trailing blank lines are ignored). "
        "Use only the standard library / built-ins. Do not run tools or create files: reply with "
        f"exactly one fenced code block (```{FENCE[lang]}) holding the complete program.\n")
    note = arm_cfg.get("prompt_note", "")
    if note:
        parts.append("<arm-notes>\n" + str(note).strip() + "\n</arm-notes>\n")
    parts.append("<task>\n" + task.spec.strip() + "\n</task>")
    return "\n".join(parts)


def repair_prompt(base: str, history: list[tuple[str, str]], lang: str) -> str:
    """Stateless repair prompt: the original prompt plus every earlier answer and its feedback."""
    out = [base, ""]
    for i, (code, fb) in enumerate(history, 1):
        out.append(f"<attempt n=\"{i}\">\n```{FENCE[lang]}\n{code.rstrip()}\n```\n</attempt>")
        out.append(f"<feedback n=\"{i}\">\n{fb.rstrip()}\n</feedback>\n")
    out.append("Your last attempt was wrong. Fix it. Reply with exactly one fenced code block "
               f"(```{FENCE[lang]}) holding the complete corrected program.")
    return "\n".join(out)


# --------------------------------------------------------------------------- code extraction

_BLOCK = re.compile(r"```([A-Za-z0-9_+.-]*)[ \t]*\n(.*?)```", re.S)
LANG_TAGS = {"python": {"python", "py", "python3"}, "ptl": {"ptl", "potato", "potatolang"}}


def extract_code(text: str, lang: str) -> str:
    blocks = _BLOCK.findall(text or "")
    if not blocks:
        # unterminated fence: take what follows the opening fence
        m = re.search(r"```[A-Za-z0-9_+.-]*[ \t]*\n(.*)$", text or "", re.S)
        return (m.group(1) if m else (text or "")).strip() + "\n"
    tagged = [b for tag, b in blocks if tag.lower() in LANG_TAGS[lang]]
    pool = tagged or [b for tag, b in blocks if not tag] or [b for _, b in blocks]
    return max(pool, key=len).strip() + "\n"


# --------------------------------------------------------------------------- evaluation

def clip(s: str, n: int = 600) -> str:
    s = s if s is not None else ""
    return s if len(s) <= n else s[:n] + f"\n... ({len(s) - n} more characters)"


def _format_diagnostics(js: dict, arm_cfg: dict) -> dict:
    """Apply only the presentation changes selected by the arm; preserve originals for logging."""
    mode = arm_cfg.get("feedback_mode", "hint_and_fix")
    diagnostic_format = arm_cfg.get("diagnostic_format", "detailed")
    result = dict(js)
    diagnostics = []
    for original in js.get("diagnostics", []):
        d = dict(original)
        if mode == "diagnostic_only":
            d.pop("hint", None)
            d.pop("fix", None)
        elif mode == "hint":
            d.pop("fix", None)
        if diagnostic_format == "concise":
            d = {k: d[k] for k in ("code", "severity", "message", "span") if k in d}
        diagnostics.append(d)
    result["diagnostics"] = diagnostics
    return result


def static_check(lang: str, src: Path, arm_cfg: dict | None = None) -> tuple[bool, str, dict | None, list[dict]]:
    arm_cfg = arm_cfg or {}
    if lang == "python":
        p = subprocess.run([sys.executable, "-I", "-m", "py_compile", str(src)], capture_output=True, timeout=30)
        if p.returncode == 0:
            return True, "", None, []
        msg = p.stderr.decode("utf-8", "replace").replace(str(src), "main.py")
        return False, "Compile error:\n" + clip(msg, 1500), None, [{"code": "PY_SYNTAX", "message": msg}]
    js = potato_json("check", src)
    if js is None:
        return True, "", None, []   # check unavailable: fall through to running
    raw_diagnostics = js.get("diagnostics", [])
    shown = _format_diagnostics(js, arm_cfg)
    if js.get("ok", False):
        return True, "", js, raw_diagnostics
    for d in js.get("diagnostics", []):
        d["file"] = "main.ptl"
    diagnostics = js.get("diagnostics", [])
    return False, "`potato check --json main.ptl` reported:\n" + clip(json.dumps(shown, ensure_ascii=False), 3000), js, diagnostics


def evaluate(lang: str, code: str, task: Task, wd: Path, show: int, arm_cfg: dict | None = None) -> dict:
    wd.mkdir(parents=True, exist_ok=True)
    src = wd / ("main.py" if lang == "python" else "main.ptl")
    src.write_text(code, encoding="utf-8")
    arm_cfg = arm_cfg or {}
    ok, fb, _, diagnostics = static_check(lang, src, arm_cfg)
    total = len(task.tests)
    if not ok:
        return {"pass": False, "compile_ok": False, "tests_passed": 0, "tests_total": total,
                "failure": "compile", "feedback": fb, "run_s": 0.0, "diagnostics": diagnostics}
    results = run_tests(lang, code, task, wd)
    passed = sum(r.ok for r in results)
    run_s = sum(r.seconds for r in results)
    if passed == total:
        return {"pass": True, "compile_ok": True, "tests_passed": passed, "tests_total": total,
                "failure": None, "feedback": "", "run_s": run_s, "diagnostics": diagnostics}
    bad = [r for r in results if not r.ok]
    kinds = {"timeout" if r.exit_code is None else ("runtime" if r.exit_code != 0 else "wrong") for r in bad}
    failure = "runtime" if "runtime" in kinds else ("timeout" if "timeout" in kinds else "wrong")
    tmap = {t.name: t for t in task.tests}
    lines = [f"{passed}/{total} tests passed."]
    for r in bad[:show]:
        t = tmap[r.test]
        lines.append(f"\nTest {r.test}: {r.reason}\n--- input ---\n{clip(t.input)}\n--- expected output ---\n"
                     f"{clip(t.expected)}\n--- your output ---\n{clip(r.stdout)}")
        if r.exit_code not in (0, None):
            err = r.stderr
            if lang == "ptl":
                js = run_json(src, t.input)
                if js and js.get("diagnostics"):
                    for d in js["diagnostics"]:
                        d["file"] = "main.ptl"
                    err = "`potato run --json` diagnostics: " + json.dumps(
                        _format_diagnostics(js, arm_cfg)["diagnostics"], ensure_ascii=False)
            else:
                err = err.replace(str(src), "main.py")
            lines.append(f"--- error ---\n{clip(err, 1500)}")
    if lang == "ptl" and re.search(r'^test\s+"', code, re.M):
        tj = potato_json("test", src)
        if tj and not tj.get("ok", True):
            lines.append("\n`potato test --json main.ptl`: " + clip(json.dumps(tj, ensure_ascii=False), 2000))
    if len(bad) > show:
        lines.append(f"\n({len(bad) - show} more failing tests not shown)")
    if lang == "ptl":
        # Keep every runtime diagnostic, including failures beyond the feedback clipping limit.
        for r in bad:
            if r.exit_code not in (0, None):
                js = run_json(src, tmap[r.test].input)
                if js:
                    diagnostics.extend({**d, "test": r.test} for d in js.get("diagnostics", []))
    else:
        diagnostics.extend({"code": "PY_RUNTIME", "message": r.stderr, "test": r.test}
                            for r in bad if r.exit_code not in (0, None) and r.stderr)
    return {"pass": False, "compile_ok": True, "tests_passed": passed, "tests_total": total,
            "failure": failure, "feedback": "\n".join(lines), "run_s": run_s, "diagnostics": diagnostics}


def run_json(src: Path, stdin: str) -> dict | None:
    try:
        p = subprocess.run([potato_bin(), "run", "--json", "--no-sleep", str(src)], input=stdin.encode("utf-8"),
                           capture_output=True, timeout=20, cwd=src.parent, env={**os.environ, "NO_COLOR": "1"})
        return json.loads(p.stdout.decode("utf-8", "replace").strip() or "null")
    except Exception:
        return None


# --------------------------------------------------------------------------- one episode

def solve(task: Task, lang: str, adapter, max_repairs: int, ctx: dict, repeat: int, show: int,
          keep: bool, arm: str, arm_cfg: dict) -> list[dict]:
    wd = Path(tempfile.mkdtemp(prefix=f"bench_{lang}_{task.id}_"))
    base = base_prompt(task, lang, ctx.get("spec"), ctx.get("version", "?"), arm_cfg)
    history: list[tuple[str, str]] = []
    attempts: list[dict] = []
    records: list[dict] = []
    rec = {"run_id": ctx["run_id"], "time": dt.datetime.now(dt.timezone.utc).isoformat(timespec="seconds"),
           "model": adapter.name, "arm": arm, "lang": lang, "task": task.id, "category": task.category,
           "sample": repeat + 1, "repeat": repeat, "max_repairs": max_repairs}
    final = None
    code = ""
    try:
        for rnd in range(max_repairs + 1):
            wall_start = time.monotonic()
            prompt = base if rnd == 0 else repair_prompt(base, history, lang)
            comp = adapter.complete(Request(prompt, lang, task.id, task.path, rnd, wd / f"model_r{rnd}"))
            code = extract_code(comp.text, lang)
            if keep:
                (wd / f"prompt_r{rnd}.txt").write_text(prompt, encoding="utf-8")
                (wd / f"reply_r{rnd}.txt").write_text(comp.text or "", encoding="utf-8")
            ev = evaluate(lang, code, task, wd / f"eval_r{rnd}", show, arm_cfg) if not comp.error or comp.text.strip() else \
                {"pass": False, "compile_ok": False, "tests_passed": 0, "tests_total": len(task.tests),
                 "failure": "model_error", "feedback": comp.error, "run_s": 0.0, "diagnostics": []}
            diagnostics = ev.get("diagnostics", [])
            prior = attempts[-1] if attempts else None
            fix_applied = bool(prior and _fix_was_applied(prior.get("code", ""), code,
                                                           prior.get("diagnostics", [])))
            codes = sorted({str(d.get("code")) for d in diagnostics if d.get("code")})
            foreign_forms = sorted({str(x) for d in diagnostics for x in _diagnostic_tags(d, "foreign_forms", code)})
            unknown_names = sorted({str(x) for d in diagnostics for x in _diagnostic_tags(d, "unknown_names", code)})
            fix_offered = any(d.get("fix") for d in diagnostics)
            attempt_rec = {
                **rec, "attempt": rnd + 1, "pass": bool(ev["pass"]),
                "tests_passed": ev["tests_passed"], "tests_total": ev["tests_total"],
                "codes": codes, "diagnostics": diagnostics, "foreign_forms": foreign_forms,
                "unknown_names": unknown_names, "fix_offered": fix_offered,
                "fix_applied": fix_applied, "tokens_in": comp.prompt_tokens,
                "tokens_out": comp.completion_tokens,
                "tokens_estimated": comp.tokens_estimated,
                "wall_s": round(time.monotonic() - wall_start, 3),
                "run_s": round(ev["run_s"], 3), "code_hash": hashlib.sha256(code.encode("utf-8")).hexdigest(),
                "code": code, "first_attempt_code": code if rnd == 0 else None,
                "failure": ev["failure"], "model_error": comp.error,
            }
            records.append(attempt_rec)
            attempts.append({"round": rnd, "pass": ev["pass"], "compile_ok": ev["compile_ok"],
                             "tests_passed": ev["tests_passed"], "tests_total": ev["tests_total"],
                             "failure": ev["failure"], "prompt_tokens": comp.prompt_tokens,
                             "completion_tokens": comp.completion_tokens, "tokens_estimated": comp.tokens_estimated,
                             "latency_s": round(comp.latency_s, 3), "cost_usd": comp.cost_usd,
                             "run_s": round(ev["run_s"], 3), "code_chars": len(code),
                             "model_error": comp.error, "diagnostics": diagnostics, "code": code})
            final = ev
            if ev["pass"]:
                break
            history.append((code, ev["feedback"]))
    except Exception as e:  # harness error: record and continue
        rec["harness_error"] = f"{type(e).__name__}: {e}"
    rec.update({
        "first_pass": bool(attempts and attempts[0]["pass"]),
        "final_pass": bool(final and final["pass"]),
        "rounds": len(attempts),                      # model calls made
        "repairs": max(0, len(attempts) - 1),
        "pass_round": next((a["round"] for a in attempts if a["pass"]), None),
        "prompt_tokens": sum(a["prompt_tokens"] for a in attempts),
        "completion_tokens": sum(a["completion_tokens"] for a in attempts),
        "tokens_estimated": any(a["tokens_estimated"] for a in attempts),
        "latency_s": round(sum(a["latency_s"] for a in attempts), 3),
        "cost_usd": (sum(a["cost_usd"] for a in attempts) if attempts and all(a["cost_usd"] is not None for a in attempts) else None),
        "first_failure": attempts[0]["failure"] if attempts else None,
        "final_failure": final["failure"] if final else None,
        "attempts": attempts,
        "final_code": code,
    })
    if keep:
        for row in records:
            row["workdir"] = str(wd)
    else:
        shutil.rmtree(wd, ignore_errors=True)
    if not records:
        records.append({**rec, "attempt": 1, "pass": False, "tests_passed": 0,
                        "codes": [], "diagnostics": [], "foreign_forms": [], "unknown_names": [],
                        "fix_offered": False, "fix_applied": False, "tokens_in": 0, "tokens_out": 0,
                        "wall_s": 0.0, "run_s": 0.0, "code_hash": None, "code": "",
                        "first_attempt_code": None, "failure": "harness_error",
                        "harness_error": rec.get("harness_error")})
    return records


def _diag_values(diag: dict, key: str) -> list:
    """Read optional structured diagnostic tags; current potato diagnostics may omit them."""
    value = diag.get(key, [])
    return value if isinstance(value, list) else [value] if value else []


def _diagnostic_tags(diag: dict, key: str, source: str) -> list[str]:
    """Prefer structured tags, with stable-code/message fallbacks for current CLI JSON."""
    explicit = _diag_values(diag, key)
    if explicit:
        return [str(x) for x in explicit]
    code = str(diag.get("code", ""))
    message = " ".join(str(diag.get(k, "")) for k in ("message", "hint"))
    if key == "unknown_names" and (code == "E109" or "unknown name" in message.lower() or
                                    "no variable called" in message.lower()):
        matches = re.findall(r"(?:called|named)\s+['\"`‘“]([^'\"`’”]+)", message)
        return matches[:1]
    if key == "foreign_forms" and code.startswith("W51"):
        span = diag.get("span")
        if isinstance(span, dict):
            line = int(span.get("line", 0))
            col = int(span.get("col", 0))
            length = int(span.get("len", 0))
            lines = source.splitlines()
            if 1 <= line <= len(lines) and col > 0:
                return [lines[line - 1][col - 1:col - 1 + length] or lines[line - 1].strip()]
        quoted = re.findall(r"['\"`]([^'\"`]+)['\"`]", message)
        return quoted[:1]
    return []


def _fix_was_applied(before: str, after: str, diagnostics: list[dict]) -> bool:
    """True if a compiler offered machine fix transforms the preceding code into this code."""
    lines = before.splitlines(keepends=True)
    for diag in diagnostics:
        fix = diag.get("fix")
        span = fix.get("span") if isinstance(fix, dict) else None
        if not isinstance(span, dict):
            continue
        line = int(span.get("line", 0))
        col = int(span.get("col", 0))
        length = int(span.get("len", 0))
        if line < 1 or line > len(lines) or col < 1:
            continue
        row = lines[line - 1]
        body, ending = row.rstrip("\r\n"), row[len(row.rstrip("\r\n")):]
        chars = list(body)
        start = min(col - 1, len(chars))
        updated = "".join(chars[:start]) + str(fix.get("replacement", "")) + "".join(chars[start + length:])
        changed = lines.copy()
        changed[line - 1] = updated + ending
        if "".join(changed) == after:
            return True
    return False


# --------------------------------------------------------------------------- main

def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--lang", nargs="+", default=["python"], choices=["python", "ptl"])
    ap.add_argument("--model", default="dummy", help="adapter: dummy | dummy:repair | cmd | cmd:<template>")
    ap.add_argument("--tasks", default="all", help="all | comma list of ids/prefixes | cat:<category>")
    ap.add_argument("--arm", default="S1", help="named prompt/evaluation arm from arms.json")
    ap.add_argument("--arms-file", default=str(ARMS_FILE), help="JSON arm configuration file")
    ap.add_argument("--repairs", type=int, default=3, help="max repair rounds after the first try")
    ap.add_argument("--repeat", type=int, default=1)
    ap.add_argument("--jobs", type=int, default=1)
    ap.add_argument("--shuffle", type=int, default=None, metavar="SEED", help="randomize task order")
    ap.add_argument("--show-failures", type=int, default=2, help="failing tests shown per repair round")
    ap.add_argument("--out", default=None, help="output .jsonl (default results/<time>_<model>.jsonl)")
    ap.add_argument("--keep", action="store_true", help="keep scratch dirs (prompts, replies, code)")
    args = ap.parse_args()

    try:
        arm_defs = json.loads(Path(args.arms_file).read_text(encoding="utf-8"))
        arm_cfg = arm_defs["arms"][args.arm]
    except (OSError, json.JSONDecodeError, KeyError, TypeError) as e:
        print(f"invalid or unknown arm {args.arm!r} in {args.arms_file}: {e}", file=sys.stderr)
        return 2

    adapter = make_adapter(args.model)
    tasks = load_tasks(args.tasks)
    if not tasks:
        print("no tasks matched", file=sys.stderr)
        return 2
    ctx = {"run_id": uuid.uuid4().hex[:10]}
    if "ptl" in args.lang:
        ctx["spec"] = potato_spec()
        ctx["version"] = potato_version()
    RESULTS.mkdir(exist_ok=True)
    stamp = dt.datetime.now().strftime("%Y%m%d-%H%M%S")
    safe = re.sub(r"[^A-Za-z0-9_.-]+", "-", adapter.name).strip("-")
    out = Path(args.out) if args.out else RESULTS / f"{stamp}_{safe}_{ctx['run_id']}.jsonl"

    meta = {"run_id": ctx["run_id"], "started": dt.datetime.now(dt.timezone.utc).isoformat(timespec="seconds"),
            "model": adapter.name, "adapter": args.model.split(":")[0], "langs": args.lang,
            "arm": args.arm, "arm_config": arm_cfg, "arms_file": str(Path(args.arms_file).resolve()),
            "tasks": [t.id for t in tasks], "repairs": args.repairs, "repeat": args.repeat,
            "shuffle": args.shuffle, "host": platform.node(), "platform": platform.platform(),
            "python": platform.python_version(), "potato_version": ctx.get("version"),
            "potato_spec_sha256": hashlib.sha256(ctx["spec"].encode()).hexdigest()[:16] if ctx.get("spec") else None,
            "potato_spec_chars": len(ctx["spec"]) if ctx.get("spec") else None,
            "bench_cmd": os.environ.get("BENCH_CMD") if args.model.startswith("cmd") else None}
    out.with_suffix(".meta.json").write_text(json.dumps(meta, indent=2) + "\n")

    jobs = [(t, lang, r) for r in range(args.repeat) for lang in args.lang for t in tasks]
    if args.shuffle is not None:
        random.Random(args.shuffle).shuffle(jobs)
    lock = threading.Lock()
    done = 0
    t0 = time.monotonic()
    with out.open("a", encoding="utf-8") as fh, ThreadPoolExecutor(max_workers=max(1, args.jobs)) as pool:
        futs = {pool.submit(solve, t, lang, adapter, args.repairs, ctx, r, args.show_failures, args.keep,
                            args.arm, arm_cfg): (t, lang, r)
                for t, lang, r in jobs}
        for f in as_completed(futs):
            recs = f.result()
            with lock:
                for rec in recs:
                    fh.write(json.dumps(rec, ensure_ascii=False) + "\n")
                fh.flush()
                done += 1
                final = recs[-1]
                mark = "PASS" if final["pass"] else "fail"
                print(f"[{done}/{len(jobs)}] {final['lang']:<6} {final['task']:<26} {mark} "
                      f"attempts={len(recs)} tok={sum(x['tokens_in'] for x in recs)}/{sum(x['tokens_out'] for x in recs)} "
                      f"{sum(x['wall_s'] for x in recs):.1f}s" + (f" ERR {final['harness_error']}" if final.get("harness_error") else ""),
                      flush=True)
    print(f"\nwrote {out} ({len(jobs)} episodes, {time.monotonic() - t0:.1f}s)")
    print(f"summary: python3 {HERE / 'report.py'} {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
