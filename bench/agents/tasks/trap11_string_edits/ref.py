import sys
lines = sys.stdin.read().split("\n")
s = list(lines[0])
n = int(lines[1])
for line in lines[2:2 + n]:
    p = line.split()
    if p[0] == "SET":
        s[int(p[1])] = p[2]
    elif p[0] == "SWAP":
        i, j = int(p[1]), int(p[2])
        s[i], s[j] = s[j], s[i]
    elif p[0] == "REV":
        a, b = int(p[1]), int(p[2])
        s[a:b + 1] = s[a:b + 1][::-1]
    else:
        i = int(p[1])
        s[i] = s[i].upper()
print("".join(s))
