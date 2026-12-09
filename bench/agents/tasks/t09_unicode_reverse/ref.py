import sys
data = sys.stdin.buffer.read().decode("utf-8")
lines = data.split("\n")
n = int(lines[0])
for s in lines[1:1 + n]:
    print(f"{len(s)} {s[::-1]}")
