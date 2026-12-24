def queens(n, row=0, cols=()):
    if row == n:
        yield cols
        return
    for c in range(n):
        if all(c != x and abs(c - x) != row - i for i, x in enumerate(cols)):
            yield from queens(n, row + 1, cols + (c,))
for k in range(1, 7):
    print(k, len(list(queens(k))), next(queens(k), None))
