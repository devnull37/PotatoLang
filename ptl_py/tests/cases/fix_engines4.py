queue = [1, 2, 3]
def expand(n):
    if n < 10: queue.append(n * 5)
    return n
print([expand(n) for n in queue])
