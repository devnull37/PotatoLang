# Generated from the matching ptl fixture by generate.py.
import sys
def next_seed(s: int) -> int:
    return (s * 3877 + 29573) % 139968

# Idiomatic dict companion. Library hash/probe policies differ across languages.
def work(n: int, seed: int) -> int:
    state = seed
    words = []
    for i in range(n):
        state = next_seed(state)
        words.append(f"word{state % 4096}")
    text = " ".join(words)
    counts = {}
    for word in text.split():
        counts[word] = counts.get(word, 0) + 1
    checksum = 0
    for word, count in counts.items():
        checksum = (checksum + int(word[4:]) * count) % 1000000007
    return checksum
n = int(sys.argv[1])
seed = int(sys.argv[2])
print(work(n, seed))
