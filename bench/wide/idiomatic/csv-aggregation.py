# Generated from the matching ptl fixture by generate.py.
import sys, csv, io
def next_seed(s: int) -> int:
    return (s * 3877 + 29573) % 139968

def work(n: int, seed: int) -> int:
    parts = []
    state = seed
    for i in range(n):
        state = next_seed(state)
        parts.append(f"{state % 64},{state}\n")
    text = "".join(parts)
    rows = list(csv.reader(io.StringIO(text)))
    sums = [0] * 64
    counts = [0] * 64
    for fields in rows:
        group = int(fields[0])
        sums[group] += int(fields[1])
        counts[group] += 1
    checksum = 0
    for i in range(64):
        checksum = (checksum + (i + 1) * sums[i] + counts[i]) % 1000000007
    return checksum
n = int(sys.argv[1])
seed = int(sys.argv[2])
print(work(n, seed))
