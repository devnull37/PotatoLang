import sys
lines = sys.stdin.read().split("\n")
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
