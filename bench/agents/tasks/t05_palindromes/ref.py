import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
for s in lines[1:1 + n]:
    t = [c.lower() for c in s if c.isascii() and c.isalnum()]
    print("YES" if t == t[::-1] else "NO")
