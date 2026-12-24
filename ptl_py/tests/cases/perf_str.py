# fast paths of str methods: ASCII and non-ASCII, empty, ranges, overlapping matches, huge inputs
def t(f):
    try:
        print(repr(f()))
    except Exception as e:
        print(type(e).__name__, e)

texts = ["", "a", "abc", "hello world", "  padded text \t\n", "aaaa", "abababab", "héllo wörld ñandú", "日本語のテキスト 日本", "x\u00a0y\u2003z\u3000", "tab\tsep\tvalue", "ÀÉÎÕÜ àéîõü ß ǆ", "mixed CASE Text 123"]
subs = ["", "a", "ab", "aa", "o", "wor", "ö", "日本", "\t", "zzz", "text", " ", "\u00a0"]
for x in texts:
    for p in subs:
        print(repr(x), repr(p), x.find(p), x.rfind(p), x.count(p), p in x, x.startswith(p), x.endswith(p), x.partition(p) if p else "-", x.rpartition(p) if p else "-")
        for a, b in ((0, 3), (1, None), (-3, -1), (2, 100), (5, 2), (-100, 100)):
            print(x.find(p, a, b) if b is not None else x.find(p, a), x.rfind(p, a, b) if b is not None else x.rfind(p, a), x.count(p, a, b) if b is not None else x.count(p, a), x.startswith(p, a), x.endswith(p, a, b) if b is not None else x.endswith(p, a), end=" | ")
        print()
        t(lambda: x.index(p)); t(lambda: x.rindex(p, 1))
for x in texts:
    print(repr(x), x.upper(), x.lower(), x.title(), x.capitalize(), x.swapcase(), x.casefold(), x.strip(), x.lstrip(), x.rstrip(), x.isalpha(), x.isdigit(), x.isalnum(), x.isspace(), x.isupper(), x.islower(), x.isidentifier(), x.isascii(), x.istitle(), x.isnumeric(), x.isdecimal())
    print(x.center(25), x.ljust(20, "*"), x.rjust(20, "é"), x.zfill(15), x.center(25, "-"), x.expandtabs(4))
    for sp in (None, "", " ", "a", "ab", "aa", "o", "ö", "日本", "\t", "e "):
        for mx in (-1, 0, 1, 2, 5):
            t(lambda: x.split(sp, mx)); t(lambda: x.rsplit(sp, mx))
    print(x.splitlines(), x.splitlines(True), x.split(), x.rsplit(), x.split(maxsplit=1), x.rsplit(maxsplit=1))
    for st in ("", " ", "a", "ab", "a ", "éö", "日", "\n\t ", "x\u00a0", "lo"):
        print(repr(x.strip(st)), repr(x.lstrip(st)), repr(x.rstrip(st)))
    for old, new in (("a", "b"), ("a", ""), ("", "-"), ("ab", "ba"), ("o", "00"), ("ö", "oe"), ("日本", "JP"), (" ", "_"), ("aa", "a"), ("l", "ll")):
        for c in (-1, 0, 1, 2, 100):
            print(x.replace(old, new, c), end="|")
        print(x.replace(old, new))
    print(x.removeprefix("a"), x.removesuffix("t"), x.removeprefix(""), x.removeprefix(x), x.removesuffix(x))
# separators that overlap themselves
print("aaa".split("aa"), "aaa".rsplit("aa"), "aaaa".split("aa"), "aaaaa".rsplit("aa", 1), "abababa".split("aba"), "abababa".rsplit("aba"))
print("aaaa".count("aa"), "aaaa".replace("aa", "b"), "aaaaa".replace("aa", "b"), "ababa".replace("aba", "x"), "ababa".count("aba"))
# line breaks
s = "a\nb\r\nc\rd\x0be\x0cf\x1cg\x1dh\x1ei\x85j\u2028k\u2029l\r\n\r\n"
print(s.splitlines(), s.splitlines(True), "".splitlines(), "\n".splitlines(), "a\n".splitlines(True), "\r\n".splitlines(True), "x\ry".splitlines())
# join
print(",".join([]), ",".join(["a"]), ",".join(["a", "b", "c"]), ",".join(("x", "yy")), ",".join(c for c in "abc"), "".join(map(str, range(5))), "é".join(["日", "本"]))
t(lambda: ",".join(["a", 1])); t(lambda: ",".join(5)); t(lambda: ",".join([b"a"])); t(lambda: ",".join(None))
class L(list):
    def __iter__(self): return iter(["z", "y"])
print(",".join(L(["a", "b"])), ",".join({"k": 1, "j": 2}), ",".join({"q"}), ",".join(iter(["i", "j"])))
class S(str): pass
print(S("a,b").split(","), S("abc").upper(), ",".join([S("x"), S("y")]), S("a-b").replace("-", "+"), "-".join(S("ab")))
# whitespace and unicode edge cases
for ws in ("\u00a0", "\u0085", "\u2028", "\u200b", "\u180e", "\ufeff", "\x1c", "\x1f", "\x0b", "\x0c"):
    x = "a" + ws + "b" + ws
    print(repr(x), x.split(), x.rsplit(), x.strip(), x.isspace(), ws.isspace(), (ws * 3).isspace(), (" " + ws).strip() == "", len(x.splitlines()))
# huge inputs: the search must stay linear
big = "ab" * 100000
print(big.find("ab" * 40 + "b"), big.rfind("ba" * 40 + "a"), big.count("ab" * 40 + "b"), big.replace("ab" * 40 + "b", "x") == big, len(big.split("ab" * 40 + "b")))
big2 = "a" * 200000
print(big2.find("a" * 50 + "b"), big2.count("a" * 40), big2.replace("a" * 1000, "").__len__(), len(big2.split("a" * 77)), big2.rfind("b" + "a" * 50))
txt = "the quick brown fox " * 5000
print(txt.find("fox the"), txt.rfind("quick"), txt.count("o"), txt.count("the q"), len(txt.split()), len(txt.split(" ")), len(txt.replace("quick", "slow")), txt.replace(" ", "")[:30])
print(len(txt.upper()), txt.title()[:30], txt.strip()[:10] == txt[:10], txt.endswith("fox "), txt.startswith("the", 0, 3))
# errors
t(lambda: "abc".find(1)); t(lambda: "abc".find()); t(lambda: "abc".find("a", "b")); t(lambda: "abc".split(1)); t(lambda: "abc".split("")); t(lambda: "abc".rsplit(""))
t(lambda: "abc".replace("a")); t(lambda: "abc".replace(1, "b")); t(lambda: "abc".partition("")); t(lambda: "abc".strip(1)); t(lambda: "abc".startswith(1)); t(lambda: "abc".startswith(("a", 1)))
t(lambda: "abc".center()); t(lambda: "abc".center(5, "ab")); t(lambda: "abc".ljust("x")); t(lambda: "abc".count()); t(lambda: "abc".index("z")); t(lambda: "abc".rindex("z"))
t(lambda: "abc".upper(1)); t(lambda: "abc".split(sep=None, maxsplit=1)); t(lambda: "abc".split(foo=1)); t(lambda: "a b".split(None, 1, 2))
print("abc".startswith(("x", "ab")), "abc".endswith(("x", "bc")), "abc".startswith(()), "abc".startswith("", 3), "abc".startswith("", 4), "abc".endswith("", 0, 0))
