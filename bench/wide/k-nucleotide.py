# Generated from the matching ptl fixture by generate.py.
import sys
# Common-algorithm benchmark; N and seed come from argv.
def next_seed(s: int) -> int:
    return (s * 3877 + 29573) % 139968

def work(n: int, seed: int) -> int:
    alphabet = "ACGT"
    chars = []
    state = seed
    for i in range(n):
        state = next_seed(state)
        chars.append(alphabet[(state // 97) % 4])
    sequence = "".join(chars)
    keys = [""] * 8192
    values = [0] * 8192
    for k in [1, 2, 3, 4, 6]:
        for i in range(n - k + 1):
            key = sequence[i:i + k]
            slot = 0
            for c in key:
                slot = (slot * 31 + ord(c)) % 8192
            while keys[slot] != "" and keys[slot] != key:
                slot = (slot + 1) % 8192
            if keys[slot] == "":
                keys[slot] = key
            values[slot] += 1
    checksum = 0
    for i in range(8192):
        checksum = (checksum + (i + 1) * values[i]) % 1000000007
    return checksum
n = int(sys.argv[1])
seed = int(sys.argv[2])
assert n >= 1 and n <= 10000000 and seed >= 0 and seed < 139968
print(work(n, seed))
