import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
cnt = {}
for ln in lines[1:1 + n]:
    ln = ln.strip()
    if not ln:
        continue
    lv = ln.split()[0].upper()
    cnt[lv] = cnt.get(lv, 0) + 1
for lv, c in sorted(cnt.items(), key=lambda kv: (-kv[1], kv[0])):
    print(lv, c)
