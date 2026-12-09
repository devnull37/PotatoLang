def collatz_steps(limit):
    total = 0
    for i in range(1, limit):
        n = i
        while n != 1:
            if n % 2 == 0:
                n = n // 2
            else:
                n = 3 * n + 1
            total += 1
    return total
print(collatz_steps(100000))

i = 0
acc = 0
while i < 3000000:
    acc = (acc + i * 7) % 1000003
    i += 1
print(acc)
