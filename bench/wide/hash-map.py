# Generated from the matching ptl fixture by generate.py.
import sys
# Common-algorithm benchmark; N and seed come from argv.
def next_seed(s: int) -> int:
    return (s * 3877 + 29573) % 139968

def work(n: int, seed: int) -> int:
    keys = [-1] * 32768
    values = [0] * 32768
    state = seed
    for i in range(n):
        state = next_seed(state)
        key = state % 16384
        slot = (key * 31 + key // 97) % 32768
        while keys[slot] != -1 and keys[slot] != key:
            slot = (slot + 1) % 32768
        keys[slot] = key
        values[slot] += 1
    checksum = 0
    state = seed
    for i in range(n):
        state = next_seed(state)
        key = state % 16384
        slot = (key * 31 + key // 97) % 32768
        while keys[slot] != -1 and keys[slot] != key:
            slot = (slot + 1) % 32768
        checksum = (checksum + values[slot] * (key + 1)) % 1000000007
    return checksum
n = int(sys.argv[1])
seed = int(sys.argv[2])
assert n >= 1 and n <= 500000000 and seed >= 0 and seed < 139968
print(work(n, seed))
