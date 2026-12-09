import sys
d = sys.stdin.read().split()
q = int(d[0])
qs = [(int(d[1 + 2 * i]), int(d[2 + 2 * i])) for i in range(q)]
N = max([b for _, b in qs] + [2])
sieve = bytearray([1]) * (N + 1); sieve[0] = sieve[1] = 0
for i in range(2, int(N ** 0.5) + 1):
    if sieve[i]:
        sieve[i * i::i] = bytearray(len(range(i * i, N + 1, i)))
cnt = [0] * (N + 1); last = [-1] * (N + 1); c = 0; lp = -1
for i in range(N + 1):
    if sieve[i]: c += 1; lp = i
    cnt[i] = c; last[i] = lp
for a, b in qs:
    k = cnt[b] - cnt[a - 1]
    print(k, last[b] if k else "-")
