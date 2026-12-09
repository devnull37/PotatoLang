import sys
lines = sys.stdin.read().split("\n")
s = int(lines[0]) % 26; n = int(lines[1])
for line in lines[2:2 + n]:
    out = []
    for ch in line:
        if "a" <= ch <= "z":
            out.append(chr((ord(ch) - 97 + s) % 26 + 97))
        elif "A" <= ch <= "Z":
            out.append(chr((ord(ch) - 65 + s) % 26 + 65))
        else:
            out.append(ch)
    print("".join(out))
