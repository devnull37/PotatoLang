# make_sigma_tests.py: the final-sigma tests (t14_sigma.ptl: every range-table boundary;
# t14b_sigma_context.ptl: several marks and letters around a sigma). Needs sigma_ranges.txt.
# t14_sigma.ptl: final-sigma checks at every boundary of the range tables (lo-1, lo, hi, hi+1
# for each range) plus a seeded random sample of code points.
import os, random
HERE = os.path.dirname(os.path.abspath(__file__))
rr = open(os.path.join(HERE, "sigma_ranges.txt"), encoding="utf-8").read().split("\n")
def ranges(tag):
    i = [k for k, l in enumerate(rr) if l.startswith(tag + " ")][0]
    n = int(rr[i].split()[1])
    return [tuple(int(x, 16) for x in rr[i + 1 + k].split()) for k in range(n)]
pts = set()
for tag in ("IGN", "CASED"):
    for lo, hi in ranges(tag):
        for c in (lo - 1, lo, hi, hi + 1):
            pts.add(c)
rnd = random.Random(20261008)
for _ in range(1500):
    pts.add(rnd.randrange(0, 0x110000))
for c in "abcXYZ019 .,'-’ΑΣαςΒΓδ":
    pts.add(ord(c))
def ok(c):
    if c < 0 or c > 0x10FFFF: return False
    if 0xD800 <= c <= 0xDFFF: return False
    if c < 0x20 and c != 0x09: return False
    if c in (0x22, 0x5C, 0x7B, 0x7D, 0x7F): return False   # " \ { } DEL
    return True
pts = sorted(c for c in pts if ok(c))
lines = ["# final sigma (Σ at the end of a word becomes ς) next to many kinds of characters.",
         "# Generated at the range-table boundaries of rt_text.s, plus a random sample.",
         ]
for c in pts:
    ch = chr(c)
    lines.append('say lower("AΣ%sA")' % ch)
    lines.append('say lower("%sΣ")' % ch)
    lines.append('say lower("AΣ%s")' % ch)
open(os.path.join(os.path.dirname(HERE), "t14_sigma.ptl"), "w", encoding="utf-8").write("\n".join(lines) + "\n")
print("code points:", len(pts), "lines:", len(lines))

# ---- t14b: several characters around the sigma ----
import os, random
S = ["A", "Ω", "1", ".", "'", "́", "·", " ", "ʰ", "🥔", "日", "ß", "İ", "-", "ς", "Σ"]
rnd = random.Random(7)
def piece():
    return "".join(rnd.choice(S) for _ in range(rnd.randrange(0, 4)))
lines = ["# final sigma with up to three characters on each side of the capital sigma",
         "# (marks such as ́ and dots are skipped on the way to the letter that decides)."]
seen = set()
while len(lines) < 3002:
    pre, post = piece(), piece()
    s = pre + "Σ" + post
    if s in seen:
        continue
    seen.add(s)
    lines.append('say lower("%s")' % s)
open(os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "t14b_sigma_context.ptl"), "w", encoding="utf-8").write("\n".join(lines) + "\n")
print("lines", len(lines))
