"""E6 fresh task set (15 tasks, ids e601..e615). `python3 gen/e6_fresh.py` writes tasks/e6*/ and
sets/fresh.txt. Written BEFORE the E6 re-measurement and never used for tuning; the Python
reference defines every expected output. Fixed seed."""
import json
import os
import random
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TASKS = os.path.join(HERE, "..", "tasks")
SETS = os.path.join(HERE, "..", "sets")
rng = random.Random(20261013)

T = {}


def task(tid, cat, title, body, ref, example, gen):
    T[tid] = dict(cat=cat, title=title, body=body, ref=ref, example=example, gen=gen)


# 1 ---------------------------------------------------------------------------------------------
task("e601_log_levels", "parsing", "Log level counts",
"""Each log line is `LEVEL message...` where LEVEL is one word (any case in the input, for example
`warn`, `WARN`, `Warn` are the same level). Count the lines per level (compare in upper case). Print
one line `LEVEL count` per level, most frequent first, ties by level name. Blank lines are skipped.

## Input
- Line 1: integer N, then N lines (some may be blank).

## Output
One line per level: `LEVEL count`. If there are no levels, print nothing.""",
'''import sys
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
cnt = {}
for ln in lines[1:1 + n]:
    ln = ln.strip()
    if not ln:
        continue
    lv = ln.split()[0].upper()
    cnt[lv] = cnt.get(lv, 0) + 1
for lv, c in sorted(cnt.items(), key=lambda kv: (-kv[1], kv[0])):
    print(lv, c)
''', "5\nINFO started\nwarn disk low\n\nERROR failed\nInfo done\n",
lambda r: [f"{len(L)}\n" + "\n".join(L) + "\n" for L in [
    ["INFO a", "warn b", "", "ERROR c", "Info d"][:r.randint(0, 5)],
    [r.choice(["INFO", "Warn", "error", "debug", "ERROR", "WARN", "", "trace x"]) + " m" + str(i) for i in range(40)],
    ["", "", ""],
    [r.choice(["a", "B", "c", "A", "b"]) + " " + "x" * r.randint(0, 3) for _ in range(500)],
]])

# 2 ---------------------------------------------------------------------------------------------
task("e602_longest_run", "lists", "Longest run",
"""Given a list of integers, find the longest run of equal consecutive values. Print its length and
the value. If several runs have the same length, take the earliest one.

## Input
- Line 1: integer N (0 <= N). Line 2: N integers (the line may be empty when N is 0).

## Output
`length value`, or `0 -` when the list is empty.""",
'''import sys
d = sys.stdin.read().split()
n = int(d[0]); xs = [int(x) for x in d[1:1 + n]]
if not xs:
    print("0 -")
else:
    best = (0, None); i = 0
    while i < len(xs):
        j = i
        while j < len(xs) and xs[j] == xs[i]:
            j += 1
        if j - i > best[0]:
            best = (j - i, xs[i])
        i = j
    print(best[0], best[1])
''', "7\n1 1 2 2 2 3 3\n",
lambda r: ["0\n\n", "1\n-5\n", "6\n4 4 4 -1 -1 -1\n"] + [
    f"{n}\n" + " ".join(str(r.choice([0, 1, 2, -3])) for _ in range(n)) + "\n" for n in (20, 300, 100000)])

# 3 ---------------------------------------------------------------------------------------------
task("e603_matrix_report", "lists", "Matrix transpose and sums",
"""Read an R x C matrix of integers. Print its transpose (C rows of R numbers), then a line
`rows: ...` with the sum of each row and a line `cols: ...` with the sum of each column. Numbers on
a line are separated by single spaces.

## Input
- Line 1: R and C (1 <= R, C). Next R lines: C integers each.

## Output
C lines (the transpose), then `rows: ...`, then `cols: ...`.""",
'''import sys
d = sys.stdin.read().split()
R, C = int(d[0]), int(d[1])
m = [[int(d[2 + i * C + j]) for j in range(C)] for i in range(R)]
for j in range(C):
    print(" ".join(str(m[i][j]) for i in range(R)))
print("rows: " + " ".join(str(sum(r)) for r in m))
print("cols: " + " ".join(str(sum(m[i][j] for i in range(R))) for j in range(C)))
''', "2 3\n1 2 3\n4 5 6\n",
lambda r: ["1 1\n7\n", "1 4\n1 -2 3 -4\n", "4 1\n1\n2\n3\n4\n"] + [
    (lambda R, C: f"{R} {C}\n" + "\n".join(" ".join(str(r.randint(-50, 50)) for _ in range(C)) for _ in range(R)) + "\n")(r.randint(2, 9), r.randint(2, 9)) for _ in range(3)] + [
    (lambda R, C: f"{R} {C}\n" + "\n".join(" ".join(str(r.randint(-9, 9)) for _ in range(C)) for _ in range(R)) + "\n")(300, 200)])

# 4 ---------------------------------------------------------------------------------------------
task("e604_prime_factors", "numeric", "Prime factorisation",
"""For each query integer n (2 <= n <= 10^12) print its prime factorisation in increasing order of
prime as `p^e` terms joined by ` * `, but write a prime with exponent 1 as just `p`.

## Input
- Line 1: integer Q. Next Q lines: one integer n each.

## Output
One line per query.""",
'''import sys
d = sys.stdin.read().split()
q = int(d[0])
for k in range(1, q + 1):
    n = int(d[k]); parts = []; p = 2
    while p * p <= n:
        if n % p == 0:
            e = 0
            while n % p == 0:
                n //= p; e += 1
            parts.append(str(p) if e == 1 else f"{p}^{e}")
        p += 1 if p == 2 else 2
    if n > 1:
        parts.append(str(n))
    print(" * ".join(parts))
''', "4\n12\n17\n360\n1024\n",
lambda r: ["3\n2\n3\n4\n", "2\n999999999989\n1000000000000\n", "3\n999966000289\n600851475143\n97\n"] + [
    f"{q}\n" + "\n".join(str(r.randint(2, 10**r.randint(1, 8))) for _ in range(q)) + "\n" for q in (20, 40)])

# 5 ---------------------------------------------------------------------------------------------
task("e605_histogram", "formatting", "Text histogram",
"""Given non-negative integers and a bucket width W, print a histogram. Bucket k covers
`[k*W, k*W+W-1]`. Print every bucket from 0 up to the bucket of the largest value (including empty
ones). Each line is the range written `lo-hi`, right-aligned to the width of the widest range label,
then ` | ` and one `#` per value in the bucket.

## Input
- Line 1: W and N. Line 2: N integers (empty line if N is 0).

## Output
One line per bucket; nothing if N is 0.""",
'''import sys
d = sys.stdin.read().split()
w, n = int(d[0]), int(d[1]); xs = [int(x) for x in d[2:2 + n]]
if xs:
    nb = max(xs) // w + 1
    cnt = [0] * nb
    for x in xs:
        cnt[x // w] += 1
    labels = [f"{k * w}-{k * w + w - 1}" for k in range(nb)]
    wd = max(len(s) for s in labels)
    for s, c in zip(labels, cnt):
        print(s.rjust(wd) + " | " + "#" * c)
''', "10 6\n3 14 15 9 26 5\n",
lambda r: ["5 0\n\n", "1 3\n0 0 2\n", "100 4\n5 1000 999 100\n"] + [
    (lambda w, n, hi: f"{w} {n}\n" + " ".join(str(r.randint(0, hi)) for _ in range(n)) + "\n")(r.randint(1, 20), r.randint(5, 60), r.choice([30, 200])) for _ in range(4)])

# 6 ---------------------------------------------------------------------------------------------
task("e606_ledger", "data", "Bank ledger",
"""Process N transactions in order. Each is `ACCOUNT KIND AMOUNT` where KIND is `deposit` or
`withdraw` and AMOUNT is a positive integer. A withdrawal that would make the balance negative is
rejected (the balance stays) and counted. New accounts start at 0. After all transactions print each
account as `ACCOUNT BALANCE`, sorted by account name, then a final line `rejected K`.

## Input
- Line 1: integer N. Next N lines: transactions.

## Output
One line per account (sorted), then `rejected K`.""",
'''import sys
lines = sys.stdin.read().split("\\n")
n = int(lines[0]); bal = {}; rej = 0
for ln in lines[1:1 + n]:
    a, k, v = ln.split(); v = int(v)
    bal.setdefault(a, 0)
    if k == "deposit":
        bal[a] += v
    elif bal[a] >= v:
        bal[a] -= v
    else:
        rej += 1
for a in sorted(bal):
    print(a, bal[a])
print("rejected", rej)
''', "5\nbob deposit 50\namy withdraw 10\namy deposit 30\nbob withdraw 20\namy withdraw 31\n",
lambda r: ["0\n", "1\nzed withdraw 5\n", "2\na deposit 1\na withdraw 1\n"] + [
    f"{n}\n" + "\n".join(f"{r.choice(['amy','bob','cy','dee','Eve','al'][:k])} {r.choice(['deposit','withdraw'])} {r.randint(1, 100)}" for _ in range(n)) + "\n" for n, k in ((30, 3), (200, 6), (5000, 6))])

# 7 ---------------------------------------------------------------------------------------------
task("e607_islands", "algorithms", "Islands",
"""A grid has land `#` and water `.`. An island is a group of land cells connected up, down, left or
right. Print the number of islands and the area (cell count) of the largest island.

## Input
- Line 1: R and C. Next R lines: C characters each.

## Output
`count largest` (largest is 0 when there is no land).""",
'''import sys
from collections import deque
lines = sys.stdin.read().split()
R, C = int(lines[0]), int(lines[1]); g = lines[2:2 + R]
seen = [[False] * C for _ in range(R)]; cnt = 0; best = 0
for i in range(R):
    for j in range(C):
        if g[i][j] == "#" and not seen[i][j]:
            cnt += 1; seen[i][j] = True; q = deque([(i, j)]); a = 0
            while q:
                x, y = q.popleft(); a += 1
                for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                    u, v = x + dx, y + dy
                    if 0 <= u < R and 0 <= v < C and g[u][v] == "#" and not seen[u][v]:
                        seen[u][v] = True; q.append((u, v))
            best = max(best, a)
print(cnt, best)
''', "3 5\n#..##\n#...#\n..#..\n",
lambda r: ["1 1\n.\n", "1 1\n#\n", "2 3\n###\n###\n"] + [
    (lambda R, C, p: f"{R} {C}\n" + "\n".join("".join("#" if r.random() < p else "." for _ in range(C)) for _ in range(R)) + "\n")(R, C, p)
    for R, C, p in ((5, 8, 0.4), (12, 12, 0.5), (50, 60, 0.45), (400, 400, 0.58))])

# 8 ---------------------------------------------------------------------------------------------
task("e608_knight", "algorithms", "Knight moves",
"""On an N x N chessboard with coordinates 0..N-1, a knight moves in the usual L-shape (two squares in
one direction and one in the other). For each query print the minimum number of moves from
(r1, c1) to (r2, c2), or -1 if it cannot get there.

## Input
- Line 1: N and Q. Next Q lines: `r1 c1 r2 c2`.

## Output
One integer per query.""",
'''import sys
from collections import deque
d = sys.stdin.read().split()
N, Q = int(d[0]), int(d[1])
for k in range(Q):
    r1, c1, r2, c2 = (int(x) for x in d[2 + 4 * k: 6 + 4 * k])
    dist = {(r1, c1): 0}; q = deque([(r1, c1)])
    while q and (r2, c2) not in dist:
        x, y = q.popleft()
        for dx, dy in ((1, 2), (2, 1), (-1, 2), (-2, 1), (1, -2), (2, -1), (-1, -2), (-2, -1)):
            u, v = x + dx, y + dy
            if 0 <= u < N and 0 <= v < N and (u, v) not in dist:
                dist[(u, v)] = dist[(x, y)] + 1; q.append((u, v))
    print(dist.get((r2, c2), -1))
''', "8 3\n0 0 7 7\n0 0 0 0\n0 0 1 1\n",
lambda r: ["1 1\n0 0 0 0\n", "2 1\n0 0 1 1\n", "3 2\n0 0 2 2\n1 1 0 0\n", "5 4\n0 0 4 4\n2 2 2 2\n0 1 3 3\n4 0 0 4\n"] + [
    (lambda N, Q: f"{N} {Q}\n" + "\n".join(" ".join(str(r.randrange(N)) for _ in range(4)) for _ in range(Q)) + "\n")(N, Q) for N, Q in ((8, 10), (50, 20), (150, 6))])

# 9 ---------------------------------------------------------------------------------------------
task("e609_range_sums", "lists", "Range sums",
"""Given an array of N integers, answer Q queries `l r` (1-based, inclusive, l <= r) with the sum of
elements l..r. N and Q can be 200000, so each query must be fast.

## Input
- Line 1: N and Q. Line 2: N integers. Next Q lines: `l r`.

## Output
One integer per query.""",
'''import sys
d = sys.stdin.read().split()
n, q = int(d[0]), int(d[1])
pre = [0]
for x in d[2:2 + n]:
    pre.append(pre[-1] + int(x))
p = 2 + n
out = []
for k in range(q):
    l, r = int(d[p + 2 * k]), int(d[p + 2 * k + 1])
    out.append(str(pre[r] - pre[l - 1]))
print("\\n".join(out))
''', "5 3\n1 -2 3 4 5\n1 5\n2 3\n5 5\n",
lambda r: ["1 1\n-7\n1 1\n"] + [
    (lambda n, q: f"{n} {q}\n" + " ".join(str(r.randint(-10**9, 10**9)) for _ in range(n)) + "\n" + "\n".join((lambda a, b: f"{min(a,b)} {max(a,b)}")(r.randint(1, n), r.randint(1, n)) for _ in range(q)) + "\n")(n, q)
    for n, q in ((10, 10), (1000, 500), (200000, 200000), (200000, 1))])

# 10 --------------------------------------------------------------------------------------------
task("e610_clock_add", "formatting", "Clock arithmetic",
"""Each line has a 24-hour time `HH:MM` and a number of minutes M (possibly negative) to add. Print
the resulting time in 12-hour form `H:MM AM` or `H:MM PM` (hour without a leading zero; 12:00 AM is
midnight, 12:00 PM is noon). The day wraps around in both directions.

## Input
- Line 1: integer N. Next N lines: `HH:MM M`.

## Output
One time per line.""",
'''import sys
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
for ln in lines[1:1 + n]:
    t, m = ln.split()
    h, mi = t.split(":")
    tot = (int(h) * 60 + int(mi) + int(m)) % 1440
    hh, mm = divmod(tot, 60)
    suf = "AM" if hh < 12 else "PM"
    h12 = hh % 12 or 12
    print(f"{h12}:{mm:02d} {suf}")
''', "4\n09:05 0\n23:59 2\n00:00 -1\n12:00 60\n",
lambda r: ["1\n00:00 0\n", "3\n12:00 0\n00:30 -30\n11:59 1\n", "2\n13:07 100000\n05:45 -99999\n"] + [
    f"{n}\n" + "\n".join(f"{r.randint(0,23):02d}:{r.randint(0,59):02d} {r.randint(-3000, 3000)}" for _ in range(n)) + "\n" for n in (15, 200)])

# 11 --------------------------------------------------------------------------------------------
task("e611_vigenere", "text", "Vigenere cipher",
"""Encode or decode a text with a Vigenere key (letters only, case-insensitive; the key letter `a` is
a shift of 0, `b` is 1, and so on). Only letters of the text are shifted; the key advances only on
letters. Letter case is kept. Other characters are copied unchanged.

## Input
- Line 1: `enc` or `dec`. Line 2: the key. Line 3 onward: the text (may have several lines; the key
  position continues across lines).

## Output
The transformed text, same line structure.""",
'''import sys
data = sys.stdin.read().split("\\n")
mode, key = data[0].strip(), data[1].strip().lower()
text = "\\n".join(data[2:])
out = []; k = 0
for ch in text:
    if ch.isalpha() and ch.isascii():
        s = ord(key[k % len(key)]) - 97
        k += 1
        if mode == "dec":
            s = -s
        base = 65 if ch.isupper() else 97
        out.append(chr((ord(ch) - base + s) % 26 + base))
    else:
        out.append(ch)
sys.stdout.write("".join(out))
''', "enc\nkey\nHello, World!\n",
lambda r: ["enc\na\nunchanged text 123\n", "dec\nz\nAbc xyz\n", "enc\nLemon\nATTACK AT DAWN\n"] + [
    f"{r.choice(['enc','dec'])}\n{''.join(r.choice('abcxyzQ') for _ in range(r.randint(1, 8)))}\n" + "\n".join(" ".join("".join(r.choice('abcdefghijklmnopqrstuvwxyzABCDEFGHIJ,.!') for _ in range(r.randint(1, 8))) for _ in range(r.randint(0, 6))) for _ in range(r.randint(1, 5))) + "\n"
    for _ in range(4)])

# 12 --------------------------------------------------------------------------------------------
task("e612_inventory_diff", "data", "Inventory difference",
"""Two inventories list `item quantity` pairs (an item may repeat inside one inventory: quantities
add up). Compare inventory A to inventory B. Print, for every item that appears in either (sorted by
name), a line `item: A -> B` showing the totals (0 when missing) but only when the totals differ.
Print `same` if there are no differences.

## Input
- Line 1: integers N and M. Next N lines: inventory A. Next M lines: inventory B.

## Output
The differing items, or `same`.""",
'''import sys
d = sys.stdin.read().split()
n, m = int(d[0]), int(d[1])
def load(off, cnt):
    inv = {}
    for k in range(cnt):
        it, q = d[off + 2 * k], int(d[off + 2 * k + 1])
        inv[it] = inv.get(it, 0) + q
    return inv
A = load(2, n); B = load(2 + 2 * n, m)
diff = [it for it in sorted(set(A) | set(B)) if A.get(it, 0) != B.get(it, 0)]
if not diff:
    print("same")
for it in diff:
    print(f"{it}: {A.get(it, 0)} -> {B.get(it, 0)}")
''', "3 3\napple 5\npear 2\napple 1\npear 2\nfig 4\napple 6\n",
lambda r: ["0 0\n", "1 1\nx 1\nx 1\n", "2 0\na 1\nb 2\n", "2 2\na 1\na 1\na 2\nb 0\n"] + [
    (lambda n, m: f"{n} {m}\n" + "\n".join(f"{r.choice('abcdefgh')}{r.choice(['', 'z'])} {r.randint(0, 5)}" for _ in range(n + m)) + "\n")(r.randint(1, 15), r.randint(1, 15)) for _ in range(4)])

# 13 --------------------------------------------------------------------------------------------
task("e613_collatz_longest", "numeric", "Longest Collatz chain",
"""The Collatz chain of n repeats: if n is even halve it, otherwise replace it by 3n + 1, until it
reaches 1. Its length is the number of numbers in the chain, including n and 1. For each query N
(1 <= N <= 100000) print the starting number in 1..N with the longest chain and that length (the
smallest start wins a tie).

## Input
- Line 1: Q. Next Q lines: N.

## Output
`start length` per query.""",
'''import sys
d = sys.stdin.read().split()
q = int(d[0]); qs = [int(x) for x in d[1:1 + q]]
top = max(qs) if qs else 1
best = [(0, 0)] * (top + 1)
b = (1, 1)
for n in range(1, top + 1):
    x, c = n, 1
    while x != 1:
        x = x // 2 if x % 2 == 0 else 3 * x + 1
        c += 1
    if c > b[1]:
        b = (n, c)
    best[n] = b
for n in qs:
    print(best[n][0], best[n][1])
''', "3\n1\n10\n30\n",
lambda r: ["1\n1\n", "2\n2\n3\n", "1\n100000\n", "4\n97\n98\n99\n27\n"] + [
    f"{q}\n" + "\n".join(str(r.randint(1, 100000)) for _ in range(q)) + "\n" for q in (5, 20)])

# 14 --------------------------------------------------------------------------------------------
task("e614_grid_paths", "algorithms", "Grid paths with blocks",
"""A grid has open cells `.` and blocked cells `#`. Starting at the top-left cell, you may move only
right or down through open cells. Print the number of different paths to the bottom-right cell, modulo
1000000007 (0 if the start or the goal is blocked or no path exists).

## Input
- Line 1: R and C. Next R lines: C characters each.

## Output
One integer.""",
'''import sys
d = sys.stdin.read().split()
R, C = int(d[0]), int(d[1]); g = d[2:2 + R]; M = 1000000007
dp = [[0] * C for _ in range(R)]
if g[0][0] == "." and g[R - 1][C - 1] == ".":
    dp[0][0] = 1
    for i in range(R):
        for j in range(C):
            if g[i][j] == "#" or (i == 0 and j == 0):
                continue
            dp[i][j] = ((dp[i - 1][j] if i else 0) + (dp[i][j - 1] if j else 0)) % M
print(dp[R - 1][C - 1] if g[0][0] == "." and g[R - 1][C - 1] == "." else 0)
''', "3 3\n...\n.#.\n...\n",
lambda r: ["1 1\n.\n", "1 1\n#\n", "2 2\n.#\n#.\n", "3 4\n....\n....\n....\n"] + [
    (lambda R, C, p: f"{R} {C}\n" + "\n".join("".join("#" if (r.random() < p and (i, j) not in ((0, 0), (R - 1, C - 1))) else "." for j in range(C)) for i in range(R)) + "\n")(R, C, p)
    for R, C, p in ((6, 7, 0.2), (40, 40, 0.1), (1000, 1000, 0.05))])

# 15 --------------------------------------------------------------------------------------------
task("e615_stack_machine", "parsing", "Stack machine",
"""Run a program for a tiny stack machine. Instructions, one per line: `PUSH n`, `POP`, `DUP`,
`SWAP`, `ADD`, `SUB`, `MUL`, `PRINT` (print the top without removing it). `SUB` computes
`second - top` (the value pushed earlier minus the later one), and likewise for the others. If an
instruction needs more values than the stack has, or is not one of the above, print
`ERROR line K` (K is its 1-based line number among the program lines) and stop; output printed
before stays. Empty lines are ignored but still count as lines.

## Input
- Line 1: integer N (number of program lines). Next N lines: the program.

## Output
Printed values, one per line, then possibly an `ERROR` line.""",
'''import sys
lines = sys.stdin.read().split("\\n")
n = int(lines[0]); st = []
for k, ln in enumerate(lines[1:1 + n], 1):
    p = ln.split()
    if not p:
        continue
    op = p[0]; ok = True
    if op == "PUSH" and len(p) == 2:
        st.append(int(p[1]))
    elif op == "POP" and len(st) >= 1:
        st.pop()
    elif op == "DUP" and len(st) >= 1:
        st.append(st[-1])
    elif op == "SWAP" and len(st) >= 2:
        st[-1], st[-2] = st[-2], st[-1]
    elif op in ("ADD", "SUB", "MUL") and len(st) >= 2:
        b = st.pop(); a = st.pop()
        st.append(a + b if op == "ADD" else a - b if op == "SUB" else a * b)
    elif op == "PRINT" and len(st) >= 1:
        print(st[-1])
    else:
        print(f"ERROR line {k}")
        break
''', "6\nPUSH 3\nPUSH 4\nADD\nPRINT\nPUSH 10\nSUB\n",
lambda r: ["0\n", "2\nPUSH 1\nPOP\n", "3\nPUSH 5\nSUB\nPRINT\n", "4\nPUSH 2\n\nDUP\nFROB\n", "5\nPUSH 2\nPUSH 7\nSWAP\nSUB\nPRINT\n"] + [
    (lambda n: f"{n}\n" + "\n".join(r.choice(["PUSH %d" % r.randint(-9, 9), "PUSH %d" % r.randint(0, 5), "DUP", "ADD", "SUB", "MUL", "SWAP", "PRINT", "POP", ""]) for _ in range(n)) + "\n")(r.randint(5, 40)) for _ in range(4)])


def run_ref(path, inp):
    r = subprocess.run([sys.executable, path], input=inp, capture_output=True, text=True, timeout=120)
    if r.returncode != 0:
        raise SystemExit(f"{path} failed: {r.stderr[-500:]}")
    return r.stdout


def main():
    ids = []
    for tid, t in T.items():
        d = os.path.join(TASKS, tid)
        os.makedirs(os.path.join(d, "tests"), exist_ok=True)
        ref = os.path.join(d, "ref.py")
        open(ref, "w").write(t["ref"])
        ex_out = run_ref(ref, t["example"])
        md = (f"# {t['title']}\n\n{t['body']}\n\n## Example\nInput:\n```\n{t['example'].rstrip(chr(10))}\n```\n"
              f"Output:\n```\n{ex_out.rstrip(chr(10))}\n```\n")
        open(os.path.join(d, "task.md"), "w").write(md)
        json.dump({"id": tid, "category": t["cat"], "compare": "exact", "tags": ["e6-fresh"]}, open(os.path.join(d, "task.json"), "w"), indent=2)
        open(os.path.join(d, "task.json"), "a").write("\n")
        rr = random.Random(hash(tid) & 0xffff or 1)
        rr.seed(tid)
        for k, inp in enumerate(t["gen"](rr), 1):
            open(os.path.join(d, "tests", f"{k:02d}.in"), "w").write(inp)
            open(os.path.join(d, "tests", f"{k:02d}.out"), "w").write(run_ref(ref, inp))
        ids.append(tid)
    os.makedirs(SETS, exist_ok=True)
    open(os.path.join(SETS, "fresh.txt"), "w").write(
        "# fresh: 15 clean tasks written for E6 before the re-measurement; never tuned on\n"
        "# generated by gen/e6_fresh.py; one task id per line\n" + "".join(i + "\n" for i in ids))
    print(len(ids), "tasks")


if __name__ == "__main__":
    main()
