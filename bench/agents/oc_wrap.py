#!/usr/bin/env python3
"""Run `opencode run --format json` and append one JSON line with token usage.

opencode's JSON event stream carries no usage numbers, but its local database does. This
wrapper passes the event stream through unchanged, then reads the session's assistant
messages from ~/.local/share/opencode/opencode.db (read-only) and prints
`{"usage": {"input_tokens", "output_tokens"}, "cost_usd", "tool_calls", "opencode_session"}`
so adapters.parse_cli_output picks the numbers up.

usage (as a BENCH_CMD template):
  python3 bench/agents/oc_wrap.py opencode-go/kimi-k3 {prompt_file}
"""
from __future__ import annotations

import json
import os
import re
import sqlite3
import subprocess
import sys
from pathlib import Path

DB = Path(os.environ.get("OPENCODE_DB", Path.home() / ".local/share/opencode/opencode.db"))


def usage(session: str) -> dict:
    out = {"input_tokens": 0, "output_tokens": 0}
    cost, tools = 0.0, 0
    con = sqlite3.connect(f"file:{DB}?mode=ro", uri=True, timeout=10)
    try:
        rows = con.execute("select data from session_message where session_id=? and type='assistant'",
                           (session,)).fetchall()
    finally:
        con.close()
    for (data,) in rows:
        d = json.loads(data)
        t = d.get("tokens") or {}
        c = t.get("cache") or {}
        out["input_tokens"] += int(t.get("input") or 0) + int(c.get("read") or 0) + int(c.get("write") or 0)
        out["output_tokens"] += int(t.get("output") or 0) + int(t.get("reasoning") or 0)
        cost += float(d.get("cost") or 0)
        tools += sum(1 for p in d.get("content") or [] if p.get("type") == "tool")
    return {"usage": out, "cost_usd": round(cost, 6), "tool_calls": tools, "opencode_session": session}


def main() -> int:
    model, prompt_file = sys.argv[1], sys.argv[2]
    prompt = Path(prompt_file).read_text(encoding="utf-8")
    p = subprocess.run(["opencode", "run", "--format", "json", "-m", model, prompt],
                       stdin=subprocess.DEVNULL, capture_output=True)
    stdout = p.stdout.decode("utf-8", "replace")
    sys.stdout.write(stdout)
    sys.stderr.write(p.stderr.decode("utf-8", "replace"))
    m = re.search(r'"sessionID":"(ses_[A-Za-z0-9]+)"', stdout)
    if m:
        try:
            print(json.dumps(usage(m.group(1))))
        except Exception as e:  # usage is best effort; never fail the model call for it
            print(f"oc_wrap: usage lookup failed: {e}", file=sys.stderr)
    return p.returncode


if __name__ == "__main__":
    sys.exit(main())
