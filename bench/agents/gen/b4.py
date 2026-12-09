import random
from fw import emit

R = random.Random(404)

def grid(r, c, p):
    g = [["#" if R.random() < p else "." for _ in range(c)] for _ in range(r)]
    g[0][0] = "S"; g[r - 1][c - 1] = "E"
    return f"{r} {c}\n" + "\n".join("".join(row) for row in g)

# ---------------------------------------------------------------- 27
emit("t27_maze_bfs", "algorithms", """
# Shortest path in a maze

A grid has cells `.` (open), `#` (wall), `S` (start, exactly one) and `E` (end, exactly one).
Moves go up, down, left or right to a non-wall cell. Print the minimum number of moves from S
to E, or `-1` if E cannot be reached.

## Input
- Line 1: integers R and C.
- Next R lines: C characters each.

## Output
One integer.

## Example
Input:
```
3 4
S.#.
.##E
....
```
Output:
```
6
```
""", """
import sys
from collections import deque
lines = sys.stdin.read().split("\\n")
r, c = map(int, lines[0].split())
g = lines[1:1 + r]
for i in range(r):
    for j in range(c):
        if g[i][j] == "S": s = (i, j)
        if g[i][j] == "E": e = (i, j)
dist = {s: 0}; q = deque([s])
while q:
    i, j = q.popleft()
    if (i, j) == e:
        break
    for di, dj in ((1, 0), (-1, 0), (0, 1), (0, -1)):
        ni, nj = i + di, j + dj
        if 0 <= ni < r and 0 <= nj < c and g[ni][nj] != "#" and (ni, nj) not in dist:
            dist[(ni, nj)] = dist[(i, j)] + 1; q.append((ni, nj))
print(dist.get(e, -1))
""", [
    ("3 4\nS.#.\n.##E\n....\n", "6\n"),
    ("1 2\nSE\n", "1\n"),
    ("3 3\nS#.\n##.\n..E\n", "-1\n"),
    ("2 2\nE#\n#S\n", "-1\n"),
    ("1 5\nE...S\n", "4\n"),
    grid(30, 40, 0.18),
    grid(60, 60, 0.3),
])

# ---------------------------------------------------------------- 28
def wgraph(n, m):
    edges = [f"{R.randint(1, n)} {R.randint(1, n)} {R.randint(0, 100)}" for _ in range(m)]
    return f"{n} {m}\n" + "\n".join(edges)

emit("t28_dijkstra", "algorithms", """
# Shortest distances

A directed graph has nodes 1..N and M weighted edges (weights are non-negative integers;
parallel edges and self-loops may appear). Print the shortest distance from node 1 to every
node.

## Input
- Line 1: integers N and M.
- Next M lines: `u v w`, an edge from u to v with weight w.

## Output
N lines: line k is the shortest distance from node 1 to node k, or `INF` if node k is not
reachable. The distance to node 1 is 0.

## Example
Input:
```
4 4
1 2 5
1 3 1
3 2 2
2 1 1
```
Output:
```
0
3
1
INF
```
""", """
import sys, heapq
d = sys.stdin.read().split()
n, m = int(d[0]), int(d[1])
adj = [[] for _ in range(n + 1)]
for i in range(m):
    u, v, w = int(d[2 + 3 * i]), int(d[3 + 3 * i]), int(d[4 + 3 * i])
    adj[u].append((v, w))
dist = [None] * (n + 1); dist[1] = 0
pq = [(0, 1)]
while pq:
    du, u = heapq.heappop(pq)
    if du > dist[u]:
        continue
    for v, w in adj[u]:
        if dist[v] is None or du + w < dist[v]:
            dist[v] = du + w; heapq.heappush(pq, (du + w, v))
for k in range(1, n + 1):
    print("INF" if dist[k] is None else dist[k])
""", [
    ("4 4\n1 2 5\n1 3 1\n3 2 2\n2 1 1\n", "0\n3\n1\nINF\n"),
    ("1 0\n", "0\n"),
    ("3 3\n1 2 0\n2 3 0\n1 3 7\n", "0\n0\n0\n"),
    ("3 4\n1 1 5\n1 2 9\n1 2 4\n2 3 1\n", "0\n4\n5\n"),
    wgraph(50, 200),
    wgraph(2000, 10000),
])

# ---------------------------------------------------------------- 29
emit("t29_topo_sort", "algorithms", """
# Task order

There are N tasks named 1..N and M rules `a b` meaning task a must come before task b.
Print an order of all tasks that obeys every rule. If several orders are possible, print the
lexicographically smallest one (at each step choose the smallest-numbered task whose
prerequisites are all done). If no valid order exists (there is a cycle), print `CYCLE`.

## Input
- Line 1: integers N and M.
- Next M lines: `a b` (duplicates may appear; a != b).

## Output
One line: the order separated by single spaces, or `CYCLE`.

## Example
Input:
```
4 3
3 1
2 4
3 2
```
Output:
```
3 1 2 4
```
""", """
import sys, heapq
d = sys.stdin.read().split()
n, m = int(d[0]), int(d[1])
adj = [[] for _ in range(n + 1)]; indeg = [0] * (n + 1)
for i in range(m):
    a, b = int(d[2 + 2 * i]), int(d[3 + 2 * i])
    adj[a].append(b); indeg[b] += 1
h = [k for k in range(1, n + 1) if indeg[k] == 0]
heapq.heapify(h); out = []
while h:
    u = heapq.heappop(h); out.append(u)
    for v in adj[u]:
        indeg[v] -= 1
        if indeg[v] == 0:
            heapq.heappush(h, v)
print(" ".join(map(str, out)) if len(out) == n else "CYCLE")
""", [
    ("4 3\n3 1\n2 4\n3 2\n", "3 1 2 4\n"),
    ("3 0\n", "1 2 3\n"),
    ("3 3\n1 2\n2 3\n3 1\n", "CYCLE\n"),
    ("4 4\n2 1\n2 1\n4 3\n1 3\n", "2 1 4 3\n"),
    ("5 2\n5 1\n4 1\n", "2 3 4 5 1\n"),
    "200 400\n" + "\n".join(f"{a} {b}" for a, b in (sorted(R.sample(range(1, 201), 2), key=lambda x: R.random() < 2) for _ in range(400))),
])

# ---------------------------------------------------------------- 30
emit("t30_components", "algorithms", """
# Friend circles

N people (1..N) and M friendship pairs. Friendship is symmetric and transitive within a
circle. Answer:
1. the number of circles (connected components; a person with no friends is a circle of 1),
2. the size of the largest circle,
3. for each query `x y`, whether x and y are in the same circle.

## Input
- Line 1: integers N and M.
- Next M lines: `a b`.
- Then a line with an integer Q, then Q lines `x y`.

## Output
Line 1: `circles C`. Line 2: `largest L`. Then one line per query: `yes` or `no`.

## Example
Input:
```
5 3
1 2
2 3
4 5
2
1 3
1 4
```
Output:
```
circles 2
largest 3
yes
no
```
""", """
import sys
sys.setrecursionlimit(10000)
d = sys.stdin.read().split()
n, m = int(d[0]), int(d[1])
p = list(range(n + 1))
def find(x):
    while p[x] != x:
        p[x] = p[p[x]]; x = p[x]
    return x
idx = 2
for _ in range(m):
    a, b = find(int(d[idx])), find(int(d[idx + 1])); idx += 2
    if a != b:
        p[a] = b
q = int(d[idx]); idx += 1
sizes = {}
for k in range(1, n + 1):
    r = find(k); sizes[r] = sizes.get(r, 0) + 1
print("circles", len(sizes))
print("largest", max(sizes.values()))
for _ in range(q):
    x, y = int(d[idx]), int(d[idx + 1]); idx += 2
    print("yes" if find(x) == find(y) else "no")
""", [
    ("5 3\n1 2\n2 3\n4 5\n2\n1 3\n1 4\n", "circles 2\nlargest 3\nyes\nno\n"),
    ("1 0\n1\n1 1\n", "circles 1\nlargest 1\nyes\n"),
    ("4 2\n1 1\n2 3\n0\n", "circles 3\nlargest 2\n"),
    "1000 700\n" + "\n".join(f"{R.randint(1, 1000)} {R.randint(1, 1000)}" for _ in range(700)) + "\n20\n" + "\n".join(f"{R.randint(1, 1000)} {R.randint(1, 1000)}" for _ in range(20)),
])

# ---------------------------------------------------------------- 31
emit("t31_lis", "algorithms", """
# Longest increasing subsequence

Print the length of the longest strictly increasing subsequence (not necessarily contiguous)
of a list of integers. N can be up to 20000.

## Input
- Line 1: an integer N.
- Line 2: N integers (empty when N = 0).

## Output
One integer (0 for an empty list).

## Example
Input:
```
8
10 9 2 5 3 7 101 18
```
Output:
```
4
```
""", """
import sys, bisect
d = sys.stdin.read().split()
n = int(d[0]); a = list(map(int, d[1:1 + n]))
t = []
for x in a:
    i = bisect.bisect_left(t, x)
    if i == len(t): t.append(x)
    else: t[i] = x
print(len(t))
""", [
    ("8\n10 9 2 5 3 7 101 18\n", "4\n"),
    ("0\n\n", "0\n"),
    ("5\n3 3 3 3 3\n", "1\n"),
    ("6\n1 2 3 4 5 6\n", "6\n"),
    ("5\n5 4 3 2 1\n", "1\n"),
    "20000\n" + " ".join(str(R.randint(-100000, 100000)) for _ in range(20000)),
])

# ---------------------------------------------------------------- 32
def rword(n):
    return "".join(R.choice("acgt") for _ in range(n))

emit("t32_edit_distance", "algorithms", """
# Edit distance

For each pair of strings print the Levenshtein distance: the minimum number of single-character
insertions, deletions and substitutions that turn the first string into the second.
Characters are Unicode code points. Strings may be empty.

## Input
- Line 1: an integer N.
- Then 2N lines: the first and second string of each pair, on separate lines.

## Output
One integer per pair.

## Example
Input:
```
2
kitten
sitting
flaw
lawn
```
Output:
```
3
2
```
""", """
import sys
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
for k in range(n):
    a, b = lines[1 + 2 * k], lines[2 + 2 * k]
    prev = list(range(len(b) + 1))
    for i in range(1, len(a) + 1):
        cur = [i] + [0] * len(b)
        for j in range(1, len(b) + 1):
            cur[j] = min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (a[i - 1] != b[j - 1]))
        prev = cur
    print(prev[-1])
""", [
    ("2\nkitten\nsitting\nflaw\nlawn\n", "3\n2\n"),
    ("3\n\nabc\nabc\n\n\n\n", "3\n3\n0\n"),
    ("2\ncafé\ncafe\n🥔🥔\n🥔\n", "1\n1\n"),
    ("1\nintention\nexecution\n", "5\n"),
    f"2\n{rword(300)}\n{rword(280)}\n{rword(150)}\n{rword(200)}\n",
])

# ---------------------------------------------------------------- 33
emit("t33_knapsack", "algorithms", """
# 0/1 knapsack

Choose a subset of N items (each used at most once) with total weight at most W, maximizing the
total value. Also report which items to take: among all optimal subsets, print the one whose
sorted list of item indices is lexicographically smallest.

## Input
- Line 1: integers N and W (0 <= W <= 10000, N <= 100).
- Next N lines: `weight value` (positive integers) for items 1..N.

## Output
Line 1: the maximum total value.
Line 2: the chosen item indices (1-based) in increasing order, separated by spaces
(an empty line if no item is taken).

## Example
Input:
```
4 5
2 3
3 4
4 5
5 6
```
Output:
```
7
1 2
```
""", """
import sys
d = sys.stdin.read().split()
n, W = int(d[0]), int(d[1])
it = [(int(d[2 + 2 * i]), int(d[3 + 2 * i])) for i in range(n)]
# best[i][c] = best value using items i..n-1 with capacity c (suffix DP enables lexicographic choice)
best = [[0] * (W + 1) for _ in range(n + 1)]
for i in range(n - 1, -1, -1):
    w, v = it[i]
    row, nxt = best[i], best[i + 1]
    for c in range(W + 1):
        row[c] = nxt[c]
        if w <= c and nxt[c - w] + v > row[c]:
            row[c] = nxt[c - w] + v
c = W; pick = []
for i in range(n):
    w, v = it[i]
    if w <= c and best[i + 1][c - w] + v == best[i][c]:
        pick.append(i + 1); c -= w
print(best[0][W])
print(" ".join(map(str, pick)))
""", [
    ("4 5\n2 3\n3 4\n4 5\n5 6\n", "7\n1 2\n"),
    ("2 1\n2 5\n3 9\n", "0\n\n"),
    ("3 4\n2 5\n2 5\n4 10\n", "10\n1 2\n"),
    ("3 10\n5 10\n5 10\n10 20\n", "20\n1 2\n"),
    ("0 7\n", "0\n\n"),
    "60 500\n" + "\n".join(f"{R.randint(1, 60)} {R.randint(1, 100)}" for _ in range(60)),
])

# ---------------------------------------------------------------- 34
emit("t34_coin_change", "algorithms", """
# Coin change

Given coin denominations (unlimited supply of each), answer two questions for an amount A:
1. `ways`: the number of different multisets of coins that sum to A (order does not matter),
   modulo 1000000007;
2. `min`: the minimum number of coins that sum to A, or `-1` if impossible.

For A = 0 there is exactly 1 way and the minimum is 0.

## Input
- Line 1: integers K and A (A <= 100000).
- Line 2: K distinct positive denominations.

## Output
Two lines: `ways X` and `min Y`.

## Example
Input:
```
3 5
1 2 5
```
Output:
```
ways 4
min 1
```
""", """
import sys
d = sys.stdin.read().split()
k, a = int(d[0]), int(d[1])
coins = list(map(int, d[2:2 + k]))
MOD = 10 ** 9 + 7
ways = [0] * (a + 1); ways[0] = 1
INF = float("inf"); mn = [INF] * (a + 1); mn[0] = 0
for c in coins:
    for x in range(c, a + 1):
        ways[x] = (ways[x] + ways[x - c]) % MOD
        if mn[x - c] + 1 < mn[x]:
            mn[x] = mn[x - c] + 1
print("ways", ways[a])
print("min", -1 if mn[a] == INF else mn[a])
""", [
    ("3 5\n1 2 5\n", "ways 4\nmin 1\n"),
    ("1 3\n2\n", "ways 0\nmin -1\n"),
    ("2 0\n3 7\n", "ways 1\nmin 0\n"),
    ("3 6\n1 3 4\n", "ways 4\nmin 2\n"),
    ("6 100000\n1 2 5 10 20 50\n", None),
])

# ---------------------------------------------------------------- 35
emit("t35_lcs", "algorithms", """
# Longest common subsequence

For two strings print the length of their longest common subsequence and one such subsequence:
the one obtained by this exact backtracking rule on the standard DP table
`L[i][j]` (LCS length of the first i characters of A and the first j characters of B):
start at i = len(A), j = len(B); while i > 0 and j > 0: if A[i-1] == B[j-1], take that
character and move to (i-1, j-1); otherwise if L[i-1][j] >= L[i][j-1] move to (i-1, j), else
move to (i, j-1). The taken characters, reversed, form the subsequence.

## Input
- Line 1: string A. Line 2: string B. (ASCII, may be empty, length <= 2000.)

## Output
Line 1: the length. Line 2: the subsequence (an empty line if the length is 0).

## Example
Input:
```
ABCBDAB
BDCABA
```
Output:
```
4
BCBA
```
""", """
import sys
lines = sys.stdin.read().split("\\n")
a, b = lines[0], lines[1]
n, m = len(a), len(b)
L = [[0] * (m + 1) for _ in range(n + 1)]
for i in range(1, n + 1):
    for j in range(1, m + 1):
        L[i][j] = L[i - 1][j - 1] + 1 if a[i - 1] == b[j - 1] else max(L[i - 1][j], L[i][j - 1])
i, j = n, m; out = []
while i > 0 and j > 0:
    if a[i - 1] == b[j - 1]:
        out.append(a[i - 1]); i -= 1; j -= 1
    elif L[i - 1][j] >= L[i][j - 1]:
        i -= 1
    else:
        j -= 1
print(L[n][m])
print("".join(reversed(out)))
""", [
    ("ABCBDAB\nBDCABA\n", "4\nBCBA\n"),
    ("\nabc\n", "0\n\n"),
    ("abc\nxyz\n", "0\n\n"),
    ("same\nsame\n", "4\nsame\n"),
    (rword(800) + "\n" + rword(900) + "\n", None),
])

# ---------------------------------------------------------------- 36
emit("t36_primes_range", "algorithms", """
# Primes in ranges

For each query `a b` (1 <= a <= b <= 2000000) print how many primes p satisfy a <= p <= b, and
the largest such prime (or `-` if there is none). There can be up to 1000 queries, so
precompute.

## Input
- Line 1: an integer Q, then Q lines `a b`.

## Output
One line per query: `count largest`.

## Example
Input:
```
3
1 10
14 16
1 2
```
Output:
```
4 7
0 -
1 2
```
""", """
import sys
d = sys.stdin.read().split()
q = int(d[0])
qs = [(int(d[1 + 2 * i]), int(d[2 + 2 * i])) for i in range(q)]
N = max([b for _, b in qs] + [2])
sieve = bytearray([1]) * (N + 1); sieve[0] = sieve[1] = 0
for i in range(2, int(N ** 0.5) + 1):
    if sieve[i]:
        sieve[i * i::i] = bytearray(len(range(i * i, N + 1, i)))
cnt = [0] * (N + 1); last = [-1] * (N + 1); c = 0; lp = -1
for i in range(N + 1):
    if sieve[i]: c += 1; lp = i
    cnt[i] = c; last[i] = lp
for a, b in qs:
    k = cnt[b] - cnt[a - 1]
    print(k, last[b] if k else "-")
""", [
    ("3\n1 10\n14 16\n1 2\n", "4 7\n0 -\n1 2\n"),
    ("2\n1 1\n2 2\n", "0 -\n1 2\n"),
    ("1\n1 2000000\n", "148933 1999993\n"),
    "50\n" + "\n".join(f"{a} {a + R.randint(0, 5000)}" for a in (R.randint(1, 1990000) for _ in range(50))),
])

# ---------------------------------------------------------------- 37
emit("t37_n_queens", "algorithms", """
# N queens

For each N, print the number of ways to place N queens on an N x N chessboard so that no two
attack each other (same row, column or diagonal), and the first solution in lexicographic
order, written as the column (1-based) of the queen in each row from top to bottom.

## Input
- Line 1: an integer T, then T lines with N (1 <= N <= 10).

## Output
One line per N: `count` followed by the first solution's columns, all separated by single
spaces; if there is no solution, print just `0`.

## Example
Input:
```
2
4
3
```
Output:
```
2 2 4 1 3
0
```
""", """
import sys
d = sys.stdin.read().split()
for n in map(int, d[1:1 + int(d[0])]):
    cols = []; count = 0; first = None
    def go(r, used, d1, d2):
        global count, first
        if r == n:
            count += 1
            if first is None: first = list(cols)
            return
        for c in range(n):
            if c not in used and (r - c) not in d1 and (r + c) not in d2:
                cols.append(c + 1)
                go(r + 1, used | {c}, d1 | {r - c}, d2 | {r + c})
                cols.pop()
    go(0, frozenset(), frozenset(), frozenset())
    print(" ".join(map(str, [count] + (first or []))))
""", [
    ("2\n4\n3\n", "2 2 4 1 3\n0\n"),
    ("2\n1\n2\n", "1 1\n0\n"),
    ("1\n8\n", "92 1 5 8 6 3 7 2 4\n"),
    ("2\n6\n10\n", None),
])

# ---------------------------------------------------------------- 38
emit("t38_lower_bound", "algorithms", """
# Sorted lookups

Given a sorted (non-decreasing) list of N integers and Q queries, answer each query `x` with
three numbers:
- the index of the first element >= x (N if none),
- the index of the first element > x (N if none),
- how many elements equal x.

N and Q can each be up to 100000.

## Input
- Line 1: integer N; line 2: the N sorted integers (empty when N = 0).
- Line 3: integer Q; line 4: Q query integers.

## Output
One line per query: `lo hi count` (0-based indices).

## Example
Input:
```
6
1 2 2 2 5 9
4
2
0
6
9
```
Output:
```
1 4 3
0 0 0
5 5 0
5 6 1
```

(The queries may be given on one line or on separate lines; treat all whitespace alike.)
""", """
import sys, bisect
d = sys.stdin.read().split()
n = int(d[0]); a = list(map(int, d[1:1 + n]))
q = int(d[1 + n]); out = []
for x in map(int, d[2 + n:2 + n + q]):
    lo = bisect.bisect_left(a, x); hi = bisect.bisect_right(a, x)
    out.append(f"{lo} {hi} {hi - lo}")
print("\\n".join(out))
""", [
    ("6\n1 2 2 2 5 9\n4\n2\n0\n6\n9\n", "1 4 3\n0 0 0\n5 5 0\n5 6 1\n"),
    ("0\n\n2\n5 -5\n", "0 0 0\n0 0 0\n"),
    ("3\n7 7 7\n3\n7 6 8\n", "0 3 3\n0 0 0\n3 3 0\n"),
    "100000\n" + " ".join(map(str, sorted(R.randint(-10**6, 10**6) for _ in range(100000)))) + "\n2000\n" + " ".join(str(R.randint(-10**6 - 5, 10**6 + 5)) for _ in range(2000)),
])

# ---------------------------------------------------------------- 39
NAMES = ["ann", "bob", "cy", "dee", "eve", "fay", "gus", "hal"]
emit("t39_multi_key_sort", "algorithms", """
# Leaderboard sort

Sort records `name age score` by:
1. score, highest first;
2. then age, youngest (smallest) first;
3. then keep the original input order (stable).

Then print the records with their rank. Records with the same score AND the same age share a
rank; the next different record gets rank = 1 + its 0-based position in the sorted list
("1224" ranking).

## Input
- Line 1: an integer N, then N lines `name age score` (name has no spaces; age and score are
  integers; names may repeat).

## Output
N lines: `rank name age score`.

## Example
Input:
```
4
ann 30 90
bob 25 90
cy 25 90
dee 40 95
```
Output:
```
1 dee 40 95
2 bob 25 90
2 cy 25 90
4 ann 30 90
```
""", """
import sys
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
recs = []
for line in lines[1:1 + n]:
    name, age, score = line.split()
    recs.append((name, int(age), int(score)))
recs.sort(key=lambda r: (-r[2], r[1]))
rank = 0
for i, r in enumerate(recs):
    if i == 0 or (r[1], r[2]) != (recs[i - 1][1], recs[i - 1][2]):
        rank = i + 1
    print(rank, *r)
""", [
    ("4\nann 30 90\nbob 25 90\ncy 25 90\ndee 40 95\n", "1 dee 40 95\n2 bob 25 90\n2 cy 25 90\n4 ann 30 90\n"),
    ("1\nsolo 1 -5\n", "1 solo 1 -5\n"),
    ("3\nz 20 10\na 20 10\nm 20 10\n", "1 z 20 10\n1 a 20 10\n1 m 20 10\n"),
    "40\n" + "\n".join(f"{R.choice(NAMES)} {R.randint(18, 22)} {R.randint(0, 5) * 10}" for _ in range(40)),
])
