import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
recs = []
for line in lines[1:1 + n]:
    name, age, score = line.split()
    recs.append((name, int(age), int(score)))
recs.sort(key=lambda r: (-r[2], r[1]))
rank = 0
for i, r in enumerate(recs):
    if i == 0 or (r[1], r[2]) != (recs[i - 1][1], recs[i - 1][2]):
        rank = i + 1
    print(rank, *r)
