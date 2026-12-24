def kmp(t, p):
    f = [0] * len(p)
    k = 0
    for i in range(1, len(p)):
        while k and p[i] != p[k]: k = f[k-1]
        k += p[i] == p[k]
        f[i] = k
    k = 0
    for i, ch in enumerate(t):
        while k and ch != p[k]: k = f[k-1]
        if ch == p[k]: k += 1
        if k == len(p):
            yield i - k + 1
            k = f[k-1]
for q in range(4): print(list(kmp("abababcabababc", "abab"))[:9])
