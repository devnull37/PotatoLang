#!/usr/bin/env python3
"""make_fuzz.py: seeded random programs for the text built-ins (rt_text.s), written as h_fuzz_*.ptl.

Run from anywhere:  python3 tests/asm/text/gen/make_fuzz.py
Every line is a single 'say' of a valid call (the arguments always have the right kinds), so
no program stops early. The pool of characters is chosen to hit the hard paths: Greek sigma
in every context (Case_Ignorable marks and punctuation around it, cased and uncased letters),
combining marks, the White_Space look-alikes, ASCII punctuation at the peel boundaries, emoji,
CJK, and the case-mapping multi-character letters. The interpreter is the reference.
"""
import os
import random

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.dirname(HERE)

POOL = (
    list("aAzZ09 .,:;'!?()[]{}-_/\\\"") + ["\t", "\n"]
    + ["Σ", "σ", "ς", "Α", "Ω", "ω", "ΟΔΟΣ", "ß", "ẞ", "İ", "i", "ı", "ſ", "ǅ", "ǆ", "Ǆ", "ŉ", "ﬁ"]
    + ["́", "̇", "ͅ", "­", "​", "’", "·", "\u0085", " ", "　", "᠎", "﻿"]
    + ["é", "È", "Ö", "🥔", "日", "本", "語", "𐐀", "𝐀", "‍", "ἀ"]
)


def esc(ch):
    """A character as it goes inside a PotatoLang double-quoted text."""
    if ch == '"':
        return '\\"'
    if ch == "\\":
        return "\\\\"
    if ch == "{":
        return "\\{"
    if ch == "}":
        return "\\}"
    if ch == "\n":
        return "\\n"
    if ch == "\t":
        return "\\t"
    return ch


def rand_text(rng, lo=0, hi=9):
    n = rng.randint(lo, hi)
    return "".join(rng.choice(POOL) for _ in range(n))


def lit(s):
    return '"' + "".join(esc(c) for c in s) + '"'


def rand_int(rng):
    if rng.random() < 0.15:
        return str(rng.choice([9223372036854775807, -9223372036854775807, 100, -100]))
    return str(rng.randint(-12, 12))


def pieces(rng, s):
    """A needle that is often a real piece of the text (so matches happen)."""
    if s and rng.random() < 0.6:
        a = rng.randint(0, len(s))
        b = rng.randint(a, min(len(s), a + 3))
        return s[a:b]
    return rand_text(rng, 0, 3)


def make_line(rng):
    s = rand_text(rng, 0, 12)
    t = lit(s)
    kind = rng.randrange(24)
    if kind == 0:
        return "say upper(%s)" % t
    if kind == 1:
        return "say lower(%s)" % t
    if kind == 2:
        return "say trim(%s)" % t
    if kind == 3:
        return "say peel(%s)" % t
    if kind == 4:
        return "say length(%s)" % t
    if kind == 5:
        return "say chars(%s)" % t
    if kind == 6:
        return "say reverse(%s)" % t
    if kind == 7:
        return "say split(%s)" % t
    if kind == 8:
        sep = pieces(rng, s)
        return "say split(%s, %s)" % (t, lit(sep))
    if kind == 9:
        sep = rand_text(rng, 0, 2)
        return "say join(chars(%s), %s)" % (t, lit(sep))
    if kind == 10:
        old = pieces(rng, s)
        new = rand_text(rng, 0, 3)
        return "say replace(%s, %s, %s)" % (t, lit(old), lit(new))
    if kind == 11:
        p = pieces(rng, s)
        return "say starts_with(%s, %s)" % (t, lit(p))
    if kind == 12:
        p = pieces(rng, s)
        return "say ends_with(%s, %s)" % (t, lit(p))
    if kind == 13:
        p = pieces(rng, s)
        return "say index_of(%s, %s)" % (t, lit(p))
    if kind == 14:
        return "say slice(%s, %s, %s)" % (t, rand_int(rng), rand_int(rng))
    if kind == 15:
        return "say slice(%s, %s)" % (t, rand_int(rng))
    if kind == 16:
        return "say reverse(chars(%s))" % t
    if kind == 17:
        return "say slice(chars(%s), %s, %s)" % (t, rand_int(rng), rand_int(rng))
    if kind == 18:
        p = pieces(rng, s)
        return "say index_of(chars(%s), %s)" % (t, lit(p))
    if kind == 19:
        return "yell %s" % t
    if kind == 20:
        return "whisper %s" % t
    if kind == 21:
        return "say mash(chars(%s))" % t
    if kind == 22:
        return "say join(split(%s, %s), %s)" % (t, lit(pieces(rng, s)), lit(rand_text(rng, 0, 2)))
    return "say lower(upper(%s))" % t


def main():
    for k, seed in enumerate([20260101, 20260102, 20260103, 20260104]):
        rng = random.Random(seed)
        lines = ["# seeded random text calls (see gen/make_fuzz.py): the interpreter is the reference"]
        for _ in range(220):
            lines.append(make_line(rng))
        # a few long sigma runs and nested calls, at the end of each file
        lines.append('say lower("' + "ΑΣ́Ω.ΣΑ'Σ 🥔 " * 40 + '")')
        lines.append('say lower(join(chars("ΑΣ.ΣΑ"), "Σ"))')
        name = "h_fuzz_%d.ptl" % (k + 1)
        with open(os.path.join(OUT, name), "w", encoding="utf-8", newline="\n") as f:
            f.write("\n".join(lines) + "\n")
    print("wrote 4 fuzz files to", OUT)


if __name__ == "__main__":
    main()
