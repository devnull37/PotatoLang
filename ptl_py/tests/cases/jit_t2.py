def fib(n):
    if n < 2:
        return n
    return fib(n - 1) + fib(n - 2)
print(fib(20))
x = 0.0
for i in range(5000):
    x += i / 3
print(x)
a = [0] * 100
for r in range(100):
    for i in range(100):
        a[i] = a[i] + i * r
print(sum(a), a[5])
p = 1
for i in range(1, 3000):
    p = p * 3 % 1000003 + i
    if i == 2500: p = 2 ** 70
print(p)
