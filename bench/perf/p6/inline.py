def blend(x, y): return x * 3 + y
def inline_loop(n):
    total = 0
    for i in range(n): total += blend(i, 7)
    return total
print(inline_loop(10_000_000))
