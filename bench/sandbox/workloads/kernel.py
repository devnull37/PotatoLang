# Typed numeric loop kernel. The same file runs unchanged on CPython.
def kernel(n: int) -> int:
    total = 0
    for i in range(n):
        total = (total + i * i + (i % 7) * 3) % 1000003
    return total

print(kernel(1000000))
