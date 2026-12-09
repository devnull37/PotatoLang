import sys
it = iter(sys.stdin.read().split("\n"))
n = int(next(it))
items = []
for _ in range(n):
    name, q, p = next(it).split()
    items.append([name, int(q), int(p)])
e = int(next(it))
revenue = 0
for _ in range(e):
    op, name, k = next(it).split()
    k = int(k)
    for item in items:
        if item[0] == name:
            if op == "SELL":
                sold = min(k, item[1])
                item[1] -= sold
                revenue += sold * item[2]
            elif op == "RESTOCK":
                item[1] += k
            else:
                item[2] = k
for name, q, p in items:
    print(name, q, p)
print("revenue", revenue)
