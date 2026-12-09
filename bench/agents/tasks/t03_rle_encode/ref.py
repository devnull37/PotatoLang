import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
for s in lines[1:1 + n]:
    out = []
    i = 0
    while i < len(s):
        j = i
        while j < len(s) and s[j] == s[i]:
            j += 1
        out.append(f"{j - i}{s[i]}")
        i = j
    print("".join(out))
