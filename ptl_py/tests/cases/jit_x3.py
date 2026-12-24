def kinds(n):
    ws = ["a", " ", "7", "_", "", "ab1", "Ab", "AB", "\t\n", "\x1c", "\x1f ", "é", "É", "٣", "²", "\u2003", "a" * 40, " " * 33, "9" * 31, "9" * 32, "ß", "ǅ", "x y"]
    c = [0] * 12
    for k in range(n):
        w = ws[k % len(ws)]
        if w.isspace(): c[0] += 1
        if w.isdigit(): c[1] += 1
        if w.isalpha(): c[2] += 1
        if w.isalnum(): c[3] += 1
        if w.isupper(): c[4] += 1
        if w.islower(): c[5] += 1
        c[6] += w.isdecimal()
        c[7] += w.isnumeric()
        if w.startswith("a"): c[8] += 1
        if w.endswith("9"): c[9] += 1
        c[10] += w.startswith("")
        c[11] += w.endswith("é")
    return c
print(kinds(30000))
def codes(n):
    s = 0; t = "héllo wörld\u20ac"
    for i in range(n):
        ch = t[i % len(t)]
        s = (s * 31 + ord(ch)) % 1000003
        c = chr(97 + i % 26)
        s += len(c) + (c == "e")
        if i % 1000 == 7: s += len(chr(200 + i)) + ord(chr(i))
    return s
print(codes(30000))
def bad(n):
    k = 0
    for i in range(n):
        try: k += ord("ab" if i % 5 == 0 else "a")
        except TypeError as e: m = str(e); k += 1
        try: k += len(chr(-1 if i % 7 == 0 else i % 300))
        except ValueError as e: k += 2; m2 = str(e)
        try: k += "abc".startswith(3 if i % 11 == 0 else "ab")
        except TypeError as e: k += 3; m3 = str(e)
    return k, m, m2, m3
print(bad(9000))
import heapq
nan = float("nan")
def heaps(n):
    h = []; out = 0; x = 12345
    for i in range(n):
        x = (x * 1103515245 + 12345) % 2147483648
        heapq.heappush(h, (x % 100, str(x % 7), x % 5 / 2, i))
        if i % 3: out = (out * 7 + heapq.heappop(h)[3]) % 1000003
    return out, len(h), h[0]
print(heaps(20000))
def heaps2(n):
    h = []; out = []
    for i in range(n):
        heapq.heappush(h, ((i * 7919) % 1000 / 10, (i % 3, -i), [i]))
        if len(h) > 50: out.append(heapq.heappop(h)[1][1])
    return sum(out), h[0]
print(heaps2(9000))
try: heapq.heappush([(1, None)], (1, "a"))
except TypeError as e: print(e)
print(sorted([(nan, 1), (1.0, 2), (nan, 0), (0.5, 1), (True, 0), (1, 1)]), (nan, 1) < (nan, 2), (1, 2) < (1, 2, 3), () < (), (1.0, 2) < (1, 3))
def sets(n):
    s = set(); t = 0
    for i in range(n):
        s.add(i * 7 % 101); s.add(-i % 13)
        if i % 3 == 0: s.discard(i % 50)
        if i % 5 in s: t += 1
        if (i % 7, 1) in s: t += 1
        if i % 11 == 0: s.add((i % 7, 1)); s.add(...); s.add(0.0); s.add("0"); s.add(-1); s.add(-2)
        if ... in s: t += 1
        if i % 97 == 0: s.discard(...)
    return t, sorted(map(str, s))
print(sets(20000))
def spans(n):
    a = list(range(12)); b = []; keep = None
    for i in range(n):
        k = i % 11 + 1
        a[:k + 1] = a[k::-1]
        if i % 100 == 0: keep = a[2:5]; a[1:4] = keep; keep[0] = -1
        if i % 1000 == 0: a[3] = [i]; a[2:5] = a[4:1:-1]
        a[0:3] = a[0:3]
        b = a[::-1]; b[2:4] = [i]; b[1:3] = (4, 5)
        c = a[-3:]; c[::2] = [0, 0]
    return a, b, c, keep
print(spans(20000))
