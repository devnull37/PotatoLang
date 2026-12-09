# Generated from the matching ptl fixture by generate.py.
import sys
# Common-algorithm benchmark; N and seed come from argv.
def next_seed(s: int) -> int:
    return (s * 3877 + 29573) % 139968

def work(n: int, seed: int) -> int:
    perm = [0] * n
    for i in range(n):
        perm[i] = i
    count = [0] * n
    maximum = 0
    checksum = 0
    parity = 1
    r = n
    while True:
        while r != 1:
            count[r - 1] = r
            r -= 1
        p = perm.copy()
        flips = 0
        while p[0] != 0:
            k = p[0]
            for j in range((k + 1) // 2):
                tmp = p[j]
                p[j] = p[k - j]
                p[k - j] = tmp
            flips += 1
        maximum = max(maximum, flips)
        checksum += parity * flips
        parity = -parity
        while True:
            if r == n:
                return checksum * 100 + maximum + seed
            first = perm[0]
            for j in range(r):
                perm[j] = perm[j + 1]
            perm[r] = first
            count[r] -= 1
            if count[r] > 0:
                break
            r += 1
    return 0
n = int(sys.argv[1])
seed = int(sys.argv[2])
assert n >= 1 and n <= 11 and seed >= 0 and seed < 139968
print(work(n, seed))
