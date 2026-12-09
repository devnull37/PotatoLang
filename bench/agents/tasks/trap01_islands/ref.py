import sys
lines = sys.stdin.read().split("\n")
r, c = map(int, lines[0].split())
g = [list(lines[1 + i][:c]) for i in range(r)]
seen = [[False] * c for _ in range(r)]
sizes = []
for i in range(r):
    for j in range(c):
        if g[i][j] == "#" and not seen[i][j]:
            seen[i][j] = True
            stack = [(i, j)]
            n = 0
            while stack:
                y, x = stack.pop()
                n += 1
                for dy, dx in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                    ny, nx = y + dy, x + dx
                    if 0 <= ny < r and 0 <= nx < c and g[ny][nx] == "#" and not seen[ny][nx]:
                        seen[ny][nx] = True
                        stack.append((ny, nx))
            sizes.append(n)
sizes.sort(reverse=True)
print(len(sizes))
if sizes:
    print(" ".join(map(str, sizes)))
