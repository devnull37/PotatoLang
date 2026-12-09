# Generated from the matching ptl fixture by generate.py.
import sys
# Common-algorithm benchmark; N and seed come from argv.
def next_seed(s: int) -> int:
    return (s * 3877 + 29573) % 139968

def work(n: int, seed: int) -> int:
    state = seed
    chars = []
    for i in range(n):
        state = next_seed(state)
        c = "t"
        if state < 41990:
            c = "a"
        elif state < 69984:
            c = "c"
        elif state < 97977:
            c = "g"
        chars.append(c)
    sequence = "".join(chars)
    checksum = 0
    for ch in sequence:
        checksum = (checksum * 31 + ord(ch)) % 1000000007
    return checksum
n = int(sys.argv[1])
seed = int(sys.argv[2])
assert n >= 1 and n <= 10000000 and seed >= 0 and seed < 139968
print(work(n, seed))
