import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
for ln in lines[1:1 + n]:
    t, m = ln.split()
    h, mi = t.split(":")
    tot = (int(h) * 60 + int(mi) + int(m)) % 1440
    hh, mm = divmod(tot, 60)
    suf = "AM" if hh < 12 else "PM"
    h12 = hh % 12 or 12
    print(f"{h12}:{mm:02d} {suf}")
