# t18: every BMP code point, t19: every code point of plane 1, one character at a time.
# make_planes.py: t18_bmp.ptl, t19_plane1.ptl (one character at a time) and t20_control.ptl.
# Each line shows upper, lower, trim, peel and split of that one character.
import os
OUT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
def ok(c):
    if 0xD800 <= c <= 0xDFFF: return False
    if c < 0x20 and c not in (0x09, 0x0A, 0x0D): return False
    if c in (0x0A, 0x0D, 0x22, 0x5C, 0x7B, 0x7D, 0x7F): return False
    return True
def make(name, first, last, comment):
    cps = [c for c in range(first, last + 1) if ok(c)]
    lines = ["# " + comment, "# one character at a time: upper | lower | trim | peel | split",]
    CH = 1500
    for k in range(0, len(cps), CH):
        chunk = "".join(chr(c) for c in cps[k:k + CH])
        lines.append('for each c in chars("%s")' % chunk)
        lines.append('    say "{upper(c)}|{lower(c)}|{trim(c)}|{peel(c)}|{split(c)}"')
        lines.append('end')
    open(OUT + "/" + name, "w", encoding="utf-8").write("\n".join(lines) + "\n")
    print(name, len(cps), "code points,", len(lines), "lines")
make("t18_bmp.ptl", 0x0, 0xFFFF, "every BMP code point (not surrogates or the special ones).")
make("t19_plane1.ptl", 0x10000, 0x1FFFF, "every code point of plane 1 (not surrogates or the special ones).")

# t20: control characters (not newline or return, which end a line in a string)
cps = [c for c in list(range(0x01, 0x20)) + [0x7F] if c not in (0x0A, 0x0D)]
chunk = "".join(chr(c) for c in cps)
open(os.path.join(OUT, "t20_control.ptl"), "w", encoding="utf-8").write(
    "# control characters (no newline or return, which end a line): Rust says \\t \\v \\f and U+0085\n"
    "# are White_Space; the others are not\n"
    'for each c in chars("%s")\n'
    '    say "{upper(c)}|{lower(c)}|{trim(c)}|{peel(c)}|{split(c)}"\n'
    "end\n" % chunk)
