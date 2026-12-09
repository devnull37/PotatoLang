import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
for s in lines[1:1 + n]:
    out = []; i = 0; ok = True
    while i < len(s):
        j = i
        while j < len(s) and s[j].isdigit() and s[j] in "0123456789":
            j += 1
        if j == i or j == len(s) or s[i] == "0":
            ok = False; break
        out.append(s[j] * int(s[i:j]))
        i = j + 1
    print("".join(out) if ok else "ERROR")
