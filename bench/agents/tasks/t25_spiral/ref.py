import sys
d = sys.stdin.read().split()
r, c = int(d[0]), int(d[1])
m = [d[2 + i * c: 2 + (i + 1) * c] for i in range(r)]
out = []
top, bot, left, right = 0, r - 1, 0, c - 1
while top <= bot and left <= right:
    for j in range(left, right + 1): out.append(m[top][j])
    for i in range(top + 1, bot + 1): out.append(m[i][right])
    if top < bot:
        for j in range(right - 1, left - 1, -1): out.append(m[bot][j])
    if left < right:
        for i in range(bot - 1, top, -1): out.append(m[i][left])
    top += 1; bot -= 1; left += 1; right -= 1
print(" ".join(out))
