import random
from fw import emit

R = random.Random(202)

# ---------------------------------------------------------------- 11
emit("t11_eval_expr", "parsing", """
# Integer expression evaluator

Evaluate integer arithmetic expressions.

Grammar: non-negative integer literals, binary `+ - * /`, unary minus, and parentheses.
`*` and `/` bind tighter than `+` and `-`; operators of equal precedence are left-associative
(`8 - 3 - 2` is 3). Unary minus binds tighter than any binary operator (`-2 * 3` is -6,
`2 - -3` is 5). Spaces may appear anywhere between tokens. `/` is integer division that
truncates toward zero (`-7 / 2` is -3, `7 / -2` is -3). All intermediate values fit in a signed
64-bit integer.

If an expression divides by zero, print `DIV0` for it instead of a number.

## Input
- Line 1: an integer N.
- Next N lines: one valid expression each.

## Output
One line per expression: its value, or `DIV0`.

## Example
Input:
```
3
1 + 2 * 3
(1 + 2) * 3
-7 / 2
```
Output:
```
7
9
-3
```
""", """
import sys

def tokenize(s):
    toks = []; i = 0
    while i < len(s):
        c = s[i]
        if c.isspace():
            i += 1
        elif c.isdigit():
            j = i
            while j < len(s) and s[j].isdigit():
                j += 1
            toks.append(int(s[i:j])); i = j
        else:
            toks.append(c); i += 1
    return toks

class Div0(Exception):
    pass

def parse(toks):
    pos = [0]
    def peek():
        return toks[pos[0]] if pos[0] < len(toks) else None
    def take():
        t = toks[pos[0]]; pos[0] += 1; return t
    def expr():
        v = term()
        while peek() in ("+", "-"):
            op = take(); r = term()
            v = v + r if op == "+" else v - r
        return v
    def term():
        v = unary()
        while peek() in ("*", "/"):
            op = take(); r = unary()
            if op == "*":
                v = v * r
            else:
                if r == 0:
                    raise Div0()
                q = abs(v) // abs(r)
                v = q if (v >= 0) == (r >= 0) else -q
        return v
    def unary():
        if peek() == "-":
            take(); return -unary()
        return atom()
    def atom():
        t = take()
        if t == "(":
            v = expr(); take(); return v
        return t
    return expr()

lines = sys.stdin.read().split("\\n")
n = int(lines[0])
for s in lines[1:1 + n]:
    try:
        print(parse(tokenize(s)))
    except Div0:
        print("DIV0")
""", [
    ("3\n1 + 2 * 3\n(1 + 2) * 3\n-7 / 2\n", "7\n9\n-3\n"),
    ("4\n8 - 3 - 2\n2 - -3\n-2 * 3\n7 / -2\n", "3\n5\n-6\n-3\n"),
    ("3\n1 / 0\n5 + (3 - 3) * 2\n10 / (5 - 5)\n", "DIV0\n5\nDIV0\n"),
    ("3\n((((42))))\n  12*  3/4  \n-(-(-1))\n", "42\n9\n-1\n"),
    ("2\n100 / 7 / 2\n2 * 3 + 4 * 5 - 6 / 2\n", "7\n23\n"),
    ("1\n123456789 * 1000 + 999999999 - 1\n", "124456788998\n"),
])

# ---------------------------------------------------------------- 12
emit("t12_roman", "parsing", """
# Roman numerals both ways

Each line is either a positive integer (1 to 3999) or a Roman numeral. Convert integers to
Roman numerals and Roman numerals to integers.

Roman numerals use `I V X L C D M` with standard subtractive forms only (`IV IX XL XC CD CM`),
written in canonical form (the form produced by the usual greedy conversion). Input numerals
are always canonical and uppercase.

## Input
- Line 1: an integer N.
- Next N lines: an integer or a Roman numeral.

## Output
One line per input with the converted value.

## Example
Input:
```
3
1994
MCMXCIV
4
```
Output:
```
MCMXCIV
1994
IV
```
""", """
import sys
VALS = [(1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"),
        (50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")]
SYM = {"I": 1, "V": 5, "X": 10, "L": 50, "C": 100, "D": 500, "M": 1000}
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
for s in lines[1:1 + n]:
    s = s.strip()
    if s.isdigit():
        v = int(s); out = []
        for k, r in VALS:
            while v >= k:
                out.append(r); v -= k
        print("".join(out))
    else:
        total = 0
        for i, c in enumerate(s):
            v = SYM[c]
            if i + 1 < len(s) and SYM[s[i + 1]] > v:
                total -= v
            else:
                total += v
        print(total)
""", [
    ("3\n1994\nMCMXCIV\n4\n", "MCMXCIV\n1994\nIV\n"),
    ("4\n1\n3999\nMMMCMXCIX\nI\n", "I\nMMMCMXCIX\n3999\n1\n"),
    ("4\n40\n90\n400\nCDXLIV\n", "XL\nXC\nCD\n444\n"),
    "10\n" + "\n".join(str(R.randint(1, 3999)) for _ in range(10)),
    ("3\nXLIX\nLVIII\n2024\n", "49\n58\nMMXXIV\n"),
])

# ---------------------------------------------------------------- 13
emit("t13_ini_config", "parsing", """
# INI config flattening

Parse an INI-style config and print every setting as `section.key=value`.

Rules:
- Leading and trailing spaces of every line are ignored.
- Blank lines and lines whose first non-space character is `#` or `;` are ignored.
- `[name]` starts a section (the name is trimmed). Settings before any section header
  belong to the section `global`.
- `key = value`: split at the FIRST `=`; key and value are trimmed. The value may contain `=`
  and may be empty. Keys are case-sensitive.
- If the same `section.key` appears more than once, the last value wins.
- Any other line (no `=` and not a header) is malformed: count it, but otherwise ignore it.

## Input
- Line 1: an integer N, then N lines of config.

## Output
All settings sorted by section name, then by key (plain code-point string order), one per
line as `section.key=value`. Then a final line `malformed X` with the number of malformed lines.

## Example
Input:
```
5
name = demo
[db]
host = localhost
port=5432
oops
```
Output:
```
db.host=localhost
db.port=5432
global.name=demo
malformed 1
```
""", """
import sys
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
sec = "global"; data = {}; bad = 0
for raw in lines[1:1 + n]:
    s = raw.strip()
    if not s or s[0] in "#;":
        continue
    if s.startswith("[") and s.endswith("]"):
        sec = s[1:-1].strip(); continue
    if "=" in s:
        k, v = s.split("=", 1)
        data[(sec, k.strip())] = v.strip()
    else:
        bad += 1
for (sec, k) in sorted(data):
    print(f"{sec}.{k}={data[(sec, k)]}")
print("malformed", bad)
""", [
    ("5\nname = demo\n[db]\nhost = localhost\nport=5432\noops\n", "db.host=localhost\ndb.port=5432\nglobal.name=demo\nmalformed 1\n"),
    ("0\n", "malformed 0\n"),
    ("7\n  # comment\n; another\n[ web ]\nurl = http://x/?a=b&c=d\nempty =\nurl=override\n\n",
     "web.empty=\nweb.url=override\nmalformed 0\n"),
    ("6\n[B]\nk=1\n[a]\nK=2\nk=3\n[B]\n", "B.k=1\na.K=2\na.k=3\nmalformed 0\n"),
    ("4\n[x]\njust text\n= novalue\n[broken\n", "x.=novalue\nmalformed 2\n"),
])

# ---------------------------------------------------------------- 14
emit("t14_nested_lists", "parsing", """
# Nested integer lists

Each line is a nested list literal like `[1, [2, -3], [], [[4]]]`: square brackets, integers
(possibly negative), commas, and optional spaces. For each line compute:
- `sum`: the sum of all integers at any depth (0 if there are none),
- `count`: how many integers there are,
- `depth`: the maximum bracket nesting depth (`[]` has depth 1, `[[ ]]` depth 2),
- `flat`: all integers in order, joined by commas with no spaces (empty if none).

## Input
- Line 1: an integer N.
- Next N lines: one valid list literal each.

## Output
One line per list: `sum=S count=C depth=D flat=F`.

## Example
Input:
```
2
[1, [2, -3], [], [[4]]]
[]
```
Output:
```
sum=4 count=4 depth=3 flat=1,2,-3,4
sum=0 count=0 depth=1 flat=
```
""", """
import sys
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
for s in lines[1:1 + n]:
    nums = []; depth = 0; best = 0; i = 0
    while i < len(s):
        c = s[i]
        if c == "[":
            depth += 1; best = max(best, depth); i += 1
        elif c == "]":
            depth -= 1; i += 1
        elif c == "-" or c.isdigit():
            j = i + 1
            while j < len(s) and s[j].isdigit():
                j += 1
            nums.append(int(s[i:j])); i = j
        else:
            i += 1
    print(f"sum={sum(nums)} count={len(nums)} depth={best} flat={','.join(map(str, nums))}")
""", [
    ("2\n[1, [2, -3], [], [[4]]]\n[]\n", "sum=4 count=4 depth=3 flat=1,2,-3,4\nsum=0 count=0 depth=1 flat=\n"),
    ("2\n[[[[]]]]\n[ 10 ,20,  -30 ]\n", "sum=0 count=0 depth=4 flat=\nsum=0 count=3 depth=1 flat=10,20,-30\n"),
    ("1\n[[1],[2],[3,[4,[5]]]]\n", "sum=15 count=5 depth=4 flat=1,2,3,4,5\n"),
    ("1\n[-1000000000000,1000000000001]\n", "sum=1 count=2 depth=1 flat=-1000000000000,1000000000001\n"),
])

# ---------------------------------------------------------------- 15
emit("t15_brackets", "parsing", """
# Bracket checker

Check each line for balanced brackets `()`, `[]`, `{}`. All other characters are ignored.

For each line print:
- `OK` if all brackets are balanced and correctly nested;
- `MISMATCH i` if the closing bracket at position i (0-based character index) does not match
  the most recent unclosed opening bracket;
- `UNEXPECTED i` if the closing bracket at position i has no unclosed opening bracket;
- `UNCLOSED i` if the line ends with unclosed brackets, where i is the position of the
  earliest opening bracket that is still unclosed.

Report only the first problem found when scanning left to right (an end-of-line problem comes
after all characters were scanned). Positions count characters (code points).

## Input
- Line 1: an integer N.
- Next N lines: text.

## Output
One result line per input line.

## Example
Input:
```
4
f(a[1]) { }
(]
x)
((a)
```
Output:
```
OK
MISMATCH 1
UNEXPECTED 1
UNCLOSED 0
```
""", """
import sys
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
PAIR = {")": "(", "]": "[", "}": "{"}
for s in lines[1:1 + n]:
    st = []; res = None
    for i, c in enumerate(s):
        if c in "([{":
            st.append((c, i))
        elif c in PAIR:
            if not st:
                res = f"UNEXPECTED {i}"; break
            if st[-1][0] != PAIR[c]:
                res = f"MISMATCH {i}"; break
            st.pop()
    if res is None:
        res = f"UNCLOSED {st[0][1]}" if st else "OK"
    print(res)
""", [
    ("4\nf(a[1]) { }\n(]\nx)\n((a)\n", "OK\nMISMATCH 1\nUNEXPECTED 1\nUNCLOSED 0\n"),
    ("3\n\nno brackets\n{[()()]}\n", "OK\nOK\nOK\n"),
    ("3\n[(])\n{{}\n()[]{}(\n", "MISMATCH 2\nUNCLOSED 0\nUNCLOSED 6\n"),
    ("2\né(ü]\n🥔🥔)\n", "MISMATCH 3\nUNEXPECTED 2\n"),
    ("1\n(()))(\n", "UNEXPECTED 4\n"),
])

# ---------------------------------------------------------------- 16
emit("t16_durations", "parsing", """
# Durations

Each line is a duration written as one or more parts `<number><unit>` with no spaces, where the
unit is `d` (days), `h` (hours), `m` (minutes) or `s` (seconds). Units appear at most once each
and in the order d, h, m, s, but any of them may be missing. Numbers are non-negative integers
and may exceed the normal range (e.g. `90m`).

Convert each duration to a total number of seconds T and print it as `HH:MM:SS`, where
HH = T div 3600 (at least two digits, can be more than 24 or have more digits), MM and SS are
two digits each.

## Input
- Line 1: an integer N.
- Next N lines: durations.

## Output
One `HH:MM:SS` line per duration.

## Example
Input:
```
3
1h30m15s
90m
2d
```
Output:
```
01:30:15
01:30:00
48:00:00
```
""", """
import sys, re
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
MUL = {"d": 86400, "h": 3600, "m": 60, "s": 1}
for s in lines[1:1 + n]:
    t = sum(int(v) * MUL[u] for v, u in re.findall(r"(\\d+)([dhms])", s))
    print(f"{t // 3600:02d}:{t % 3600 // 60:02d}:{t % 60:02d}")
""", [
    ("3\n1h30m15s\n90m\n2d\n", "01:30:15\n01:30:00\n48:00:00\n"),
    ("3\n0s\n59s\n3600s\n", "00:00:00\n00:00:59\n01:00:00\n"),
    ("2\n50d1s\n1d23h59m59s\n", "1200:00:01\n47:59:59\n"),
    ("2\n61m61s\n9h\n", "01:02:01\n09:00:00\n"),
])

# ---------------------------------------------------------------- 17
emit("t17_date_diff", "parsing", """
# Days between dates

For each pair of dates in the proleptic Gregorian calendar (format `YYYY-MM-DD`, years 1600 to
2400), print the number of days from the first date to the second (negative if the second is
earlier). Leap years: divisible by 4, except years divisible by 100 that are not divisible
by 400.

Also print the weekday of the second date (`Mon Tue Wed Thu Fri Sat Sun`). For reference,
2000-01-01 was a Saturday.

## Input
- Line 1: an integer N.
- Next N lines: two dates separated by one space.

## Output
One line per pair: `<days> <weekday of second date>`.

## Example
Input:
```
2
2024-02-28 2024-03-01
2000-01-01 1999-12-31
```
Output:
```
2 Fri
-1 Fri
```
""", """
import sys, datetime
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
WD = "Mon Tue Wed Thu Fri Sat Sun".split()
def d(s):
    y, m, dd = map(int, s.split("-")); return datetime.date(y, m, dd)
for s in lines[1:1 + n]:
    a, b = map(d, s.split())
    print((b - a).days, WD[b.weekday()])
""", [
    ("2\n2024-02-28 2024-03-01\n2000-01-01 1999-12-31\n", "2 Fri\n-1 Fri\n"),
    ("2\n1900-02-28 1900-03-01\n2000-02-28 2000-03-01\n", "1 Thu\n2 Wed\n"),
    ("1\n2020-05-05 2020-05-05\n", "0 Tue\n"),
    ("3\n1600-01-01 2400-12-31\n1970-01-01 2038-01-19\n2100-03-01 2099-03-01\n", None),
])

# ---------------------------------------------------------------- 18
emit("t18_semver_sort", "parsing", """
# Version sort

Sort version strings. A version is `MAJOR.MINOR.PATCH` (non-negative integers without leading
zeros) optionally followed by `-` and a pre-release tag made of dot-separated identifiers
(each identifier is either all digits, or letters/digits/hyphens).

Ordering (a simplified Semantic Versioning 2.0 rule):
1. Compare MAJOR, MINOR, PATCH numerically.
2. A version WITH a pre-release tag is lower than the same version without one.
3. Two pre-release tags are compared identifier by identifier from left to right:
   numeric identifiers compare numerically; alphanumeric ones compare by ASCII order;
   a numeric identifier is lower than an alphanumeric one; if all compared identifiers are
   equal, the tag with fewer identifiers is lower.

Exact duplicate strings keep both copies.

## Input
- Line 1: an integer N, then N lines with one version each.

## Output
The versions in ascending order, one per line.

## Example
Input:
```
4
1.10.0
1.2.0
1.2.0-beta
1.2.0-alpha.1
```
Output:
```
1.2.0-alpha.1
1.2.0-beta
1.2.0
1.10.0
```
""", """
import sys
from functools import cmp_to_key
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
def parse(v):
    core, _, pre = v.partition("-")
    return [int(x) for x in core.split(".")], (pre.split(".") if pre else None)
def cmp_id(a, b):
    an, bn = a.isdigit(), b.isdigit()
    if an and bn:
        return (int(a) > int(b)) - (int(a) < int(b))
    if an != bn:
        return -1 if an else 1
    return (a > b) - (a < b)
def cmp(x, y):
    (cx, px), (cy, py) = parse(x), parse(y)
    if cx != cy:
        return -1 if cx < cy else 1
    if px is None or py is None:
        return (px is None) - (py is None)
    for a, b in zip(px, py):
        c = cmp_id(a, b)
        if c:
            return c
    return (len(px) > len(py)) - (len(px) < len(py))
vs = [l.strip() for l in lines[1:1 + n]]
for v in sorted(vs, key=cmp_to_key(cmp)):
    print(v)
""", [
    ("4\n1.10.0\n1.2.0\n1.2.0-beta\n1.2.0-alpha.1\n", "1.2.0-alpha.1\n1.2.0-beta\n1.2.0\n1.10.0\n"),
    ("8\n1.0.0\n1.0.0-rc.1\n1.0.0-beta.11\n1.0.0-beta.2\n1.0.0-beta\n1.0.0-alpha.beta\n1.0.0-alpha.1\n1.0.0-alpha\n",
     "1.0.0-alpha\n1.0.0-alpha.1\n1.0.0-alpha.beta\n1.0.0-beta\n1.0.0-beta.2\n1.0.0-beta.11\n1.0.0-rc.1\n1.0.0\n"),
    ("3\n0.0.1\n0.0.1\n0.0.0\n", "0.0.0\n0.0.1\n0.0.1\n"),
    ("4\n2.0.0\n10.0.0\n9.99.999\n2.0.0-0\n", "2.0.0-0\n2.0.0\n9.99.999\n10.0.0\n"),
    ("3\n1.0.0-A\n1.0.0-a\n1.0.0-1\n", "1.0.0-1\n1.0.0-A\n1.0.0-a\n"),
])
