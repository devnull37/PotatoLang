# make_tests.py: writes the PotatoLang test programs (t*.ptl) and the error cases (err_*.ptl)
# into the test folder. Run: python3 gen/make_tests.py   (from the test folder or anywhere).
# In the text below, «HEX» becomes that Unicode code point (so combining marks and odd spaces are exact).
import os, re, sys
OUT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))   # the test folder

def cp(s):
    return re.sub(r"«([0-9A-Fa-f]+)»", lambda m: chr(int(m.group(1), 16)), s)

T = {}
T["t01_length.ptl"] = cp(r'''# length / len: characters, not bytes. Lists count their items.
say length("")
say length("spud")
say len("héllo")
say length("🥔")
say length("🥔🥔 spud 🥔")
say length("日本語のテキスト")
say length("é")
say length("naïve café")
say len([])
say len([1, 2, 3])
say length(["a", "bb", [1, 2]])
say length(" ")
say length("tab	inside")
say length("ß İ ǅ ﬁ")
''')
T["t02_case.ptl"] = r'''# upper and lower: Rust's rules, from ASCII to the odd corners
say upper("hello, world!")
say lower("HELLO, WORLD!")
say upper("straße")
say upper("ǆ ǅ ǈ")
say lower("ǅ Ǆ")
say upper("café naïve")
say lower("ÀÉÎÕÜ")
say upper("ÿ ŉ ſ ﬁ")
say lower("İ")
say lower("İstanbul")
say upper("ıi")
say lower("ΑΒΓΔ αβγδ")
say upper("αβγδ ς σ")
say lower("ΟΔΟΣ")
say lower("ΟΔΟΣ ΑΣ")
say lower("ΑΣ.")
say lower("Σ")
say lower("ΑΣΑ")
say lower("Α'Σ")
say lower("Α.Σ")
say lower("ΑΣ")
say lower("ΑΣ 1")
say lower("A1Σ")
say lower("ʕΣ")
say lower("AΣʕ")
say upper("Ωmega ΩΩ")
say lower("ЖИВОТНОЕ Привет")
say upper("привет ѐ")
say upper("日本語 abc 🥔")
say lower("🥔 ABC 日本")
say upper("")
say lower("")
say upper("a1 b2!")
say lower(upper("MiXeD ß Σ İ"))
say upper("e«0301»")
say lower("E«0301» Ä")
say upper("𐐨 𐐩")
say lower("𐐀 𐐁")
'''

T["t03_yell_whisper.ptl"] = r'''# yell (upper) and whisper (lower) print the same way say does, in the other case
yell "straße"
whisper "ÀÉÎ"
yell "hello", "wörld", 42, yes
whisper "ΟΔΟΣ ΣΟΦΟΣ", "İ", [1, "ÉTÉ"]
yell "mixed 🥔 spud ß"
whisper "ΑΣ ΑΣ."
yell nothing
say "done"
'''

T["t04_trim_peel.ptl"] = r'''# trim: White_Space at both ends. peel: White_Space and ASCII punctuation at both ends.
# Each literal goes into a variable first (quotes inside { } are not allowed here).
new var t0 = "   spud   "
say "[{trim(t0)}]|[{peel(t0)}]"
new var t1 = "\t\n spud \n"
say "[{trim(t1)}]|[{peel(t1)}]"
new var t2 = "«00A0»nbsp«00A0»"
say "[{trim(t2)}]|[{peel(t2)}]"
new var t3 = "«2003»em«3000»ideo«2028»ls«0085»nel«0085»"
say "[{trim(t3)}]|[{peel(t3)}]"
new var t4 = "«200B»zwsp«200B»"
say "[{trim(t4)}]|[{peel(t4)}]"
new var t5 = ""
say "[{trim(t5)}]|[{peel(t5)}]"
new var t6 = "   "
say "[{trim(t6)}]|[{peel(t6)}]"
new var t7 = "x"
say "[{trim(t7)}]|[{peel(t7)}]"
new var t8 = "日本 語 "
say "[{trim(t8)}]|[{peel(t8)}]"
new var t9 = "...hi!!!"
say "[{trim(t9)}]|[{peel(t9)}]"
new var t10 = "  (\"quoted\") "
say "[{trim(t10)}]|[{peel(t10)}]"
new var t11 = "¿qué pasa?"
say "[{trim(t11)}]|[{peel(t11)}]"
new var t12 = "\[\]\{\}<>"
say "[{trim(t12)}]|[{peel(t12)}]"
new var t13 = "a-b_c"
say "[{trim(t13)}]|[{peel(t13)}]"
new var t14 = "«3000»…«2026»spud«2026»…"
say "[{trim(t14)}]|[{peel(t14)}]"
new var t15 = "'twas"
say "[{trim(t15)}]|[{peel(t15)}]"
new var t16 = ""
say "[{trim(t16)}]|[{peel(t16)}]"
new var t17 = "!?"
say "[{trim(t17)}]|[{peel(t17)}]"
new var t18 = "🥔!"
say "[{trim(t18)}]|[{peel(t18)}]"
new var t19 = "~`^|\\ \\"
say "[{trim(t19)}]|[{peel(t19)}]"
new var t20 = "«00A0»«2003»«3000» spud «3000»"
say "[{trim(t20)}]|[{peel(t20)}]"
'''
T["t04_trim_peel.ptl"] = cp(T["t04_trim_peel.ptl"])

T["t05_split.ptl"] = r'''# split: words (no arguments), or pieces between a separator (empty pieces kept)
say split("a b   c")
say split("  leading and trailing  ")
say split("")
say split("   ")
say split("one")
say split("tab\tsep\nnl«00A0»nbsp«2003»emsp«3000»ideo")
say split("a,,b", ",")
say split(",a,", ",")
say split("", ",")
say split("abc", "")
say split("日本語", "")
say split("🥔,🥔", ",")
say split("a--b--c", "--")
say split("aaa", "aa")
say split("abc", "abc")
say split("abc", "z")
say split("ééé", "é")
say split("x: y: z", ": ")
say split("line1\nline2", "\n")
say split("a,b", ",,")
say split("", "")
say split("abc,", ",")
'''
T["t05_split.ptl"] = cp(T["t05_split.ptl"])

T["t06_join.ptl"] = r'''# join (also called mash): items shown the way say shows them, between the separator
say join(["a", "b", "c"], ", ")
say join(["a", "b", "c"])
say mash(["x", "y"])
say join([], "-")
say join([1, yes, nothing, "t"], "|")
say join([[1, "two"], [], [3]], " ")
say join(["é", "🥔", "日本"], "«00B7»")
say join(["only"], "--")
say join(["a", "b"], "")
say join(split("a b c", " "), "+")
say join(chars("abc"), "")
say mash(chars("🥔🥔"))
'''
T["t06_join.ptl"] = cp(T["t06_join.ptl"])

T["t07_replace.ptl"] = r'''# replace: every match, left to right, without overlaps. An empty old text goes everywhere.
say replace("hello world", "o", "0")
say replace("aaa", "aa", "-")
say replace("abc", "", "-")
say replace("", "", "-")
say replace("", "x", "-")
say replace("abc", "x", "y")
say replace("日本語", "本", "【本】")
say replace("🥔 spud 🥔", "🥔", "potato")
say replace("ééé", "é", "e")
say replace("abcabc", "abc", "")
say replace("a.b.c", ".", " dot ")
say replace("ab", "ab", "")
say replace("xyz", "xyz", "XYZ")
say replace("banana", "ana", "ANA")
say replace("Hello", "hello", "bye")
say replace("tab\tkeep", "\t", " ")
say replace("é", "", "|")
say replace("🥔x", "", "")
'''

T["t08_starts_ends.ptl"] = r'''# starts_with and ends_with: a text (or a part of it) at the front or the back
say starts_with("spud", "sp")
say starts_with("spud", "")
say starts_with("spud", "spud")
say starts_with("spud", "spuds")
say starts_with("", "")
say starts_with("", "a")
say starts_with("🥔spud", "🥔")
say ends_with("spud", "ud")
say ends_with("spud", "")
say ends_with("", "")
say ends_with("spud", "spud!")
say ends_with("日本語", "語")
say ends_with("日本語", "本")
say starts_with("ééé", "éé")
say ends_with("naïve", "ve")
say ends_with("abc", "bc")
say starts_with("abc", "ac")
'''

T["t09_index_of.ptl"] = r'''# index_of: the first match. For text, the answer counts CHARACTERS. -1 when missing.
say index_of("hello", "l")
say index_of("hello", "z")
say index_of("héllo", "l")
say index_of("🥔🥔spud", "spud")
say index_of("日本語", "語")
say index_of("abc", "")
say index_of("", "")
say index_of("", "a")
say index_of("aaa", "aa")
say index_of([1, 2, 3], 2)
say index_of([1, 2, 3], 9)
say index_of([1, 2.0, 3], 2)
say index_of(["a", "b"], "b")
say index_of([[1], [2]], [2])
say index_of([], 1)
say index_of([nothing, yes], nothing)
say index_of([1, "1"], "1")
say index_of("e«0301»x", "x")
'''
T["t09_index_of.ptl"] = cp(T["t09_index_of.ptl"])

T["t10_slice.ptl"] = r'''# slice: from up to (not including) to. Negative counts from the end. Ends are clamped.
say slice("abcdef", 1, 4)
say slice("abcdef", 2)
say slice("abcdef", -2)
say slice("abcdef", -3, -1)
say slice("abcdef", 4, 2)
say slice("abcdef", -100, 100)
say slice("abcdef", 0, 0)
say slice("", 0, 5)
say slice("日本語テキスト", 2, 5)
say slice("🥔🥔spud🥔", 1, 3)
say slice("🥔🥔spud🥔", -1)
say slice([1, 2, 3, 4, 5], 1, 3)
say slice([1, 2, 3, 4, 5], -2)
say slice([1, 2, 3], 5)
say slice([], 0)
say slice([1, "two", [3]], 1, 3)
say slice("abc", 3, 3)
say slice("abc", 1, 100)
say slice("abc", -1, 0)
say slice([1, 2], -9, 1)
'''

T["t11_chars_reverse.ptl"] = r'''# chars (also called chips) and reverse, by character: accents and emoji stay whole
say chars("abc")
say chars("")
say chars("é🥔日")
say chars("e«0301»x")
say reverse("abc")
say reverse("")
say reverse("日本語")
say reverse("🥔 spud 🥔")
say reverse("ééé")
say reverse("e«0301»x")
say reverse([1, 2, 3])
say reverse([])
say reverse(["a", [1, 2], nothing])
say reverse(reverse("palindrome?"))
say chips("hi🥔")
say length(chars("🥔🥔🥔"))
'''
T["t11_chars_reverse.ptl"] = cp(T["t11_chars_reverse.ptl"])

T["t12_empty.ptl"] = r'''# every text built-in on the empty text (and the empty list)
say upper("")
say lower("")
say trim("")
say peel("")
say split("")
say split("", "x")
say join([])
say replace("", "a", "b")
say starts_with("", "")
say ends_with("", "")
say chars("")
say index_of("", "x")
say slice("", 0, 1)
say reverse("")
say length("")
say reverse([])
say len([])
say split("", "")
'''

T["t13_mixed.ptl"] = r'''# text built-ins on values from variables, expressions and loops
new var s = "Hello Wörld"
say upper(s), lower(s)
say "{length(s)}"
say chars(s)
say reverse(split(s, " "))
say join(reverse(split(s, " ")), " ")
say "{replace(s, "o", "0")}!"
new var big = ""
count i from 1 to 300
    set big to "{big}abcdé🥔"
end
say length(big)
say length(upper(big))
say length(reverse(big))
say length(split(big, "🥔"))
say slice(big, 0, 12)
say index_of(big, "🥔d")
say length(chars(big))
for each c in chars("aé🥔")
    say "{upper(c)}{lower(c)}"
end
'''

# error cases: one line each (a runtime error stops the program)
E = {}
E["err_after_output.ptl"] = r'''say "before"
say "lines"

# a comment, then the failing line is 5
say "still here: {length("abc")}"
say upper(5)
say "never"
'''
E["err_ok_then_fine.ptl"] = r'''say "a"
say chars("x")
'''
E["err_upper_num.ptl"] = 'say upper(5)\n'
E["err_lower_list.ptl"] = 'say lower([1, 2])\n'
E["err_upper_nothing.ptl"] = 'say upper(nothing)\n'
E["err_trim_float.ptl"] = 'say trim(3.5)\n'
E["err_peel_truth.ptl"] = 'say peel(yes)\n'
E["err_split_num.ptl"] = 'say split(5)\n'
E["err_split_sep_num.ptl"] = 'say split("a", 5)\n'
E["err_split_first_num.ptl"] = 'say split(5, ",")\n'
E["err_join_text.ptl"] = 'say join("abc")\n'
E["err_join_empty_text.ptl"] = 'say join("")\n'
E["err_mash_num.ptl"] = 'say mash(5)\n'
E["err_join_sep_num.ptl"] = 'say join([1], 5)\n'
E["err_replace_text.ptl"] = 'say replace(5, "a", "b")\n'
E["err_replace_old.ptl"] = 'say replace("a", 5, "b")\n'
E["err_replace_new.ptl"] = 'say replace("a", "b", [1])\n'
E["err_replace_list_first.ptl"] = 'say replace([1, 2, 3], "a", "b")\n'
E["err_replace_one_item.ptl"] = 'say replace(["x"], "a", "b")\n'
E["err_starts_text.ptl"] = 'say starts_with(5, "a")\n'
E["err_starts_part.ptl"] = 'say starts_with("a", 5)\n'
E["err_ends_part.ptl"] = 'say ends_with("abc", nothing)\n'
E["err_chars_num.ptl"] = 'say chars(5)\n'
E["err_chips_truth.ptl"] = 'say chips(yes)\n'
E["err_index_of_num.ptl"] = 'say index_of(5, 1)\n'
E["err_index_of_needle.ptl"] = 'say index_of("abc", 5)\n'
E["err_slice_from_text.ptl"] = 'say slice("abc", "x")\n'
E["err_slice_from_float.ptl"] = 'say slice("abc", 1.5)\n'
E["err_slice_to_text.ptl"] = 'say slice("abc", 1, "x")\n'
E["err_slice_thing.ptl"] = 'say slice(5, 1)\n'
E["err_slice_thing_bad_from.ptl"] = 'say slice(5, "x")\n'
E["err_slice_list_bad_to.ptl"] = 'say slice([1, 2], 0, yes)\n'
E["err_reverse_num.ptl"] = 'say reverse(5)\n'
E["err_len_nothing.ptl"] = 'say len(nothing)\n'
E["err_length_truth.ptl"] = 'say length(yes)\n'
E["err_length_float.ptl"] = 'say length(2.5)\n'
E["err_join_long_text.ptl"] = 'say join("' + "é" * 40 + '")\n'
E["err_join_text_with_emoji.ptl"] = 'say join("🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔🥔")\n'
E["err_upper_list_desc.ptl"] = 'say upper(["a", "b", [1]])\n'
E["err_upper_text_in_say.ptl"] = 'say "total: " + upper(7)\n'
E["err_reverse_truth_in_list.ptl"] = 'say reverse(yes)\n'

T["t03b_yell_floats.ptl"] = r"""# needs rt_float (sb_float): floats shown by yell and whisper
yell 2.5, "wörld", 42
whisper 3.0, "ΟΔΟΣ"
say "done"
"""
T["t06b_join_floats.ptl"] = r"""# needs rt_float: floats inside join and mash
say join([0.1, -0.0, 10000000000000000.0, 123456789.125], "|")
say join([1.5, "x", [2.0]], "")
say join([1, 2.5, yes, nothing, "t"], "|")
say join([[3.0]], " ")
say mash([0.30000000000000004])
"""
T["t15_contains.ptl"] = r"""# needs rt_ops (p_in): contains(container, value) is "value in container"
say contains("hello", "ell")
say contains("hello", "xyz")
say contains("hello", "")
say contains("🥔 spud", "spud")
say contains([1, "two", [3]], 1)
say contains([1, "two", [3]], "two")
say contains([1, 2.0], 2)
say contains([], 1)
say contains([[1, 2]], [1, 2])
say contains("日本語", "本")
"""
E_CONTAINS = {}
E_CONTAINS["err_contains_num_text.ptl"] = 'say contains(5, "a")\n'
E_CONTAINS["err_contains_text_num.ptl"] = 'say contains("abc", 5)\n'

T["t02b_case_more.ptl"] = cp(r"""# case results of 2 to 4 bytes, and one character becoming several (ﬀ, ᾳ, ǰ, ΐ)
say upper("Ꭰ«AB70»")
say lower("«13A0»«AB70»«13A0»")
say upper("ﬀ ﬁ ﬂ ﬃ ﬄ ﬅ ﬆ")
say upper("ᾳ ǰ ΐ ŉ")
say lower("İİİ")
say upper("ǰ")
say lower("Ⓐⓑ Ａ ａ")
say upper("ǅǅǅ ǆǆ")
say upper("ⴀⴁ")
say lower("Ⴀ Ⴁ Ა")
say upper("ꞔ ɐ ɒ")
say lower("𐐀𐐨")
say upper("𝐚𝑎")
say lower("ÆØÅ ÞÐ ẞ")
say lower("ΣΑΣ ΣΑΣ, ΟΔΟΣ! ΑΣ ΑΣ")
""")

T["t05b_split_edges.ptl"] = cp(r"""# split: separators at the ends, and matches that touch
say split(",,,", ",")
say split(",", ",")
say split("a,", ",")
say split(",a", ",")
say split("a«3000»b", "«3000»")
say split("🥔🥔🥔", "🥔🥔")
say split("aaaa", "a")
say split("ab", "b")
say split("a b", " ")
say split("a  b", " ")
say split("x", "xx")
say split("sep at end sep", " sep")
say split("     ", " ")
say split("a«00A0»b c", " ")
say split("a«00A0»b c")
""")

T["t10b_slice_edges.ptl"] = r"""# slice: the extreme whole numbers, and negative ends on lists
say slice("abc", 9223372036854775807)
say slice("abc", 0, 9223372036854775807)
say slice("abc", -9223372036854775807)
say slice("abc", -9223372036854775807, -9223372036854775807)
say slice([1, 2, 3], -9223372036854775807, -1)
say slice([1, 2, 3], 1, -9)
say slice(["a", "b", "c"], -1, 3)
say slice("🥔🥔🥔", -2, -1)
say slice([[1], [2], [3]], 1, 2)
say slice("", -1, -1)
"""

T["t16_big.ptl"] = r"""# a big text (about 200 KB): every text built-in on it, and printing it all
new var big = ""
count i from 1 to 2000
    set big to "{big}abcdéfghij🥔klmnopqrstuvwxyz ABCDEFGHIJKLMNOPQRSTUVWXYZ 0123456789ΣΑΣ🥔ßİ"
end
say length(big)
say length(upper(big))
say length(lower(big))
say length(reverse(big))
say length(split(big, "🥔"))
say length(replace(big, "é", "eh"))
say index_of(big, "ZZ")
say index_of(big, "ΣΑΣ🥔ßİ")
say slice(big, -20)
say length(join(chars(big), "-"))
say upper(slice(big, 0, 30))
say big
"""

T["t17_lists_big.ptl"] = r"""# lists with thousands of items, made from a big text
new var big = ""
count i from 1 to 1500
    set big to "{big}xyz🥔é"
end
new var letters = chars(big)
say length(letters)
say index_of(letters, "é")
say index_of(letters, "q")
say slice(letters, 3000, 3005)
say length(reverse(letters))
say slice(reverse(letters), 0, 4)
say join(slice(letters, 0, 8), "")
say length(split(join(letters, ""), "🥔"))
"""

for name, body in T.items():
    open(os.path.join(OUT, name), "w", encoding="utf-8").write(cp(body) if "«" in body else body)
for name, body in list(E.items()) + list(E_CONTAINS.items()):
    open(os.path.join(OUT, name), "w", encoding="utf-8").write(cp(body))
print("wrote", len(T), "programs and", len(E), "error cases")
