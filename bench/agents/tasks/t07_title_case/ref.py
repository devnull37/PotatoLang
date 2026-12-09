import sys
SMALL = set("a an and as at but by for in of on or the to".split())
lines = sys.stdin.read().split("\n")
n = int(lines[0])
def cap(p):
    return p[:1].upper() + p[1:] if p else p
for s in lines[1:1 + n]:
    ws = s.split(" ") if s else []
    out = []
    for i, w in enumerate(ws):
        lw = w.lower()
        if lw in SMALL and 0 < i < len(ws) - 1:
            out.append(lw)
        else:
            out.append("-".join(cap(p) for p in lw.split("-")))
    print(" ".join(out))
