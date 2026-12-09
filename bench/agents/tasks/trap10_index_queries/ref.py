import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
xs = list(map(int, lines[1].split()))
q = int(lines[2])
for line in lines[3:3 + q]:
    p = line.split()
    if p[0] == "GET":
        i = int(p[1])
        print(xs[i] if -n <= i < n else "out of range")
    elif p[0] == "LAST":
        k = min(int(p[1]), n)
        print(" ".join(map(str, xs[n - k:])) if k > 0 else "-")
    else:
        d = [xs[i + 1] - xs[i] for i in range(n - 1)]
        print(" ".join(map(str, d)) if d else "-")
