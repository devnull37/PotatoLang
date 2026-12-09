# Generated from the matching ptl fixture by generate.py.
import sys
# Common-algorithm benchmark; N and seed come from argv.
def next_seed(s: int) -> int:
    return (s * 3877 + 29573) % 139968

def work(n: int, seed: int) -> int:
    parts = []
    state = seed
    for i in range(n):
        state = next_seed(state)
        parts.append(f"{state % 64},{state}\n")
    text = "".join(parts)
    sums = [0] * 64
    counts = [0] * 64
    for row in text.splitlines():
        fields = row.split(",")
        group = int(fields[0])
        sums[group] += int(fields[1])
        counts[group] += 1
    checksum = 0
    for i in range(64):
        checksum = (checksum + (i + 1) * sums[i] + counts[i]) % 1000000007
    return checksum
n = int(sys.argv[1])
seed = int(sys.argv[2])
assert n >= 1 and n <= 10000000 and seed >= 0 and seed < 139968
print(work(n, seed))
