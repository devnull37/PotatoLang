def scan(xs, repeats):
    total = 0
    for k in range(repeats):
        for i in range(len(xs)):
            total += xs[i]
    return total
print(scan([1] * 100000, 100))
