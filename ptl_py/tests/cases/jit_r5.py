def d(n):
    if n <= 0: return 1
    a0 = range(n, n + 1, 1)
    a1 = range(n, n + 2, 1)
    a2 = range(n, n + 3, 1)
    a3 = range(n, n + 4, 1)
    a4 = range(n, n + 5, 1)
    a5 = range(n, n + 6, 1)
    a6 = range(n, n + 7, 1)
    a7 = range(n, n + 8, 1)
    a8 = range(n, n + 9, 1)
    a9 = range(n, n + 10, 1)
    a10 = range(n, n + 11, 1)
    a11 = range(n, n + 12, 1)
    a12 = range(n, n + 13, 1)
    a13 = range(n, n + 14, 1)
    a14 = range(n, n + 15, 1)
    a15 = range(n, n + 16, 1)
    a16 = range(n, n + 17, 1)
    a17 = range(n, n + 18, 1)
    a18 = range(n, n + 19, 1)
    a19 = range(n, n + 20, 1)
    a20 = range(n, n + 21, 1)
    a21 = range(n, n + 22, 1)
    a22 = range(n, n + 23, 1)
    a23 = range(n, n + 24, 1)
    a24 = range(n, n + 25, 1)
    a25 = range(n, n + 26, 1)
    a26 = range(n, n + 27, 1)
    a27 = range(n, n + 28, 1)
    a28 = range(n, n + 29, 1)
    a29 = range(n, n + 30, 1)
    r = d(n - 1)
    for x in a0: r = (r + x) % 1000003
    for x in a1: r = (r + x) % 1000003
    for x in a2: r = (r + x) % 1000003
    for x in a3: r = (r + x) % 1000003
    for x in a4: r = (r + x) % 1000003
    for x in a5: r = (r + x) % 1000003
    for x in a6: r = (r + x) % 1000003
    for x in a7: r = (r + x) % 1000003
    for x in a8: r = (r + x) % 1000003
    for x in a9: r = (r + x) % 1000003
    for x in a10: r = (r + x) % 1000003
    for x in a11: r = (r + x) % 1000003
    for x in a12: r = (r + x) % 1000003
    for x in a13: r = (r + x) % 1000003
    for x in a14: r = (r + x) % 1000003
    for x in a15: r = (r + x) % 1000003
    for x in a16: r = (r + x) % 1000003
    for x in a17: r = (r + x) % 1000003
    for x in a18: r = (r + x) % 1000003
    for x in a19: r = (r + x) % 1000003
    for x in a20: r = (r + x) % 1000003
    for x in a21: r = (r + x) % 1000003
    for x in a22: r = (r + x) % 1000003
    for x in a23: r = (r + x) % 1000003
    for x in a24: r = (r + x) % 1000003
    for x in a25: r = (r + x) % 1000003
    for x in a26: r = (r + x) % 1000003
    for x in a27: r = (r + x) % 1000003
    for x in a28: r = (r + x) % 1000003
    for x in a29: r = (r + x) % 1000003
    return r
for i in range(400): d(3)
print(d(480))
print(d(700))
print(d(480))
