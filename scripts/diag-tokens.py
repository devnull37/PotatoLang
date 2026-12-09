#!/usr/bin/env python3
"""Check the one-line diagnostic budget (DESIGN-YUKON F2): every line of the golden one-line
output must be <= 40 o200k tokens.

    uv run --no-project --with tiktoken python scripts/diag-tokens.py
"""
import pathlib
import sys

import tiktoken

LIMIT = 40
golden = pathlib.Path(__file__).resolve().parent.parent / "potato_lang/tests/diag/golden/one-line.txt"
enc = tiktoken.get_encoding("o200k_base")
worst = 0
bad = 0
for line in golden.read_text(encoding="utf-8").splitlines():
    n = len(enc.encode(line))
    worst = max(worst, n)
    flag = "" if n <= LIMIT else "  <-- over budget"
    bad += n > LIMIT
    print(f"{n:3d}  {line}{flag}")
print(f"max {worst} tokens, limit {LIMIT}, {bad} over")
sys.exit(1 if bad else 0)
