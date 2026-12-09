import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
for s in lines[1:1 + n]:
    s = s.strip()
    neg = s.startswith("-")
    s = s.lstrip("-")
    ip, _, fp = s.partition(".")
    fp = (fp + "000")
    cents = int(ip + fp[:2])
    if int(fp[2]) >= 5:
        cents += 1
    whole, frac = divmod(cents, 100)
    w = f"{whole:,}"
    sign = "-" if neg and cents else ""
    print(f"{sign}{w}.{frac:02d}")
