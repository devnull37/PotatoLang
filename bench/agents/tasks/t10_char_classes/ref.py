import sys
lines = sys.stdin.buffer.read().decode("utf-8").split("\n")
n = int(lines[0])
c = dict(upper=0, lower=0, digit=0, space=0, other_ascii=0, non_ascii=0)
for s in lines[1:1 + n]:
    for ch in s:
        o = ord(ch)
        if 65 <= o <= 90: c["upper"] += 1
        elif 97 <= o <= 122: c["lower"] += 1
        elif 48 <= o <= 57: c["digit"] += 1
        elif ch == " ": c["space"] += 1
        elif o < 128: c["other_ascii"] += 1
        else: c["non_ascii"] += 1
for k, v in c.items():
    print(k, v)
