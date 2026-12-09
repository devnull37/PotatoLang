import sys, re
lines = sys.stdin.read().split("\n")
n = int(lines[0])
MUL = {"d": 86400, "h": 3600, "m": 60, "s": 1}
for s in lines[1:1 + n]:
    t = sum(int(v) * MUL[u] for v, u in re.findall(r"(\d+)([dhms])", s))
    print(f"{t // 3600:02d}:{t % 3600 // 60:02d}:{t % 60:02d}")
