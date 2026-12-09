xs = []
for i in range(300000):
    xs.append((i * 7919) % 100003)
total = 0
for i in range(len(xs)):
    total += xs[i]
big = 0
for x in xs:
    if x > 50000:
        big += 1
srt = sorted(xs)
swaps = 0
k = 0
while k < 1000:
    t = xs[k]
    xs[k] = xs[len(xs) - 1 - k]
    xs[len(xs) - 1 - k] = t
    swaps += 1
    k += 1
print(total, big, srt[0], srt[-1], swaps, xs[0], xs.index(42) if 42 in xs else -1)
