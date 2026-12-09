# Generated from the matching ptl fixture by generate.py.
import sys
def next_seed(s: int) -> int:
    return (s * 3877 + 29573) % 139968

def work(n: int, seed: int) -> int:
    counts = {}
    state = seed
    for i in range(n):
        state = next_seed(state)
        key = state % 16384
        counts[key] = counts.get(key, 0) + 1
    checksum = 0
    state = seed
    for i in range(n):
        state = next_seed(state)
        key = state % 16384
        checksum = (checksum + counts[key] * (key + 1)) % 1000000007
    return checksum
n = int(sys.argv[1])
seed = int(sys.argv[2])
print(work(n, seed))
