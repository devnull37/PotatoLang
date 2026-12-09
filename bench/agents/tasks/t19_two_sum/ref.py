import sys
data = sys.stdin.read().split()
n, t = int(data[0]), int(data[1])
a = list(map(int, data[2:2 + n]))
first = {}
for j, x in enumerate(a):
    if t - x in first:
        print(first[t - x], j); break
    first.setdefault(x, j)
else:
    print("NONE")
