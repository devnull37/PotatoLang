#!/usr/bin/env python3
"""make_hardening.py: writes the h_* hardening tests for src/backends/asm/rt_text.s.

Run from anywhere:  python3 tests/asm/text/gen/make_hardening.py
The files go to the parent folder (tests/asm/text/). In the fixed texts below, \\uXXXX (and
\\UXXXXXXXX) become the real characters. PotatoLang's own escapes (\\t \\" \\\\) are kept for the
PotatoLang lexer, so those texts are raw strings.
"""
import os
import re

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.dirname(HERE)
FILES = {}


def u(s):
    s = re.sub(r"\\U([0-9a-fA-F]{8})", lambda m: chr(int(m.group(1), 16)), s)
    return re.sub(r"\\u([0-9a-fA-F]{4})", lambda m: chr(int(m.group(1), 16)), s)


def add(name, text):
    FILES[name] = u(text)


# ----------------------------------------------------------------------------------------
#  Slices, indexes, lists
# ----------------------------------------------------------------------------------------
add("h01_slice_limits.ptl", r'''# slice with the extreme whole numbers, on lists and text
new var lo = -9223372036854775807 - 1
new var hi = 9223372036854775807
say slice("abc", lo, hi)
say slice("abc", hi, lo)
say slice("abc", lo, lo)
say slice("abc", hi, hi)
say slice("abc", 0, lo)
say slice([1, 2, 3], lo)
say slice([1, 2, 3], hi, 0)
say slice([1, 2, 3], 0, lo)
say slice([1, 2, 3], lo, hi)
say slice("héllo wörld", lo, -9223372036854775807)
say slice("日本語です", 2, hi)
say slice("日本語です", lo, -1)
say slice(["a", "b"], -1, -9223372036854775807)
''')

add("h02_slice_text_chars.ptl", r'''# slice on text counts characters, so accents, CJK and emoji are never cut in half
say slice("日本語です", -3)
say slice("日本語です", -3, -1)
say slice("日本語です", 1, -1)
say slice("🥔🥔x🥔", -2)
say slice("🥔🥔x🥔", 1, 3)
say slice("ée", 1)
say slice("ÀÉÎ", -2, -1)
say slice("ß", 0, 0)
say slice("ß", 1, 1)
say slice("ßΣ", 5, 1)
say slice("", 0)
say slice("", -1, 0)
say slice("x🥔́y", 1, 3)
''')

add("h03_slice_list_nested.ptl", r'''# slice on lists copies the items; nested items and mixed kinds come along unchanged
say slice([[1], "two", nothing, true, 5], 1, 4)
say slice([[1], "two", nothing, true, 5], -2)
say slice([[1], "two"], 2, 1)
say slice([], 0, 1)
say slice(["a"], -5, 5)
say slice(["🥔", "é", "日"], -3, -1)
say slice([nothing], 0, 0)
''')

add("h04_index_of_edges.ptl", r'''# index_of: empty needles, empty haystacks, and character positions (not bytes)
say index_of("abc", "")
say index_of("", "")
say index_of("", "a")
say index_of("日本語", "語")
say index_of("🥔🥔x", "x")
say index_of("éx", "x")
say index_of("abcabc", "ca")
say index_of("aaa", "aa")
say index_of("abc", "abcd")
say index_of([], 1)
say index_of([[1], [2]], [2])
say index_of([1, "1", 1.0], 1)
say index_of([nothing, true], nothing)
say index_of([nothing, false, true], true)
say index_of(["é", "e"], "e")
say index_of(["a", "b"], "c")
say index_of([1, 2.0], 2)
say index_of([[], [[]]], [[]])
''')

add("h05_index_of_long.ptl",
    "# index_of on a long text: the answer counts CHARACTERS (é is two bytes, 🥔 is four)\n"
    'new var t = "' + ("é" * 5000) + "xyz" + ("🥔" * 10) + '"\n'
    'say index_of(t, "xyz")\n'
    'say index_of(t, "é")\n'
    'say index_of(t, "🥔")\n'
    'say index_of(t, "zz")\n'
    "say length(t)\n"
    "say slice(t, 4998, 5003)\n")

add("h27_index_of_big.ptl",
    "# index_of and length on a 5013 character text with matches near the end\n"
    'new var t = "' + ("é" * 5000) + "xyz" + ("🥔" * 10) + '"\n'
    'say index_of(t, "xyz")\n'
    'say index_of(t, "🥔")\n'
    'say index_of(t, "🥔🥔")\n'
    'say index_of(t, "zz")\n'
    "say length(t)\n")

add("h24_list_big.ptl",
    "# a long list (3000 items): reverse, slice and index_of\n"
    'new var xs = chars("' + ("abcdefghij" * 300) + '")\n'
    "new var ys = reverse(xs)\n"
    "say length(ys)\n"
    "say slice(ys, 0, 3)\n"
    "say slice(ys, 2990)\n"
    'say index_of(xs, "j")\n'
    'say index_of(ys, "j")\n'
    'say index_of(xs, "k")\n'
    'say join(slice(xs, 2995), "")\n'
    "say length(slice(xs, -1000, -10))\n")

# ----------------------------------------------------------------------------------------
#  Split, trim, peel, replace, starts/ends, reverse, chars, length, join
# ----------------------------------------------------------------------------------------
add("h06_split_unicode_ws.ptl", r'''# split with no separator: every White_Space character cuts; look-alikes do not
say split("a\u0085b c d e f g h　i j")
say split("a​b﻿c᠎d‌e­f")
say split("\t x  y　 ")
say split("　")
say split("")
say split("日 本 語")
''')

add("h07_trim_unicode.ptl", r'''# trim: White_Space at both ends goes; zero-width joiners, BOM and Mongolian vowel sign stay
new var a = trim("\u0085 x \u0085")
say "[{a}]"
new var b = trim("​x​")
say "[{b}]"
new var c = trim("﻿x﻿")
say "[{c}]"
new var d = trim("   ")
say "[{d}]"
new var e = trim("")
say "[{e}]"
new var f = trim("　　日本　")
say "[{f}]"
new var g = trim(" ᠎ ")
say "[{g}]"
''')

add("h08_peel_mixed.ptl", r'''# peel: White_Space and ASCII punctuation come off both ends; the middle and Latin-1 marks stay
say peel("  ,.;!a?!,.  ")
say peel("((x)) ")
say peel("[[]]")
say peel("'quoted' 'text'")
say peel("a.b.c")
say peel("...")
say peel("日.本.!")
say peel("🥔!🥔?")
say peel("-_-x-_-")
say peel("\t\"quote\"\t")
say peel("~`@x#$")
say peel("¡¿x¡")
say peel("x¡")
say peel("\u007fx\u007f")
''')

add("h09_replace_edges.ptl", r'''# replace: an empty old text goes between every character; overlaps are not counted twice
say replace("", "", "x")
say replace("", "a", "b")
say replace("abc", "", "")
say replace("abc", "", "-")
say replace("é", "", "-")
say replace("aaaa", "aa", "b")
say replace("aaa", "aa", "b")
say replace("abab", "ab", "ab")
say replace("abab", "b", "bb")
say replace("x", "x", "")
say replace("日本", "本", "🥔")
say replace("a.b.c", ".", "")
say replace("🥔🥔🥔", "🥔🥔", "-")
say replace("aXbX", "X", "XX")
say replace("abc", "abcd", "z")
''')

add("h10_replace_unicode.ptl",
    "# replace with accents, a combining mark, CJK, and a long text (the result grows)\n"
    'new var t = "ÄÖÜ ÄÖÜ ß ÄÖÜ"\n'
    'say replace(t, "ÄÖÜ", "aou")\n'
    'say replace(t, "ß", "ss")\n'
    'say replace(t, " ", "")\n'
    'say replace("é́é", "́", "")\n'
    'say replace("日本語日本語", "本", "")\n'
    'new var big = "' + ("ab" * 20000) + '"\n'
    'say length(replace(big, "ab", "xyz"))\n'
    'say length(replace(big, "", "-"))\n')

add("h11_starts_ends.ptl", r'''# starts_with and ends_with: empty needles, longer needles, accents and emoji
say starts_with("", "")
say starts_with("", "a")
say starts_with("abc", "")
say starts_with("abc", "abcd")
say starts_with("日本語", "日本")
say starts_with("é", "e")
say starts_with("é", "e")
say ends_with("", "")
say ends_with("abc", "bc")
say ends_with("abc", "abc")
say ends_with("é🥔", "🥔")
say ends_with("aé", "é")
say ends_with("aé", "é")
say ends_with("aé", "é")
say ends_with("x", "xx")
''')

add("h12_reverse_edges.ptl", r'''# reverse: by character. A combining mark stays with its letter; emoji stay whole.
say reverse("")
say reverse("a")
say reverse("ab")
say reverse("éx")
say reverse("🥔x🥔")
say reverse("日本語")
say reverse([])
say reverse([1])
say reverse([[1, 2], "x", nothing, true])
say reverse(["a", "b", "c", "d", "e"])
say reverse(["é", "🥔"])
''')

add("h13_chars_edges.ptl", r'''# chars: one character per item, combining marks and joined emoji included
say chars("")
say chars("é")
say chars("🥔‍🥔")
say chars("a b")
say length(chars("日本語"))
say join(chars("日本🥔語"), "")
for each c in chars("é́🥔")
    say "{c}|"
end
''')

add("h14_length_edges.ptl", r'''# length counts characters: marks, emoji, CJK, and the empty things
say length("")
say length("é")
say length("🥔")
say length("日本語")
say length([])
say length([[], [[]]])
say len("ß")
say len("́́")
say length("a b\tc\nd")
''')

add("h15_join_edges.ptl", r'''# join: every item is shown the way say shows it; the separator goes between the items
say join([])
say join([], "x")
say join(["a"], "|||")
say join([1, "two", nothing, true, [3, "four"]], ", ")
say join(["é", "🥔", "日"], "→")
say mash(["a", "b"])
say join([[1], [[2]]], "")
say join(["a", "b"], "\"")
say join(["x"], "")
say mash([1, 2, 3])
say join([false, true], "\t")
''')

add("h16_split_sep.ptl", r'''# split with a separator: every piece between matches, the empty pieces kept
say split("aaaa", "aa")
say split("aaa", "aa")
say split("a,b,,c,", ",")
say split(",", ",")
say split(",,", ",")
say split("abc", "abc")
say split("abcabc", "abc")
say split("🥔🥔🥔", "🥔")
say split("日本日", "日")
say split("abc", "abcd")
say split("abc", "c")
say split("", "")
say split("", ",")
say split("a", "")
say split("🥔", "")
say split("é", "")
say split("a--b--", "--")
''')

add("h29_split_all_ws.ptl", r'''# every White_Space character (Rust's list) separates words, and the look-alikes do not
say split("w w\u0085w w w w w w w w w w w w w w w w w w　w")
say length(split("w w\u0085w w w w w w w w w w w w w w w w w w　w"))
say length(split("w​w‌w‍w⁠w­w᠎w؜w‎w‏w"))
''')

add("h22_split_join_big.ptl",
    "# a long text: 3000 pieces, split, joined back, and sliced\n"
    'new var t = "' + ", ".join("item%d" % i for i in range(3000)) + '"\n'
    'new var parts = split(t, ", ")\n'
    "say length(parts)\n"
    'say length(join(parts, ", "))\n'
    "say slice(parts, -2)\n"
    "say length(split(t))\n"
    'say length(join(parts, ""))\n'
    'say upper(slice(split(t, ", "), 2998))\n')

add("h25_trim_big.ptl",
    "# trim and peel over long runs of spaces and punctuation\n"
    'new var t = "' + (" " * 50000) + "x" + (" " * 50000) + '"\n'
    "say trim(t)\n"
    "say length(trim(t))\n"
    'say peel("' + ("." * 50000) + "x" + ("!" * 50000) + '")\n'
    "say length(peel(t))\n")

add("h30_sigma_long.ptl",
    "# final sigma over a long text: some words end in a capital sigma, some do not\n"
    'new var t = "' + ("ΑΣ ΟΔΟΣ ΣΟΦΟΣ Σ́Ω ") * 500 + '"\n'
    "say lower(t)\n"
    "say length(lower(t))\n"
    "say upper(t)\n")

# ----------------------------------------------------------------------------------------
#  Case mapping, and the words it changes
# ----------------------------------------------------------------------------------------
add("h17_upper_special.ptl", r'''# upper: multi-character results and odd letters
say upper("ǰﬁŉΐßẞǅﬀᾳıſς")
say upper("straße")
say upper("ǆ ǅ Ǆ")
say upper("ﬅﬆ")
say upper("ɐ ɑ ɒ ǈ ǋ")
say upper("é́ß")
say upper("ΑΣ ΟΔΟΣ ς")
say upper("🥔ßİ")
''')

add("h18_lower_special.ptl", r'''# lower: Kelvin sign, Ohm sign, dotted capital I, and friends
say lower("İİ")
say lower("ΩKÅ")
say lower("Ǆǅǆ")
say lower("ẞΪᾼ")
say lower("ÀÉÎÕÜ")
say lower("ΑΒΓΔ")
say lower("ΑΣİΣ")
say lower("İΑΣ.")
''')

add("h19_sigma_edges.ptl", r'''# final sigma: the word must end, skipping apostrophes, dots, marks and joiners
say lower("ΑΣ")
say lower("Σ")
say lower("ΑΣ.")
say lower("ΑΣ'")
say lower("ΑΣ1")
say lower("ΑΣΑ")
say lower("ΑΣ Α")
say lower("ΑΣ́")
say lower("ΆΣ")
say lower("ΑΣ­")
say lower("ΑΣ​")
say lower("ΑΣ​Α")
say lower("ΑΣ-́")
say lower("ΟΔΟΣ ΚΑΙ ΜΑΘΗΜΑΤΑ ΣΟΦΟΣ")
say lower("ΑΣ🥔")
say lower("🥔ΑΣ")
say lower("ΑΣ ΑΣ.ΑΣ")
whisper "ΟΔΟΣ ΣΟΦΟΣ"
yell "ΟΔΟΣ"
''')

add("h20_yell_whisper_values.ptl", r'''# yell and whisper join all the values first, then change the case of the whole line
yell "straße", 5, "ÀÉÎ"
whisper "ÀÉÎ", ["ΟΔΟΣ", "ß"], nothing, true
yell ["ß"]
yell "", "", ""
whisper "日本 🥔"
yell "ǅ"
write "ß"
say "!"
''')

add("h21_case_long.ptl",
    "# a long mixed text: upper and lower must agree with the interpreter all the way through\n"
    'new var t = "' + ("aΣbΑßÀÉÎéİıſ🥔日本Привет ΟΔΟΣ ǅǆ Σ́Ω ") * 300 + '"\n'
    "say upper(t)\n"
    "say lower(t)\n"
    "say length(upper(t))\n"
    "say length(lower(t))\n")

add("h23_roundtrip.ptl", r'''# round trips: each function undone by its partner gives back the text
new var t = "Ünïcødé 🥔 日本語 é ßΣ"
say reverse(reverse(t))
say join(chars(t), "")
say join(split(t, " "), " ")
say join(reverse(chars(t)), "")
say replace(replace(t, "🥔", "P"), "P", "🥔")
say slice(t, 0, length(t))
say trim(peel(t))
say upper(lower(t))
say lower(upper("ΑΣΟΣ ΣΑΣ"))
''')

add("h28_for_each_text.ptl", r'''# for each over a text: one character per round, the same as chars
for each c in "á🥔日"
    say "[{upper(c)}{lower(c)}]"
end
for each c in chars("")
    say "never"
end
say "done"
''')

# ----------------------------------------------------------------------------------------
#  Four-byte ignorable marks around sigma, and the string builder's growth boundaries
# ----------------------------------------------------------------------------------------
add("h31_sigma_ignorable4.ptl", r"""# final sigma after four-byte Case_Ignorable marks (tags and variation selectors)
say lower("ΑΣ\U000e0001")
say lower("ΑΣ\U000e0020\U000e007f")
say lower("ΑΣ\U000e0100")
say lower("\U00010376Σ")
say lower("ΑΣ\U0001d165Α")
say lower("ΑΣ\U000e01efA")
say lower("Σ\U000e0001Σ")
say lower("Α\U000e0001Σ\U000e0001.")
""")

FILES["h32_grow_boundaries.ptl"] = (
    "# the string builder grows at its capacity limits; these lengths cross them\n"
    + "".join('say upper("%s")\n' % ("aé🥔Σ日ß"[: 1 + (n * 7) % 13] * 1 + ("é" * (n % 9))) for n in range(40, 75))
    + "".join('say lower("%s")\n' % (("ΑΣ 🥔Σ日" * 3)[: n]) for n in range(100, 125))
    + "".join('say reverse("%s")\n' % ("日" * n) for n in (55, 56, 57, 111, 112, 113))
    + 'new var big = "' + ("ŉ" * 300) + '"\n'
    + 'say length(upper(big))\n'
    + 'say length(join(chars(big), "é"))\n'
)

add("h33_same_text.ptl", r"""# one text object used as both haystack and needle (no aliasing problems)
new var t = "aé🥔"
say replace(t, t, "x")
say split(t, t)
say index_of(t, t)
say starts_with(t, t)
say ends_with(t, t)
say slice(t, 0)
say join(chars(t), t)
say replace(t, "", t)
say replace("", "", t)
say split("", "")
""")

_thirty = "日本語" * 10
_thirtyone = _thirty + "語"
ERRORS_EXTRA = {
    "h_err_slice_from_30.ptl": 'say slice(2, "' + _thirty + '")\n',
    "h_err_slice_from_31.ptl": 'say slice(2, "' + _thirtyone + '")\n',
}
for _name, _text in ERRORS_EXTRA.items():
    add(_name, _text)

# ----------------------------------------------------------------------------------------
#  contains (needs rt_ops for p_in)
# ----------------------------------------------------------------------------------------
add("h26_contains.ptl", r'''# contains(x, v) asks "is v in x?" (the other way round gives other answers)
say contains("hello", "ell")
say contains("hello", "olleh")
say contains("hello", "")
say contains("", "")
say contains("", "a")
say contains("日本語", "本")
say contains([1, [2]], [2])
say contains([], 1)
say contains(["a", nothing], nothing)
say contains([1, 2.0], 2)
say contains("ÀÉ", "É")
say contains([1, 2, 3], 4)
''')

# ----------------------------------------------------------------------------------------
#  Errors: one small program each (the message and hint must match the interpreter)
# ----------------------------------------------------------------------------------------
ERRORS = {
    "h_err_index_of_truth.ptl": 'say index_of(true, "x")\n',
    "h_err_index_of_needle_list.ptl": 'say index_of("abc", ["a"])\n',
    "h_err_index_of_needle_nothing.ptl": 'say index_of("日本", nothing)\n',
    "h_err_slice_nothing.ptl": "say slice(nothing, 0)\n",
    "h_err_slice_to_list.ptl": 'say slice("abc", 0, [1])\n',
    "h_err_slice_from_long.ptl": 'say slice("0123456789012345678901234567890123456789", "x")\n',
    "h_err_slice_from_cjk.ptl": 'say slice(3, "' + ("日本語" * 12) + '")\n',
    "h_err_slice_list_to_text.ptl": 'say slice([1, 2], 0, "1234567890123456789012345678901234567890")\n',
    "h_err_slice_to_truth.ptl": 'say slice(["a"], 0, false)\n',
    "h_err_slice_from_truth.ptl": 'say slice("abc", true)\n',
    "h_err_join_nothing.ptl": "say join(nothing)\n",
    "h_err_mash_text.ptl": 'say mash("abc")\n',
    "h_err_join_sep_truth.ptl": "say join([1], true)\n",
    "h_err_chips_list.ptl": "say chips([1, 2])\n",
    "h_err_split_one_truth.ptl": "say split(false)\n",
    "h_err_split_sep_list.ptl": 'say split("a", ["b"])\n',
    "h_err_replace_nothing_new.ptl": 'say replace("a", "b", nothing)\n',
    "h_err_replace_old_list.ptl": 'say replace("a", [], "b")\n',
    "h_err_starts_nothing.ptl": 'say starts_with(nothing, "a")\n',
    "h_err_ends_truth_second.ptl": 'say ends_with("a", true)\n',
    "h_err_ends_list_first.ptl": 'say ends_with([], "a")\n',
    "h_err_peel_list.ptl": 'say peel(["a"])\n',
    "h_err_trim_nothing.ptl": "say trim(nothing)\n",
    "h_err_reverse_nothing.ptl": "say reverse(nothing)\n",
    "h_err_lower_nothing.ptl": "say lower(nothing)\n",
    "h_err_slice_to_nothing.ptl": 'say slice("abc", 0, nothing)\n',
    "h_err_slice_thing_bad_to.ptl": 'say slice(5, 1, "x")\n',
    "h_err_slice_both_bad.ptl": "say slice(nothing, nothing)\n",
    "h_err_replace_both_bad.ptl": "say replace(nothing, [], 5)\n",
    "h_err_index_of_both_bad.ptl": "say index_of(5, [1])\n",
    "h_err_join_both_bad.ptl": "say join(5, 6)\n",
    "h_err_split_both_bad.ptl": "say split(5, 6)\n",
    "h_err_starts_both_bad.ptl": "say starts_with(5, 6)\n",
    "h_err_slice_from_newline.ptl": 'say slice(5, "a\\nb\\tc")\n',
    "h_err_in_function.ptl": (
        "func shout x\n"
        '    say "about to shout"\n'
        "    say upper(x)\n"
        "end\n"
        'say "before"\n'
        "call shout with 5\n"
        'say "never"\n'
    ),
}
for _name, _text in ERRORS.items():
    add(_name, _text)


def main():
    for name, text in sorted(FILES.items()):
        with open(os.path.join(OUT, name), "w", encoding="utf-8", newline="\n") as f:
            f.write(text)
    print("wrote %d files to %s" % (len(FILES), OUT))


if __name__ == "__main__":
    main()
