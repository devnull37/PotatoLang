import sys, math
lines = sys.stdin.read().split("\n")
n = int(lines[0])
for line in lines[1:1 + n]:
    a, op, b = line.split()
    a, b = float(a), float(b)
    if op == "/" and b == 0:
        print("error")
        continue
    r = a + b if op == "+" else a - b if op == "-" else a * b if op == "*" else a / b
    print("overflow" if math.isinf(r) else repr(r))
