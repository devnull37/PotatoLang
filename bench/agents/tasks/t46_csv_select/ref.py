import sys
lines = sys.stdin.read().split("\n")
cols = lines[0].split(",")
fc, op, fv = lines[1].split(); fv = int(fv)
n = int(lines[2])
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
def quote(s):
    return '"' + s.replace('"', '""') + '"' if ("," in s or '"' in s) else s
rows = [parse(l) for l in lines[3:3 + n]]
hdr = rows[0]; idx = [hdr.index(c) for c in cols]; fi = hdr.index(fc)
OPS = {"<": lambda a: a < fv, "<=": lambda a: a <= fv, ">": lambda a: a > fv, ">=": lambda a: a >= fv,
       "==": lambda a: a == fv, "!=": lambda a: a != fv}
print(",".join(cols))
for r in rows[1:]:
    if OPS[op](int(r[fi])):
        print(",".join(quote(r[i]) for i in idx))
