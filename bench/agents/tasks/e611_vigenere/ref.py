import sys
data = sys.stdin.read().split("\n")
mode, key = data[0].strip(), data[1].strip().lower()
text = "\n".join(data[2:])
out = []; k = 0
for ch in text:
    if ch.isalpha() and ch.isascii():
        s = ord(key[k % len(key)]) - 97
        k += 1
        if mode == "dec":
            s = -s
        base = 65 if ch.isupper() else 97
        out.append(chr((ord(ch) - base + s) % 26 + base))
    else:
        out.append(ch)
sys.stdout.write("".join(out))
