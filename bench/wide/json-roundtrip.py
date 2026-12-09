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
        parts.append(f"[{i},{state}]")
    body = ",".join(parts)
    text = f"[{body}]"
    numbers = [0] * (2 * n)
    number_count = 0
    value = 0
    in_number = False
    for ch in text:
        if ch >= "0" and ch <= "9":
            value = value * 10 + ord(ch) - 48
            in_number = True
        elif in_number:
            numbers[number_count] = value
            number_count += 1
            value = 0
            in_number = False
    encoded = []
    for i in range(n):
        encoded.append(f"[{numbers[2 * i]},{numbers[2 * i + 1]}]")
    encoded_body = ",".join(encoded)
    result = f"[{encoded_body}]"
    assert result == text
    checksum = 0
    for ch in result:
        checksum = (checksum * 31 + ord(ch)) % 1000000007
    return checksum
n = int(sys.argv[1])
seed = int(sys.argv[2])
assert n >= 1 and n <= 10000000 and seed >= 0 and seed < 139968
print(work(n, seed))
