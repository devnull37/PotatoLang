# Generated from the matching ptl fixture by generate.py.
import sys
# Common-algorithm benchmark; N and seed come from argv.
def next_seed(s: int) -> int:
    return (s * 3877 + 29573) % 139968

def work(n: int, seed: int) -> int:
    state = seed
    words = []
    for i in range(n):
        state = next_seed(state)
        words.append(f"word{state % 4096}")
    text = " ".join(words)
    keys = [""] * 16384
    values = [0] * 16384
    for key in text.split():
        slot = 0
        for c in key:
            slot = (slot * 31 + ord(c)) % 16384
        while keys[slot] != "" and keys[slot] != key:
            slot = (slot + 1) % 16384
        if keys[slot] == "":
            keys[slot] = key
        values[slot] += 1
    checksum = 0
    for i in range(16384):
        checksum = (checksum + (i + 1) * values[i]) % 1000000007
    return checksum
n = int(sys.argv[1])
seed = int(sys.argv[2])
assert n >= 1 and n <= 10000000 and seed >= 0 and seed < 139968
print(work(n, seed))
