import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
groups = {}
for line in lines[1:1 + n]:
    user, action = line.split()
    groups.setdefault(user, []).append(action)
for user, a in groups.items():
    print(f"{user} ({len(a)}): {', '.join(a)}")
