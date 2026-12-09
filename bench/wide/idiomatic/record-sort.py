# Generated from the matching ptl fixture by generate.py.
import sys
from dataclasses import dataclass
def next_seed(s: int) -> int:
    return (s * 3877 + 29573) % 139968

@dataclass(slots=True)
class Row:
    key: int
    payload: int

def work(n: int, seed: int) -> int:
    rows = []
    state = seed
    for i in range(n):
        state = next_seed(state)
        rows.append(Row(state * n + i, i))
    ordered = sorted(rows, key=lambda row: row.key)
    checksum = 0
    for i in range(n):
        checksum = (checksum + ordered[i].payload * (i + 1)) % 1000000007
    return checksum
n = int(sys.argv[1])
seed = int(sys.argv[2])
print(work(n, seed))
