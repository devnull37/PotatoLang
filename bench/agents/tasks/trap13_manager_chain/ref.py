import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
boss = {}
for line in lines[1:1 + n]:
    e, m = line.split()
    boss[e] = None if m == "-" else m
    if m != "-":
        boss.setdefault(m, None)
q = int(lines[1 + n])
for line in lines[2 + n:2 + n + q]:
    name, k = line.split()
    k = int(k)
    cur = name if name in boss else None
    while cur is not None and k > 0:
        cur = boss.get(cur)
        k -= 1
    print(cur if cur is not None else "none")
