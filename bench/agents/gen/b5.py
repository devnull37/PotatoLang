import random, math
from fw import emit

R = random.Random(505)

# ---------------------------------------------------------------- 40
emit("t40_thousands", "formatting", """
# Money formatting

Each input line is a decimal number written as an optional `-`, one or more digits, and
optionally a `.` followed by one or more digits (e.g. `1234.5`, `-0.004`, `7`, `0012.345`).
Format it with exactly two decimals and thousands separators:

- Round to 2 decimal places, half away from zero, using the exact decimal digits (do NOT go
  through binary floating point: `2.675` must become `2.68`, `-1.005` must become `-1.01`).
- Strip leading zeros of the integer part (keep a single `0` if it is zero).
- Group the integer part in threes with `,` (`1,234,567`).
- If the rounded value is zero, print it without a minus sign (`0.00`).
- The integer part can have up to 30 digits (larger than 64-bit integers).

## Input
- Line 1: an integer N, then N lines with one number each.

## Output
One formatted number per line.

## Example
Input:
```
3
1234567.891
-0.004
2.675
```
Output:
```
1,234,567.89
0.00
2.68
```
""", """
import sys
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
for s in lines[1:1 + n]:
    s = s.strip()
    neg = s.startswith("-")
    s = s.lstrip("-")
    ip, _, fp = s.partition(".")
    fp = (fp + "000")
    cents = int(ip + fp[:2])
    if int(fp[2]) >= 5:
        cents += 1
    whole, frac = divmod(cents, 100)
    w = f"{whole:,}"
    sign = "-" if neg and cents else ""
    print(f"{sign}{w}.{frac:02d}")
""", [
    ("3\n1234567.891\n-0.004\n2.675\n", "1,234,567.89\n0.00\n2.68\n"),
    ("4\n7\n-1.005\n0012.345\n999.995\n", "7.00\n-1.01\n12.35\n1,000.00\n"),
    ("3\n123456789012345678901234567890.125\n-999\n0.5\n", "123,456,789,012,345,678,901,234,567,890.13\n-999.00\n0.50\n"),
    ("4\n-0.005\n100\n1000\n-12345.6789\n", "-0.01\n100.00\n1,000.00\n-12,345.68\n"),
    ("2\n0\n-0\n", "0.00\n0.00\n"),
])

# ---------------------------------------------------------------- 41
emit("t41_base_convert", "formatting", """
# Base conversion

Convert integers between bases 2 to 36. Digits are `0-9` then letters `A-Z` for 10..35; input
digits may be upper- or lowercase, output digits are uppercase. Numbers may be negative
(a leading `-`). Values fit in a signed 64-bit integer (but note that -9223372036854775808 is
possible).

## Input
- Line 1: an integer N, then N lines `FROM TO VALUE`.

## Output
One line per conversion: VALUE written in base TO, with no leading zeros (`0` for zero) and a
leading `-` for negative values.

## Example
Input:
```
3
10 2 10
16 10 ff
10 36 -35
```
Output:
```
1010
255
-Z
```
""", """
import sys
D = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ"
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
for line in lines[1:1 + n]:
    f, t, v = line.split()
    x = int(v, int(f)); t = int(t)
    neg = x < 0; x = abs(x); out = ""
    while True:
        out = D[x % t] + out; x //= t
        if x == 0: break
    print(("-" if neg else "") + out)
""", [
    ("3\n10 2 10\n16 10 ff\n10 36 -35\n", "1010\n255\n-Z\n"),
    ("3\n2 10 0\n36 10 zz\n8 16 -777\n", "0\n1295\n-1FF\n"),
    ("2\n10 16 9223372036854775807\n10 2 -9223372036854775808\n",
     "7FFFFFFFFFFFFFFF\n-1000000000000000000000000000000000000000000000000000000000000000\n"),
    ("2\n16 16 00Ab\n3 7 -2101\n", "AB\n-121\n"),
])

# ---------------------------------------------------------------- 42
emit("t42_fractions", "formatting", """
# Fraction calculator

Each line is `a/b OP c/d` where a, b, c, d are integers (possibly negative, b and d non-zero,
absolute values <= 1000000) and OP is one of `+ - * /`. Compute the exact result and print it in
lowest terms:
- as `p/q` with q > 1 (the sign goes on p),
- or as just `p` if the denominator is 1.

If the operation divides by zero (`/` with c = 0), print `ERROR`.

## Input
- Line 1: an integer N, then N lines.

## Output
One result per line.

## Example
Input:
```
3
1/2 + 1/3
3/-4 * 2/3
1/2 / 0/5
```
Output:
```
5/6
-1/2
ERROR
```
""", """
import sys
from fractions import Fraction
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
def fr(s):
    a, b = s.split("/"); return Fraction(int(a), int(b))
for line in lines[1:1 + n]:
    x, op, y = line.split()
    x, y = fr(x), fr(y)
    if op == "/" and y == 0:
        print("ERROR"); continue
    r = {"+": x + y, "-": x - y, "*": x * y, "/": x / y if y else 0}[op]
    print(r.numerator if r.denominator == 1 else f"{r.numerator}/{r.denominator}")
""", [
    ("3\n1/2 + 1/3\n3/-4 * 2/3\n1/2 / 0/5\n", "5/6\n-1/2\nERROR\n"),
    ("3\n2/4 - 1/2\n-6/-3 + 0/7\n5/3 / -10/9\n", "0\n2\n-3/2\n"),
    ("2\n1000000/999999 * 999998/1000000\n-1/1000000 - 1/999999\n", "999998/999999\n-1999999/999999000000\n"),
    "8\n" + "\n".join(f"{R.randint(-50, 50)}/{R.choice([-1, 1]) * R.randint(1, 50)} {R.choice('+-*')} {R.randint(-50, 50)}/{R.randint(1, 50)}" for _ in range(8)),
])

# ---------------------------------------------------------------- 43
def big(n):
    return str(R.randint(1, 9)) + "".join(str(R.randint(0, 9)) for _ in range(n - 1))

emit("t43_bigint", "formatting", """
# Big integer add and subtract

Each line is `A OP B`, where A and B are non-negative integers with up to 120 digits (no leading
zeros, except the number `0` itself) and OP is `+` or `-`. Print the exact result (it may be
negative). The numbers are far larger than 64-bit integers.

## Input
- Line 1: an integer N, then N lines.

## Output
One result per line, without leading zeros (and `0` for zero, never `-0`).

## Example
Input:
```
2
99999999999999999999 + 1
5 - 12
```
Output:
```
100000000000000000000
-7
```
""", """
import sys
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
for line in lines[1:1 + n]:
    a, op, b = line.split()
    print(int(a) + int(b) if op == "+" else int(a) - int(b))
""", [
    ("2\n99999999999999999999 + 1\n5 - 12\n", "100000000000000000000\n-7\n"),
    ("3\n0 + 0\n7 - 7\n0 - 1\n", "0\n0\n-1\n"),
    ("2\n100000000000000000000000000000 - 1\n1 - 100000000000000000000000000000\n",
     "99999999999999999999999999999\n-99999999999999999999999999999\n"),
    "6\n" + "\n".join(f"{big(R.randint(1, 120))} {R.choice('+-')} {big(R.randint(1, 120))}" for _ in range(6)),
])

# ---------------------------------------------------------------- 44
emit("t44_number_words", "formatting", """
# Numbers in English words

Write integers (absolute value < 10^12) in English words, using these exact rules:

- Words: `zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen
  fifteen sixteen seventeen eighteen nineteen`, tens `twenty thirty forty fifty sixty seventy
  eighty ninety`, scales `hundred thousand million billion`.
- Tens and units are joined by a hyphen: `forty-two`.
- A group of three digits is written as `X hundred` optionally followed by a space and the rest
  (`three hundred five`, no "and").
- Groups are written from the largest scale down, each non-zero group followed by its scale word
  (none for the last group), all separated by single spaces. Zero groups are skipped.
- Negative numbers start with `minus `. 0 is `zero`.

## Input
- Line 1: an integer N, then N integers, one per line.

## Output
One line per number.

## Example
Input:
```
3
42
-1005
1000000
```
Output:
```
forty-two
minus one thousand five
one million
```
""", """
import sys
ONES = "zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen".split()
TENS = "_ _ twenty thirty forty fifty sixty seventy eighty ninety".split()
def h(n):
    parts = []
    if n >= 100:
        parts.append(ONES[n // 100] + " hundred"); n %= 100
    if n:
        if n < 20: parts.append(ONES[n])
        else: parts.append(TENS[n // 10] + ("-" + ONES[n % 10] if n % 10 else ""))
    return " ".join(parts)
def words(n):
    if n == 0: return "zero"
    if n < 0: return "minus " + words(-n)
    out = []
    for scale, name in ((10**9, "billion"), (10**6, "million"), (10**3, "thousand"), (1, "")):
        g = n // scale % 1000
        if g:
            out.append(h(g) + (" " + name if name else ""))
    return " ".join(out)
d = sys.stdin.read().split()
for x in d[1:1 + int(d[0])]:
    print(words(int(x)))
""", [
    ("3\n42\n-1005\n1000000\n", "forty-two\nminus one thousand five\none million\n"),
    ("4\n0\n13\n100\n90\n", "zero\nthirteen\none hundred\nninety\n"),
    ("2\n999999999999\n1000001\n",
     "nine hundred ninety-nine billion nine hundred ninety-nine million nine hundred ninety-nine thousand nine hundred ninety-nine\none million one\n"),
    ("3\n20\n101\n-7\n", "twenty\none hundred one\nminus seven\n"),
    "8\n" + "\n".join(str(R.randint(-10**11, 10**11)) for _ in range(8)),
])

# ---------------------------------------------------------------- 45
def csv_q(s):
    return '"' + s.replace('"', '""') + '"' if ("," in s or '"' in s or R.random() < 0.2) else s

CITIES = ["Paris", "New York, NY", 'The "Hub"', "Zürich", "Oslo"]
def sales_csv(n):
    rows = ["id,city,amount,note"]
    for i in range(n):
        amt = "" if R.random() < 0.1 else str(R.randint(-50, 500))
        rows.append(",".join([str(i + 1), csv_q(R.choice(CITIES)), amt, csv_q(R.choice(["ok", "late, again", "", 'said "hi"']))]))
    return rows

emit("t45_csv_group_avg", "data", """
# CSV group average

Read a CSV table and compute, for each distinct value of a group column, the number of rows
with a non-empty value column and the average of those values.

CSV rules (a subset of RFC 4180): fields are separated by commas; a field may be enclosed in
double quotes, in which case it may contain commas, and a doubled quote `""` inside it stands
for one `"`. Fields never contain line breaks. The first CSV line is the header. Values in the
value column are integers or empty.

## Input
- Line 1: the group column name and the value column name, separated by one space (names
  contain no spaces).
- Line 2: an integer N, the number of CSV lines that follow, including the header.
- Next N lines: the CSV.

## Output
One line per group, sorted by group text (code-point order): `<group>|<count>|<avg>`, where avg
is count-weighted mean rounded to 2 decimals half away from zero (computed exactly, e.g. with
integer arithmetic), or `-` if count is 0. Groups that appear only with empty values are still
listed (with count 0).

## Example
Input:
```
city amount
4
city,amount
"Paris",10
Oslo,
Paris,"5"
```
Output:
```
Oslo|0|-
Paris|2|7.50
```
""", """
import sys
from fractions import Fraction
lines = sys.stdin.read().split("\\n")
gcol, vcol = lines[0].split()
n = int(lines[1])
def parse(line):
    out = []; i = 0; cur = ""; q = False
    while i < len(line):
        c = line[i]
        if q:
            if c == '"':
                if i + 1 < len(line) and line[i + 1] == '"':
                    cur += '"'; i += 1
                else:
                    q = False
            else:
                cur += c
        elif c == '"':
            q = True
        elif c == ",":
            out.append(cur); cur = ""
        else:
            cur += c
        i += 1
    out.append(cur)
    return out
rows = [parse(l) for l in lines[2:2 + n]]
hdr = rows[0]; gi = hdr.index(gcol); vi = hdr.index(vcol)
acc = {}
for r in rows[1:]:
    g = r[gi]; acc.setdefault(g, [0, 0])
    if r[vi] != "":
        acc[g][0] += 1; acc[g][1] += int(r[vi])
def rnd(fr):
    neg = fr < 0; fr = abs(fr)
    c = fr * 100; w = int(c)
    if c - w >= Fraction(1, 2): w += 1
    s = f"{w // 100}.{w % 100:02d}"
    return "-" + s if neg and w else s
for g in sorted(acc):
    c, s = acc[g]
    print(f"{g}|{c}|{rnd(Fraction(s, c)) if c else '-'}")
""", [
    ('city amount\n4\ncity,amount\n"Paris",10\nOslo,\nParis,"5"\n', "Oslo|0|-\nParis|2|7.50\n"),
    ('team pts\n5\nname,team,pts\n"Lee, Ann",A,3\nBo,"A",4\nCy,"B ""x""",-1\nDi,"B ""x""",-2\n',
     'A|2|3.50\nB "x"|2|-1.50\n'),
    ("g v\n4\ng,v\nx,1\nx,0\nx,0\n", "x|3|0.33\n"),
    ("g v\n3\nv,g\n-1,y\n-2,y\n", "y|2|-1.50\n"),
    ("g v\n1\ng,v\n", ""),
    "city amount\n301\n" + "\n".join(sales_csv(300)),
])

# ---------------------------------------------------------------- 46
PEOPLE = ["Ann", "Bo, Jr.", 'Cy "C"', "Dee", "Émile"]
def people_csv(n):
    rows = ["name,age,score,city"]
    for _ in range(n):
        rows.append(",".join([csv_q(R.choice(PEOPLE)), str(R.randint(15, 70)), str(R.randint(0, 100)), csv_q(R.choice(CITIES))]))
    return rows

emit("t46_csv_select", "data", '''
# CSV select and filter

Read a CSV table, keep the rows that satisfy a numeric filter, and print chosen columns as CSV.

CSV input rules: fields separated by commas; a field may be enclosed in double quotes, in which
case it may contain commas, and `""` inside it stands for one `"`. No line breaks inside fields.
The first CSV line is the header.

CSV output rules: a field is written in double quotes (with every `"` doubled) if and only if
it contains a comma or a double quote; otherwise it is written as is.

## Input
- Line 1: the output column names, separated by commas (no quoting; names have no commas or
  quotes).
- Line 2: a filter `COLUMN OP NUMBER`, with OP one of `< <= > >= == !=`. The column holds
  integers in every data row; NUMBER is an integer.
- Line 3: an integer N, the number of CSV lines that follow, including the header.
- Next N lines: the CSV.

## Output
The output header line (the chosen column names joined by commas), then each matching row in
input order with the chosen columns in the chosen order.

## Example
Input:
```
name,city
age >= 18
4
name,age,city
"Lee, Ann",30,Oslo
Bo,12,Rome
Cy,18,"Say ""hi"""
```
Output:
```
name,city
"Lee, Ann",Oslo
Cy,"Say ""hi"""
```
''', """
import sys
lines = sys.stdin.read().split("\\n")
cols = lines[0].split(",")
fc, op, fv = lines[1].split(); fv = int(fv)
n = int(lines[2])
def parse(line):
    out = []; i = 0; cur = ""; q = False
    while i < len(line):
        c = line[i]
        if q:
            if c == '"':
                if i + 1 < len(line) and line[i + 1] == '"':
                    cur += '"'; i += 1
                else:
                    q = False
            else:
                cur += c
        elif c == '"':
            q = True
        elif c == ",":
            out.append(cur); cur = ""
        else:
            cur += c
        i += 1
    out.append(cur)
    return out
def quote(s):
    return '"' + s.replace('"', '""') + '"' if ("," in s or '"' in s) else s
rows = [parse(l) for l in lines[3:3 + n]]
hdr = rows[0]; idx = [hdr.index(c) for c in cols]; fi = hdr.index(fc)
OPS = {"<": lambda a: a < fv, "<=": lambda a: a <= fv, ">": lambda a: a > fv, ">=": lambda a: a >= fv,
       "==": lambda a: a == fv, "!=": lambda a: a != fv}
print(",".join(cols))
for r in rows[1:]:
    if OPS[op](int(r[fi])):
        print(",".join(quote(r[i]) for i in idx))
""", [
    ('name,city\nage >= 18\n4\nname,age,city\n"Lee, Ann",30,Oslo\nBo,12,Rome\nCy,18,"Say ""hi"""\n',
     'name,city\n"Lee, Ann",Oslo\nCy,"Say ""hi"""\n'),
    ("age\nage < 0\n2\nage\n5\n", "age\n"),
    ('city,name,city\nscore != 3\n3\nname,score,city\n"plain",3,a\n"x,y",-4,"b"\n', 'city,name,city\nb,"x,y",b\n'),
    "score,name\nage > 40\n101\n" + "\n".join(people_csv(100)),
    "city,age\nscore == 50\n201\n" + "\n".join(people_csv(200)),
])

# ---------------------------------------------------------------- 47
def lin_data(n, w, b, noise):
    pts = []
    for _ in range(n):
        x = round(R.uniform(-3, 3), 2)
        pts.append(f"{x} {round(w * x + b + R.uniform(-noise, noise), 2)}")
    return pts

emit("t47_linreg_gd", "numeric", """
# Linear regression by gradient descent

Fit y = w*x + b to N points with full-batch gradient descent on the mean squared error, using
exactly this algorithm (all arithmetic in 64-bit floating point):

```
w = 0, b = 0
repeat E times:
    dw = (2/N) * sum over i of (w*x_i + b - y_i) * x_i
    db = (2/N) * sum over i of (w*x_i + b - y_i)
    w = w - LR * dw
    b = b - LR * db        (both gradients use the w and b from before this step)
mse = (1/N) * sum over i of (w*x_i + b - y_i)^2
```

## Input
- Line 1: N, LR, E (N >= 1 integer, LR a decimal number, E >= 0 integer).
- Next N lines: `x y` (decimal numbers).

## Output
Three lines: `w <value>`, `b <value>`, `mse <value>`, each value with exactly 4 digits after the
decimal point. (The checker accepts an absolute or relative error up to 1e-3.)

## Example
Input:
```
3 0.1 1000
0 1
1 3
2 5
```
Output:
```
w 2.0000
b 1.0000
mse 0.0000
```
""", """
import sys
d = sys.stdin.read().split()
n, lr, e = int(d[0]), float(d[1]), int(d[2])
xs = [float(d[3 + 2 * i]) for i in range(n)]; ys = [float(d[4 + 2 * i]) for i in range(n)]
w = b = 0.0
for _ in range(e):
    dw = db = 0.0
    for x, y in zip(xs, ys):
        r = w * x + b - y; dw += r * x; db += r
    w, b = w - lr * (2 / n) * dw, b - lr * (2 / n) * db
mse = sum((w * x + b - y) ** 2 for x, y in zip(xs, ys)) / n
print(f"w {w:.4f}")
print(f"b {b:.4f}")
print(f"mse {mse:.4f}")
""", [
    ("3 0.1 1000\n0 1\n1 3\n2 5\n", "w 2.0000\nb 1.0000\nmse 0.0000\n"),
    ("2 0.5 0\n1 1\n2 2\n", "w 0.0000\nb 0.0000\nmse 2.5000\n"),
    ("1 0.1 50\n2 4\n", None),
    "50 0.05 500\n" + "\n".join(lin_data(50, -1.5, 4.0, 0.5)),
    "200 0.01 300\n" + "\n".join(lin_data(200, 0.7, -2.0, 1.0)),
], compare="float", tol=1e-3)

# ---------------------------------------------------------------- 48
def mat(r, c):
    return "\n".join(" ".join(str(R.randint(-9, 9)) for _ in range(c)) for _ in range(r))

emit("t48_matmul", "numeric", """
# Matrix product

Multiply an integer matrix A (R1 x C1) by B (R2 x C2).

## Input
- Line 1: R1 C1, then R1 lines of C1 integers (matrix A).
- Next line: R2 C2, then R2 lines of C2 integers (matrix B).
All dimensions are >= 1.

## Output
If C1 != R2, print one line: `ERROR shape (R1,C1) @ (R2,C2)` with the actual numbers.
Otherwise print R1 lines with the C2 entries of A @ B separated by single spaces, followed by
a line `sum S` where S is the sum of all entries of the product.

## Example
Input:
```
2 3
1 2 3
4 5 6
3 1
1
0
-1
```
Output:
```
-2
-2
sum -4
```
""", """
import sys
d = list(map(int, sys.stdin.read().split()))
r1, c1 = d[0], d[1]; A = [d[2 + i * c1: 2 + (i + 1) * c1] for i in range(r1)]
p = 2 + r1 * c1
r2, c2 = d[p], d[p + 1]; B = [d[p + 2 + i * c2: p + 2 + (i + 1) * c2] for i in range(r2)]
if c1 != r2:
    print(f"ERROR shape ({r1},{c1}) @ ({r2},{c2})")
else:
    tot = 0
    for i in range(r1):
        row = [sum(A[i][k] * B[k][j] for k in range(c1)) for j in range(c2)]
        tot += sum(row)
        print(" ".join(map(str, row)))
    print("sum", tot)
""", [
    ("2 3\n1 2 3\n4 5 6\n3 1\n1\n0\n-1\n", "-2\n-2\nsum -4\n"),
    ("2 2\n1 2\n3 4\n3 2\n1 1\n1 1\n1 1\n", "ERROR shape (2,2) @ (3,2)\n"),
    ("1 1\n7\n1 1\n-6\n", "-42\nsum -42\n"),
    ("1 3\n1 2 3\n3 3\n1 0 0\n0 1 0\n0 0 1\n", "1 2 3\nsum 6\n"),
    f"12 9\n{mat(12, 9)}\n9 15\n{mat(9, 15)}\n",
])

# ---------------------------------------------------------------- 49
def blobs(k, per):
    pts = []
    for _ in range(k):
        cx, cy = R.uniform(-10, 10), R.uniform(-10, 10)
        for _ in range(per):
            pts.append((round(cx + R.gauss(0, 1.5), 2), round(cy + R.gauss(0, 1.5), 2)))
    R.shuffle(pts)
    return pts

def km_input(k, pts):
    return f"{len(pts)} {k}\n" + "\n".join(f"{x} {y}" for x, y in pts)

emit("t49_kmeans", "numeric", """
# K-means clustering

Cluster N 2-D points into K clusters with Lloyd's algorithm, exactly as follows:

1. The initial centroids are the first K points of the input, in order (centroid 0 is point 0).
2. Assignment step: assign each point to the centroid with the smallest squared Euclidean
   distance; on a tie choose the lower centroid index.
3. Update step: each centroid becomes the mean of the points assigned to it; a centroid with no
   points keeps its position.
4. Repeat steps 2-3. Stop after an assignment step that changes no point's cluster compared to
   the previous assignment step (the update after it changes nothing, so it can be skipped), or
   after 100 assignment steps in total. The first assignment step always counts as a change.

## Input
- Line 1: integers N and K (1 <= K <= N).
- Next N lines: `x y` (decimal numbers).

## Output
Line 1: `steps S`, the number of assignment steps performed.
Then K lines, one per centroid in index order: `x y size`, with x and y printed with 3 decimals
and size the number of points in the final assignment. (The checker accepts an absolute or
relative error up to 1e-3 on numbers.)

## Example
Input:
```
6 2
0 0
10 10
1 0
0 1
11 10
10 11
```
Output:
```
steps 2
0.333 0.333 3
10.333 10.333 3
```
""", """
import sys
d = sys.stdin.read().split()
n, k = int(d[0]), int(d[1])
pts = [(float(d[2 + 2 * i]), float(d[3 + 2 * i])) for i in range(n)]
cen = [list(p) for p in pts[:k]]
assign = None; steps = 0
while steps < 100:
    new = []
    for x, y in pts:
        best = 0; bd = None
        for j, (cx, cy) in enumerate(cen):
            dd = (x - cx) ** 2 + (y - cy) ** 2
            if bd is None or dd < bd:
                bd = dd; best = j
        new.append(best)
    steps += 1
    if new == assign:
        break
    assign = new
    for j in range(k):
        mem = [pts[i] for i in range(n) if assign[i] == j]
        if mem:
            cen[j] = [sum(p[0] for p in mem) / len(mem), sum(p[1] for p in mem) / len(mem)]
print("steps", steps)
for j in range(k):
    print(f"{cen[j][0]:.3f} {cen[j][1]:.3f} {assign.count(j)}")
""", [
    ("6 2\n0 0\n10 10\n1 0\n0 1\n11 10\n10 11\n", "steps 2\n0.333 0.333 3\n10.333 10.333 3\n"),
    ("1 1\n2.5 -1\n", "steps 2\n2.500 -1.000 1\n"),
    ("3 2\n0 0\n0 0\n5 5\n", None),
    km_input(3, blobs(3, 40)),
    km_input(4, blobs(4, 60)),
], compare="float", tol=1e-3)

# ---------------------------------------------------------------- 50
emit("t50_describe", "numeric", """
# Describe a sample

Compute summary statistics of N integers (N >= 1):
- `mean`: arithmetic mean;
- `median`: the middle value after sorting, or the mean of the two middle values if N is even;
- `std`: population standard deviation, sqrt((1/N) * sum (x - mean)^2);
- `mode`: the most frequent value; if several values tie, the smallest of them;
- `range`: max - min.

## Input
- Line 1: N; line 2: N integers.

## Output
Five lines: `mean M`, `median D`, `std S` with exactly 4 decimals each, then `mode X` and
`range Y` as integers. (Numbers are checked with an absolute or relative error up to 1e-4.)

## Example
Input:
```
5
2 4 4 5 10
```
Output:
```
mean 5.0000
median 4.0000
std 2.6833
mode 4
range 8
```
""", """
import sys, math
d = sys.stdin.read().split()
n = int(d[0]); a = sorted(map(int, d[1:1 + n]))
mean = sum(a) / n
med = a[n // 2] if n % 2 else (a[n // 2 - 1] + a[n // 2]) / 2
std = math.sqrt(sum((x - mean) ** 2 for x in a) / n)
cnt = {}
for x in a: cnt[x] = cnt.get(x, 0) + 1
mode = min(cnt, key=lambda x: (-cnt[x], x))
print(f"mean {mean:.4f}")
print(f"median {med:.4f}")
print(f"std {std:.4f}")
print(f"mode {mode}")
print(f"range {a[-1] - a[0]}")
""", [
    ("5\n2 4 4 5 10\n", "mean 5.0000\nmedian 4.0000\nstd 2.6833\nmode 4\nrange 8\n"),
    ("1\n-7\n", "mean -7.0000\nmedian -7.0000\nstd 0.0000\nmode -7\nrange 0\n"),
    ("4\n3 1 2 4\n", "mean 2.5000\nmedian 2.5000\nstd 1.1180\nmode 1\nrange 3\n"),
    ("6\n5 5 -1 -1 9 0\n", None),
    "1000\n" + " ".join(str(R.randint(-500, 500)) for _ in range(1000)),
], compare="float", tol=1e-4)
