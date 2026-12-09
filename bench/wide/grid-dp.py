# Generated from the matching ptl fixture by generate.py.
import sys
# Common-algorithm benchmark; N and seed come from argv.
def next_seed(s: int) -> int:
    return (s * 3877 + 29573) % 139968

def work(n: int, seed: int) -> int:
    costs = [0] * (n * n)
    state = seed
    for i in range(n * n):
        state = next_seed(state)
        costs[i] = state % 100
    dp = [0] * (n * n)
    for y in range(n):
        for x in range(n):
            i = y * n + x
            if x == 0 and y == 0:
                dp[i] = costs[i]
            elif x == 0:
                dp[i] = dp[i - n] + costs[i]
            elif y == 0:
                dp[i] = dp[i - 1] + costs[i]
            else:
                dp[i] = min(dp[i - 1], dp[i - n]) + costs[i]
    checksum = 0
    for i in range(n * n):
        checksum = (checksum + dp[i] * (i + 1)) % 1000000007
    return checksum
n = int(sys.argv[1])
seed = int(sys.argv[2])
assert n >= 1 and n <= 8192 and seed >= 0 and seed < 139968
print(work(n, seed))
