# Generated from the matching ptl fixture by generate.py.
import sys, json
def next_seed(s: int) -> int:
    return (s * 3877 + 29573) % 139968

def work(n: int, seed: int) -> int:
    parts = []
    state = seed
    for i in range(n):
        state = next_seed(state)
        parts.append(f"[{i},{state}]")
    text = "[" + ",".join(parts) + "]"
    parsed = json.loads(text)
    result = json.dumps(parsed)
    assert json.loads(result) == parsed
    checksum = 0
    for ch in result:
        checksum = (checksum * 31 + ord(ch)) % 1000000007
    return checksum
n = int(sys.argv[1])
seed = int(sys.argv[2])
print(work(n, seed))
