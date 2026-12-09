import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
inv = {}
for line in lines[1:1 + n]:
    p = line.split()
    if p[0] == "add":
        inv[p[1]] = inv.get(p[1], 0) + int(p[2])
    elif p[0] == "remove":
        q = int(p[2])
        if inv.get(p[1], 0) < q:
            print("ERROR not enough", p[1])
        else:
            inv[p[1]] -= q
            if inv[p[1]] == 0:
                del inv[p[1]]
    elif p[0] == "query":
        print(p[1], inv.get(p[1], 0))
    elif p[0] == "count":
        print(len(inv))
print("---")
for k in sorted(inv):
    print(k, inv[k])
