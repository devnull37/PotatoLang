import sys
lines = sys.stdin.read().split("\n")
w = int(lines[0]); n = int(lines[1])
words = " ".join(lines[2:2 + n]).split()
cur = ""
for word in words:
    if not cur:
        cur = word
    elif len(cur) + 1 + len(word) <= w:
        cur += " " + word
    else:
        print(cur); cur = word
if cur:
    print(cur)
