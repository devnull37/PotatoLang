import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
tot = {}
for line in lines[1:1 + n]:
    name, amt = line.split()
    neg = amt.startswith("-")
    a = amt.lstrip("-")
    whole, frac = a.split(".")
    cents = int(whole) * 100 + int(frac)
    tot[name] = tot.get(name, 0) + (-cents if neg else cents)
def fmt(c):
    s = "-" if c < 0 else ""
    c = abs(c)
    return f"{s}{c // 100}.{c % 100:02d}"
for name, c in sorted(tot.items(), key=lambda kv: (-kv[1], kv[0])):
    print(name, fmt(c))
