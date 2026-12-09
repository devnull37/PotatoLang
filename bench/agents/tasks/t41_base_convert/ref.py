import sys
D = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ"
lines = sys.stdin.read().split("\n")
n = int(lines[0])
for line in lines[1:1 + n]:
    f, t, v = line.split()
    x = int(v, int(f)); t = int(t)
    neg = x < 0; x = abs(x); out = ""
    while True:
        out = D[x % t] + out; x //= t
        if x == 0: break
    print(("-" if neg else "") + out)
