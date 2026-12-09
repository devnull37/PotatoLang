# Generated from the matching ptl fixture by generate.py.
import sys
from dataclasses import dataclass
# Common-algorithm benchmark; N and seed come from argv.
def next_seed(s: int) -> int:
    return (s * 3877 + 29573) % 139968

@dataclass(slots=True)
class Row:
    key: int
    payload: int

def work(n: int, seed: int) -> int:
    rows = [Row(0, 0)] * n
    state = seed
    for i in range(n):
        state = next_seed(state)
        rows[i] = Row(state * n + i, i)
    # Bottom-up heapsort, same comparisons and swaps in all languages.
    start = n // 2 - 1
    stop = n - 1
    while stop > 0:
        root = 0
        if start >= 0:
            root = start
            start -= 1
        else:
            tmp = rows[stop]
            rows[stop] = rows[0]
            rows[0] = tmp
            stop -= 1
        while root * 2 + 1 <= stop:
            child = root * 2 + 1
            if child + 1 <= stop and rows[child].key < rows[child + 1].key:
                child += 1
            if rows[root].key >= rows[child].key:
                break
            tmp = rows[root]
            rows[root] = rows[child]
            rows[child] = tmp
            root = child
    checksum = 0
    for i in range(n):
        checksum = (checksum + rows[i].payload * (i + 1)) % 1000000007
    return checksum
n = int(sys.argv[1])
seed = int(sys.argv[2])
assert n >= 1 and n <= 10000000 and seed >= 0 and seed < 139968
print(work(n, seed))
