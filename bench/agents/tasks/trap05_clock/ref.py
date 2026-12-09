import sys
lines = sys.stdin.read().split("\n")
h, m = map(int, lines[0].split(":"))
t = h * 60 + m
n = int(lines[1])
offs = list(map(int, lines[2].split())) if n else []
for o in offs:
    t += o
    day, mins = divmod(t, 1440)
    print(f"{mins // 60:02d}:{mins % 60:02d} day {day}")
