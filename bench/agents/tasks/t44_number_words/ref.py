import sys
ONES = "zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen".split()
TENS = "_ _ twenty thirty forty fifty sixty seventy eighty ninety".split()
def h(n):
    parts = []
    if n >= 100:
        parts.append(ONES[n // 100] + " hundred"); n %= 100
    if n:
        if n < 20: parts.append(ONES[n])
        else: parts.append(TENS[n // 10] + ("-" + ONES[n % 10] if n % 10 else ""))
    return " ".join(parts)
def words(n):
    if n == 0: return "zero"
    if n < 0: return "minus " + words(-n)
    out = []
    for scale, name in ((10**9, "billion"), (10**6, "million"), (10**3, "thousand"), (1, "")):
        g = n // scale % 1000
        if g:
            out.append(h(g) + (" " + name if name else ""))
    return " ".join(out)
d = sys.stdin.read().split()
for x in d[1:1 + int(d[0])]:
    print(words(int(x)))
