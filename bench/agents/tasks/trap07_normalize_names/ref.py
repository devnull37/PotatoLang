import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
clean = set()
for line in lines[1:1 + n]:
    words = line.split()
    if words:
        clean.add(" ".join(w[0].upper() + w[1:].lower() for w in words))
names = sorted(clean)
for name in names:
    print(name)
print("count", len(names))
