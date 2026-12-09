import sys
d = sys.stdin.read().split()
n = int(d[0]); xs = [int(x) for x in d[1:1 + n]]
if not xs:
    print("0 -")
else:
    best = (0, None); i = 0
    while i < len(xs):
        j = i
        while j < len(xs) and xs[j] == xs[i]:
            j += 1
        if j - i > best[0]:
            best = (j - i, xs[i])
        i = j
    print(best[0], best[1])
