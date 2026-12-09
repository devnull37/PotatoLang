import sys
from fractions import Fraction
lines = sys.stdin.read().split("\n")
gcol, vcol = lines[0].split()
n = int(lines[1])
def parse(line):
    out = []; i = 0; cur = ""; q = False
    while i < len(line):
        c = line[i]
        if q:
            if c == '"':
                if i + 1 < len(line) and line[i + 1] == '"':
                    cur += '"'; i += 1
                else:
                    q = False
            else:
                cur += c
        elif c == '"':
            q = True
        elif c == ",":
            out.append(cur); cur = ""
        else:
            cur += c
        i += 1
    out.append(cur)
    return out
rows = [parse(l) for l in lines[2:2 + n]]
hdr = rows[0]; gi = hdr.index(gcol); vi = hdr.index(vcol)
acc = {}
for r in rows[1:]:
    g = r[gi]; acc.setdefault(g, [0, 0])
    if r[vi] != "":
        acc[g][0] += 1; acc[g][1] += int(r[vi])
def rnd(fr):
    neg = fr < 0; fr = abs(fr)
    c = fr * 100; w = int(c)
    if c - w >= Fraction(1, 2): w += 1
    s = f"{w // 100}.{w % 100:02d}"
    return "-" + s if neg and w else s
for g in sorted(acc):
    c, s = acc[g]
    print(f"{g}|{c}|{rnd(Fraction(s, c)) if c else '-'}")
