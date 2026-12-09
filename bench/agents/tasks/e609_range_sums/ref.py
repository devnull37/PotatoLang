import sys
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
print("\n".join(out))
