import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
for line in lines[1:1 + n]:
    m = sum(map(int, line.split())) / 4
    f = round(m, 1)
    s = f"{f:.1f}"
    if s == "-0.0":
        s = "0.0"
    print(round(m), s)
