def few(n, k=0):
    for i in range(n):
        if i % 3 == 0:
            yield i - k + 1
            k = i & 1
for r in range(12): print(list(few(r)), sum(few(r)), ",".join(str(x) for x in few(r)), max(few(r), default=None))
print(list(few(20000))[-1])
