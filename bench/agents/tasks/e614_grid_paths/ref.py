import sys
d = sys.stdin.read().split()
R, C = int(d[0]), int(d[1]); g = d[2:2 + R]; M = 1000000007
dp = [[0] * C for _ in range(R)]
if g[0][0] == "." and g[R - 1][C - 1] == ".":
    dp[0][0] = 1
    for i in range(R):
        for j in range(C):
            if g[i][j] == "#" or (i == 0 and j == 0):
                continue
            dp[i][j] = ((dp[i - 1][j] if i else 0) + (dp[i][j - 1] if j else 0)) % M
print(dp[R - 1][C - 1] if g[0][0] == "." and g[R - 1][C - 1] == "." else 0)
