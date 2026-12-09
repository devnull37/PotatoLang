import sys
from fractions import Fraction
lines = sys.stdin.read().split("\n")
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
