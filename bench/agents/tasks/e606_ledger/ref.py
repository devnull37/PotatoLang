import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0]); bal = {}; rej = 0
for ln in lines[1:1 + n]:
    a, k, v = ln.split(); v = int(v)
    bal.setdefault(a, 0)
    if k == "deposit":
        bal[a] += v
    elif bal[a] >= v:
        bal[a] -= v
    else:
        rej += 1
for a in sorted(bal):
    print(a, bal[a])
print("rejected", rej)
