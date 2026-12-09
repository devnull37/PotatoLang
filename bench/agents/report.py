#!/usr/bin/env python3
"""Summarize agent benchmark results.

usage:
  python3 report.py                      # every results/*.jsonl
  python3 report.py results/a.jsonl ...  # chosen files
  python3 report.py --by category        # also a per-category table
  python3 report.py --tasks              # also a per-task pass matrix
  python3 report.py --format csv         # machine-readable main table
"""
from __future__ import annotations

import argparse
import csv
import json
import random
import statistics as st
import sys
from collections import defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent


def load(paths: list[Path]) -> list[dict]:
    recs = []
    for p in paths:
        for line in p.read_text(encoding="utf-8").splitlines():
            line = line.strip()
            if line:
                recs.append(json.loads(line))
    return episodes_from_records(recs)


def episodes_from_records(records: list[dict]) -> list[dict]:
    """Accept v2 attempt rows and the original one-row-per-episode B1 format."""
    legacy = [r for r in records if "attempt" not in r]
    attempts = [r for r in records if "attempt" in r]
    grouped = defaultdict(list)
    for row in attempts:
        key = (row.get("run_id"), row.get("model"), row.get("arm", "S1"), row.get("lang"),
               row.get("task"), row.get("sample", row.get("repeat", 0)))
        grouped[key].append(row)
    episodes = list(legacy)
    for key, rs in grouped.items():
        rs.sort(key=lambda r: r.get("attempt", 1))
        first, last = rs[0], rs[-1]
        codes = sorted({c for r in rs for c in r.get("codes", [])})
        forms = sorted({x for r in rs for x in r.get("foreign_forms", [])})
        names = sorted({x for r in rs for x in r.get("unknown_names", [])})
        episodes.append({
            **first, "first_pass": bool(first.get("pass")), "final_pass": bool(last.get("pass")),
            "rounds": len(rs), "pass_round": next((i for i, r in enumerate(rs) if r.get("pass")), None),
            "prompt_tokens": sum(r.get("tokens_in", 0) for r in rs),
            "completion_tokens": sum(r.get("tokens_out", 0) for r in rs),
            "tokens_estimated": any(r.get("tokens_estimated") for r in rs),
            "latency_s": sum(r.get("wall_s", 0) for r in rs),
            "run_s": last.get("run_s", 0), "first_failure": first.get("failure"),
            "final_failure": last.get("failure"), "attempts": rs,
            "codes_all": codes, "foreign_forms_all": forms, "unknown_names_all": names,
            "fix_offered_any": any(r.get("fix_offered") for r in rs),
            "fix_applied_any": any(r.get("fix_applied") for r in rs),
        })
    for row in episodes:
        row.setdefault("arm", "legacy")
    return episodes


def pct(n: int, d: int) -> str:
    return f"{100 * n / d:5.1f}%" if d else "    -"


def mean(xs) -> float | None:
    xs = [x for x in xs if x is not None]
    return st.mean(xs) if xs else None


def median(xs) -> float | None:
    xs = [x for x in xs if x is not None]
    return st.median(xs) if xs else None


def fmt(x, nd=1) -> str:
    return "-" if x is None else f"{x:,.{nd}f}"


def summarize(rs: list[dict]) -> dict:
    n = len(rs)
    first = sum(r["first_pass"] for r in rs)
    final = sum(r["final_pass"] for r in rs)
    passed = [r for r in rs if r["final_pass"]]
    first_fail = defaultdict(int)
    for r in rs:
        if not r["first_pass"] and r.get("first_failure"):
            first_fail[r["first_failure"]] += 1
    return {
        "n": n, "first": first, "final": final,
        "first_rate": first / n if n else 0, "final_rate": final / n if n else 0,
        "rounds_mean": mean(r["rounds"] for r in rs),
        "rounds_to_pass": mean(r["pass_round"] + 1 for r in passed),
        "prompt_tok": mean(r["prompt_tokens"] for r in rs),
        "compl_tok": mean(r["completion_tokens"] for r in rs),
        "first_prompt_tok": mean(r["attempts"][0].get("prompt_tokens", r["attempts"][0].get("tokens_in"))
                                  for r in rs if r.get("attempts")),
        "first_compl_tok": mean(r["attempts"][0].get("completion_tokens", r["attempts"][0].get("tokens_out"))
                                 for r in rs if r.get("attempts")),
        "latency_med": median(r["latency_s"] for r in rs),
        "run_s_med": median(r["attempts"][-1]["run_s"] for r in passed if r.get("attempts")),
        "estimated": any(r.get("tokens_estimated") for r in rs),
        "cost": sum(r["cost_usd"] for r in rs if r.get("cost_usd") is not None) or None,
        "first_fail": dict(first_fail),
        "harness_errors": sum(1 for r in rs if r.get("harness_error")),
        "codes": sorted({c for r in rs for c in (r.get("codes_all") or
                          [c for a in r.get("attempts", []) for c in a.get("codes", [])])}),
        "foreign_forms": sorted({x for r in rs for x in (r.get("foreign_forms_all") or
                                 [x for a in r.get("attempts", []) for x in a.get("foreign_forms", [])])}),
        "unknown_names": sorted({x for r in rs for x in (r.get("unknown_names_all") or
                                 [x for a in r.get("attempts", []) for x in a.get("unknown_names", [])])}),
        "fix_offered": sum(bool(r.get("fix_offered_any", any(a.get("fix_offered") for a in r.get("attempts", [])))) for r in rs),
        "fix_applied": sum(bool(r.get("fix_applied_any", any(a.get("fix_applied") for a in r.get("attempts", [])))) for r in rs),
    }


def table(rows: list[list[str]], header: list[str]) -> str:
    w = [max(len(str(x)) for x in col) for col in zip(header, *rows)]
    line = lambda r: "| " + " | ".join(str(x).ljust(w[i]) for i, x in enumerate(r)) + " |"
    return "\n".join([line(header), "|" + "|".join("-" * (x + 2) for x in w) + "|"] + [line(r) for r in rows])


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("files", nargs="*")
    ap.add_argument("--by", choices=["category"], default=None)
    ap.add_argument("--tasks", action="store_true", help="per-task matrix (final pass, rounds)")
    ap.add_argument("--format", choices=["md", "csv"], default="md")
    args = ap.parse_args()
    paths = [Path(f) for f in args.files] or sorted((HERE / "results").glob("*.jsonl"))
    recs = load(paths)
    if not recs:
        print("no results", file=sys.stderr)
        return 1

    groups = defaultdict(list)
    for r in recs:
        groups[(r["model"], r["lang"], r.get("arm", "legacy"))].append(r)

    header = ["model", "lang", "episodes", "first-try pass", "final pass", "rounds (mean)",
              "rounds to pass", "prompt tok", "completion tok", "1st-try compl tok", "latency med s",
              "run s med", "first-try failures", "arm", "samples", "diagnostic codes",
              "foreign forms", "unknown names", "fix offered", "fix applied"]
    rows = []
    for (model, lang, arm), rs in sorted(groups.items()):
        s = summarize(rs)
        ff = ", ".join(f"{k} {v}" for k, v in sorted(s["first_fail"].items())) or "-"
        star = "*" if s["estimated"] else ""
        rows.append([model, lang, s["n"], f"{pct(s['first'], s['n'])} ({s['first']})",
                     f"{pct(s['final'], s['n'])} ({s['final']})", fmt(s["rounds_mean"], 2),
                     fmt(s["rounds_to_pass"], 2), fmt(s["prompt_tok"], 0) + star, fmt(s["compl_tok"], 0) + star,
                     fmt(s["first_compl_tok"], 0) + star, fmt(s["latency_med"], 1), fmt(s["run_s_med"], 3), ff,
                     arm, len({r.get("sample", r.get("repeat", 0)) for r in rs}),
                     ", ".join(s["codes"]) or "-", ", ".join(s["foreign_forms"]) or "-",
                     ", ".join(s["unknown_names"]) or "-", s["fix_offered"], s["fix_applied"]])
    if args.format == "csv":
        w = csv.writer(sys.stdout)
        w.writerow(header)
        w.writerows(rows)
        return 0

    print(f"# Agent benchmark ({len(recs)} episodes from {len(paths)} file(s))\n")
    print(table(rows, header))
    if any(summarize(rs)["estimated"] for rs in groups.values()):
        print("\n`*` some token counts are estimates (the backend reported no usage).")
    errs = sum(1 for r in recs if r.get("harness_error"))
    if errs:
        print(f"\n{errs} episode(s) hit a harness error (see `harness_error` in the jsonl).")

    # paired python vs ptl per model: tasks attempted in both
    print("\n## Python vs PotatoLang (paired by task, per model)\n")
    prow = []
    for model in sorted({k[0] for k in groups}):
        model_arms = sorted({arm for m, lang, arm in groups if m == model and lang == "ptl"})
        for paired_arm in model_arms:
            python_arm = next((candidate for candidate in ("P", paired_arm, "legacy")
                               if groups.get((model, "python", candidate))), None)
            if not python_arm:
                continue
            by = {lang: {} for lang in ("python", "ptl")}
            for r in groups[(model, "python", python_arm)]:
                by["python"].setdefault((r["task"], r.get("sample", r.get("repeat", 0))), []).append(r)
            for r in groups[(model, "ptl", paired_arm)]:
                by["ptl"].setdefault((r["task"], r.get("sample", r.get("repeat", 0))), []).append(r)
            common_pairs = sorted(set(by["python"]) & set(by["ptl"]))
            common = sorted({task for task, _sample in common_pairs})
            if not common:
                continue
            def rate(lang, key):
                v = [sum(r[key] for pair in common_pairs if pair[0] == t for r in by[lang][pair]) /
                     sum(len(by[lang][pair]) for pair in common_pairs if pair[0] == t) for t in common]
                return 100 * sum(v) / len(v)
            def tok(lang):
                return mean(mean(r["prompt_tokens"] + r["completion_tokens"] for pair in common_pairs if pair[0] == t
                                 for r in by[lang][pair]) for t in common)
            both = sum(1 for pair in common_pairs if all(r["final_pass"] for r in by["python"][pair] + by["ptl"][pair]))
            prow.append([model, paired_arm, len(common), f"{rate('python', 'first_pass'):.1f}%", f"{rate('ptl', 'first_pass'):.1f}%",
                         f"{rate('python', 'final_pass'):.1f}%", f"{rate('ptl', 'final_pass'):.1f}%",
                         fmt(tok("python"), 0), fmt(tok("ptl"), 0), both])
    if prow:
        print(table(prow, ["model", "arm", "tasks", "py first", "ptl first", "py final", "ptl final",
                           "py tokens/ep", "ptl tokens/ep", "solved in both"]))
    else:
        print("(no model has results for both languages yet)")

    print("\n## Paired bootstrap (first-try pass rate: PotatoLang minus Python)\n")
    b_rows = []
    for model in sorted({k[0] for k in groups}):
        for arm in sorted({a for m, lang, a in groups if m == model and lang == "ptl"}):
            python_arm = next((candidate for candidate in ("P", arm, "legacy")
                               if groups.get((model, "python", candidate))), None)
            if not python_arm:
                continue
            py, ptl = {}, {}
            for r in groups[(model, "python", python_arm)]:
                py.setdefault((r["task"], r.get("sample", r.get("repeat", 0))), []).append(r)
            for r in groups[(model, "ptl", arm)]:
                ptl.setdefault((r["task"], r.get("sample", r.get("repeat", 0))), []).append(r)
            pairs = sorted(set(py) & set(ptl))
            tasks = sorted({task for task, _sample in pairs})
            if len(tasks) < 2:
                continue
            # Samples are repeated measurements within a task. Average them first, then
            # resample tasks so repeated samples do not masquerade as independent tasks.
            diffs = []
            for task in tasks:
                task_pairs = [pair for pair in pairs if pair[0] == task]
                sample_diffs = [float(any(r["first_pass"] for r in ptl[pair])) -
                                float(any(r["first_pass"] for r in py[pair])) for pair in task_pairs]
                diffs.append(sum(sample_diffs) / len(sample_diffs))
            rng = random.Random(0)
            draws = []
            for _ in range(2000):
                sample = [diffs[rng.randrange(len(diffs))] for _ in diffs]
                draws.append(sum(sample) / len(sample))
            draws.sort()
            lo, hi = draws[int(0.025 * len(draws))], draws[min(int(0.975 * len(draws)), len(draws) - 1)]
            estimate = sum(diffs) / len(diffs)
            b_rows.append([model, arm, len(tasks), f"{estimate * 100:+.1f} pp", f"[{lo * 100:+.1f}, {hi * 100:+.1f}] pp"])
    print(table(b_rows, ["model", "arm", "paired tasks", "difference", "95% percentile CI"]) if b_rows
          else "(need at least two paired tasks in both languages)")

    if args.by == "category":
        print("\n## By category\n")
        crow = []
        cg = defaultdict(list)
        for r in recs:
            cg[(r["model"], r["lang"], r["category"])].append(r)
        for (model, lang, cat), rs in sorted(cg.items()):
            s = summarize(rs)
            crow.append([model, lang, cat, s["n"], pct(s["first"], s["n"]), pct(s["final"], s["n"]),
                         fmt(s["rounds_mean"], 2), fmt(s["compl_tok"], 0)])
        print(table(crow, ["model", "lang", "category", "n", "first", "final", "rounds", "compl tok"]))

    if args.tasks:
        print("\n## Per task (final pass count / episodes, mean rounds)\n")
        cols = sorted(groups)
        tasks = sorted({r["task"] for r in recs})
        trow = []
        for t in tasks:
            row = [t]
            for c in cols:
                rs = [r for r in groups[c] if r["task"] == t]
                row.append(f"{sum(r['final_pass'] for r in rs)}/{len(rs)} r{fmt(mean(r['rounds'] for r in rs), 1)}" if rs else "")
            trow.append(row)
        print(table(trow, ["task"] + [f"{m} {l} {a}" for m, l, a in cols]))
    return 0


if __name__ == "__main__":
    sys.exit(main())
