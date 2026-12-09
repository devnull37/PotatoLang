# Generated from the matching ptl fixture by generate.py.
import sys
# Common-algorithm benchmark; N and seed come from argv.
def next_seed(s: int) -> int:
    return (s * 3877 + 29573) % 139968

def work(n: int, seed: int) -> int:
    a = [0.0] * (n * n)
    b = [0.0] * (n * n)
    state = seed
    for i in range(n * n):
        state = next_seed(state)
        a[i] = float((state // 97) % 16) / 16.0
        state = next_seed(state)
        b[i] = float((state // 97) % 16) / 16.0
    c = [0.0] * (n * n)
    for i in range(n):
        for j in range(n):
            total = 0.0
            for k in range(n):
                total += a[i * n + k] * b[k * n + j]
            c[i * n + j] = total
    checksum = 0
    for i in range(n * n):
        checksum = (checksum + int(c[i] * 256.0) * (i + 1)) % 1000000007
    return checksum
n = int(sys.argv[1])
seed = int(sys.argv[2])
assert n >= 1 and n <= 2048 and seed >= 0 and seed < 139968
print(work(n, seed))
