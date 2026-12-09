#!/usr/bin/env python3
"""Mechanical Yukon -> Python 3 converter for the conformance corpus (WP R5).

The corpus keeps the Yukon program as the source of truth. This script turns a
program from the Python-compatible subset into Python, so that CPython can give
the expected stdout. The rewrite is purely mechanical, line by line:

  * a line that is only `end` is dropped
  * `fn` becomes `def`; `var` in front of a parameter is dropped
  * `let ` / `var ` in front of a statement is dropped
  * a block header (`if elif else for while def`) gets a trailing `:`
  * `test "name"` becomes `if False:` (tests do not run under `potato run`)
  * `type P(x: float, y: float = 0.0)` becomes a `@dataclass`
  * `import math, json, time` (and `inf`) are added when the program uses them
  * with --prelude (examples only): `spud`, `read_all`, `read_lines`,
    `parse_int`, `parse_float` get small Python definitions

Anything outside the subset (random, fail, draw potato, tensors, `fn(...)`
types, sibling imports) raises ConvertError: such a case cannot use CPython as
its oracle and must carry a hand-written expectation.

Usage: pyconv.py FILE.ptl [--prelude]   (prints the Python program)
"""
import re
import sys

HEADERS = ("if", "elif", "else", "for", "while", "def")


class ConvertError(Exception):
    pass


def scan(line, state):
    """Walk one physical line. Return (comment_col or None, depth_delta, state).

    `state` is None or the open triple-quote delimiter carried over from the
    previous line. Strings (single, double, triple, with any prefix) are skipped,
    so `#` and brackets inside them do not count.
    """
    i, n, depth = 0, len(line), 0
    while i < n:
        if state:
            j = line.find(state, i)
            if j < 0:
                return None, depth, state
            i, state = j + 3, None
            continue
        ch = line[i]
        if ch == "#":
            return i, depth, None
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            depth -= 1
        elif ch in "'\"":
            q3 = line[i:i + 3]
            if q3 in ('"""', "'''"):
                state, i = q3, i + 3
                continue
            j = i + 1
            while j < n and line[j] != ch:
                j += 2 if line[j] == "\\" else 1
            i = j + 1
            continue
        i += 1
    return None, depth, state


def split_top(s):
    """Split on commas that are not inside brackets or strings."""
    parts, cur, depth, quote = [], "", 0, None
    for ch in s:
        if quote:
            cur += ch
            if ch == quote:
                quote = None
            continue
        if ch in "'\"":
            quote = ch
        elif ch in "([{":
            depth += 1
        elif ch in ")]}":
            depth -= 1
        elif ch == "," and depth == 0:
            parts.append(cur.strip())
            cur = ""
            continue
        cur += ch
    if cur.strip():
        parts.append(cur.strip())
    return parts


def convert_record(ind, body):
    m = re.match(r"type\s+([A-Za-z_]\w*)\s*\((.*)\)\s*$", body)
    if not m:
        raise ConvertError("bad record line: " + body)
    out = [ind + "@dataclass(unsafe_hash=True)", ind + "class %s:" % m.group(1)]
    fields = split_top(m.group(2))
    if not fields:
        out.append(ind + "    pass")
    for f in fields:
        if ":" not in f.split("=")[0]:
            name, _, default = f.partition("=")
            f = name.strip() + ": Any" + (" = " + default.strip() if default else "")
        out.append(ind + "    " + f)
    return out


FORBIDDEN = [
    (r"\brandom\.", "uses random (Yukon RNG is Philox, not Mersenne Twister)"),
    (r"^\s*fail\(|[^.\w]fail\(", "uses fail()"),
    (r"^\s*draw\s+potato\b", "uses draw potato"),
    (r"\btensor\b|\bzeros\(|\brandn\(", "uses tensors"),
    (r"\bfn\(", "uses an fn(...) type"),
    (r"^\s*import\s+\w+", "imports a sibling file"),
    (r"(?<![.\w])(potato|potato_fact|clear)\(\)", "uses a random or terminal easter egg"),
]

PRELUDE = '''\
import sys as _sys
def spud(): return "\\U0001F954"
def read_all(): return _sys.stdin.read()
def read_lines(): return _sys.stdin.read().splitlines()
def parse_int(s):
    try: return int(s)
    except ValueError: return None
def parse_float(s):
    try: return float(s)
    except ValueError: return None
'''


def strip_comments(src):
    out, state = [], None
    for line in src.split("\n"):
        start_state = state
        col, _, state = scan(line, state)
        out.append(line if start_state else (line[:col] if col is not None else line))
    return "\n".join(out)


def convert(src, prelude=False):
    code_only = strip_comments(src)
    for pat, why in FORBIDDEN:
        if re.search(pat, code_only, re.M):
            raise ConvertError("not in the CPython subset: " + why)
    out = []
    state = None          # open triple quote
    depth = 0             # bracket depth carried across lines
    pending_header = None # index into `out` of a header still waiting for its ':'
    for raw in src.split("\n"):
        line = raw.rstrip()
        if state or depth > 0:
            # continuation of a logical line: copy as is
            col, d, state2 = scan(line, state)
            depth += d
            state = state2
            if pending_header is not None and depth == 0 and not state:
                line = add_colon(line, col)
                pending_header = None
            out.append(line)
            continue
        ind = line[: len(line) - len(line.lstrip(" "))]
        body = line.lstrip(" ")
        if "\t" in ind:
            raise ConvertError("tab in indentation")
        if re.match(r"end\s*(#.*)?$", body):
            continue
        if body.startswith("type ") and re.match(r"type\s+[A-Z]\w*\s*\(", body):
            out.extend(convert_record(ind, strip_comments(body).rstrip()))
            continue
        m = re.match(r'test\s+(".*"|\'.*\')\s*(#.*)?$', body)
        if m:
            out.append(ind + "if False:  # test " + m.group(1))
            continue
        body = re.sub(r"^(let|var)\s+", "", body)
        is_header = False
        if body.startswith("fn "):
            body = "def " + body[3:]
            body = re.sub(r"([(,]\s*)var\s+", r"\1", body)
            is_header = True
        else:
            kw = re.match(r"([a-z]+)\b", body)
            is_header = bool(kw) and kw.group(1) in HEADERS
        line = ind + body
        col, d, state = scan(line, None)
        depth = d
        if is_header:
            if depth == 0 and not state:
                line = add_colon(line, col)
            else:
                pending_header = len(out)
        out.append(line)
    text = "\n".join(out)
    head = []
    used = [m for m in ("math", "json", "time") if re.search(r"\b%s\." % m, code_only)]
    if used:
        head.append("import " + ", ".join(used))
    if re.search(r"^\s*@dataclass", text, re.M):
        head.append("from dataclasses import dataclass")
        head.append("from typing import Any")
    if re.search(r"(?<![.\w])inf\b", code_only):
        head.append("inf = float('inf')")
    if prelude:
        head.append(PRELUDE)
    return ("\n".join(head) + "\n" if head else "") + text


def add_colon(line, col):
    if col is None:
        return line.rstrip() + ":"
    return line[:col].rstrip() + ":  " + line[col:]


def main(argv):
    if not argv or argv[0] in ("-h", "--help"):
        print(__doc__)
        return 2
    src = open(argv[0], encoding="utf-8").read()
    try:
        sys.stdout.write(convert(src, prelude="--prelude" in argv))
    except ConvertError as e:
        print("pyconv: %s: %s" % (argv[0], e), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
