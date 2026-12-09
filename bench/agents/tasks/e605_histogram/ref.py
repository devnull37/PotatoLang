import sys
d = sys.stdin.read().split()
w, n = int(d[0]), int(d[1]); xs = [int(x) for x in d[2:2 + n]]
if xs:
    nb = max(xs) // w + 1
    cnt = [0] * nb
    for x in xs:
        cnt[x // w] += 1
    labels = [f"{k * w}-{k * w + w - 1}" for k in range(nb)]
    wd = max(len(s) for s in labels)
    for s, c in zip(labels, cnt):
        print(s.rjust(wd) + " | " + "#" * c)
