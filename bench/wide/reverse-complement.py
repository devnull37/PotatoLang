# Generated from the matching ptl fixture by generate.py.
import sys
# Common-algorithm benchmark; N and seed come from argv.
def next_seed(s: int) -> int:
    return (s * 3877 + 29573) % 139968

def work(n: int, seed: int) -> int:
    alphabet = "ACGTMRWSYKVHDBN"
    complement = "TGCAKYWSRMBDHVN"
    state = seed
    chars = []
    for i in range(n):
        state = next_seed(state)
        chars.append(alphabet[state % 15])
    sequence = "".join(chars)
    output = []
    for i in range(n - 1, -1, -1):
        index = alphabet.find(sequence[i])
        output.append(complement[index])
    result = "".join(output)
    checksum = 0
    for ch in result:
        checksum = (checksum * 31 + ord(ch)) % 1000000007
    return checksum
n = int(sys.argv[1])
seed = int(sys.argv[2])
assert n >= 1 and n <= 10000000 and seed >= 0 and seed < 139968
print(work(n, seed))
