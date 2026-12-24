def f(n):
    t = 0
    for i in range(n):
        for j in range(100):
            t += i * j % 7
    return t
print(f(300))
t = 0
for i in range(200):
    for j in range(100):
        t += i * j % 7
print(t)
