# Generated from the matching ptl fixture by generate.py.
import sys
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
    counts = {}
    for k in [1, 2, 3, 4, 6]:
        for i in range(n - k + 1):
            key = sequence[i:i + k]
            counts[key] = counts.get(key, 0) + 1
    checksum = 0
    for key, count in counts.items():
        hash = 0
        for ch in key:
            hash = (hash * 31 + ord(ch)) % 1000000007
        checksum = (checksum + hash * count) % 1000000007
    return checksum
n = int(sys.argv[1])
seed = int(sys.argv[2])
print(work(n, seed))
