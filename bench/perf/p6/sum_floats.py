def sum_floats(n):
    total = 0.0
    for i in range(n):
        total += float(i) * 0.125 + 0.5
    return total
print(sum_floats(10_000_000))
