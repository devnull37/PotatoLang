import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
for line in lines[1:1 + n]:
    a, op, b = line.split()
    print(int(a) + int(b) if op == "+" else int(a) - int(b))
