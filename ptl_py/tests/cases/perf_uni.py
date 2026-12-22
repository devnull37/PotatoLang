# long non-ASCII text (character index), byte searches, hex, decode/encode and translate
def show(f, *a):
    try:
        print(ascii(f(*a)))
    except Exception as e:
        print(type(e).__name__, str(e).encode("ascii", "backslashreplace").decode())

base = "Zażółć gęślą jaźń, 日本語 𝔘𝔫𝔦𝔠𝔬𝔡𝔢 text. "
for n in (10, 63, 64, 65, 128, 200, 1000, 5000):
    s = (base * 200)[:n]
    picks = [0, 1, 62, 63, 64, 65, 127, 128, 129, 191, 192, n // 2, n - 2, n - 1]
    print(n, len(s), ascii("".join(s[i] for i in picks if i < n)), ascii(s[-1]), ascii(s[-n]))
    print(ascii(s[60:70]), ascii(s[n - 5:]), ascii(s[::n // 3 or 1]), ascii(s[100:50]))
    print(s.find("text"), s.find("日"), s.rfind("日"), s.rfind("ź"), s.count("ó"), s.find("ź", 70), s.rfind("ź", 0, 80), s.find("zzz"))
    show(s.index, "nothing")
    show(lambda i: s[i], n)
    show(lambda i: s[i], -n - 1)
    t = s + "!"
    t += "?"
    print(ascii(t[n - 1:]), len(t), t.index("?"))

w = ""
for k in range(300):
    w += "é" if k % 3 else "a"
    if k % 50 == 0:
        print(k, len(w), ascii(w[k]), ascii(w[k // 2]), w.rfind("a"), w[-4:].count("é"))

big = "ab, " * 3000
print(len(big.split(", ")), big.count("ab"), big.count("b, a"), len(big.replace("ab", "X")), big.rsplit("ab", 2)[1:])
print(("x" * 70 + "y").count("x" * 33), ("aaaa" * 40).count("a" * 65), ("abab" * 50).split("ab" * 33)[:3])

data = bytes(range(256)) * 3
print(data.find(b"\x00\x01"), data.rfind(b"\x00\x01"), data.count(b"\xfe\xff"), data.count(b"a"), data.find(97), data.rfind(97, 0, 300))
print(data.find(b""), data.rfind(b""), data.count(b""), data.find(b"zzz"), data.index(b"\x10\x11"), b"aaaa".count(b"aa"))
print(data.split(b"\x80\x81")[0][-3:], len(data.split(b"\x80\x81")), data.replace(b"\x00", b"--")[:5], data.partition(b"\x02\x03")[0])
print(data.hex()[:40], data.hex(":")[:23], data.hex("-", 4)[:19], data.hex("-", -4)[:19], b"".hex(), b"\x01".hex(":", 2))
show(bytearray(b"abc").hex, "ab")
show(b"abc".hex, "é")

for t in ["", "00", "0aFf", "  00 11 ", "\t\n0a\x0b0b\x0c", "0", "012", "0 1", "gg", "0g", "00 gg", "é0", "00é", "00 1", " 0", "a b"]:
    show(bytes.fromhex, t)
show(bytearray.fromhex, "de ad be ef")

show(b"hello \xc3\xa9".decode)
show(b"hello \xc3\xa9".decode, "utf-8")
show(b"hello \xc3\xa9".decode, "utf8")
show(b"hello \xc3\xa9".decode, "UTF_8")
show(b"bad \xff byte".decode)
show(b"bad \xff byte".decode, "utf-8", "replace")
show(b"\xe9".decode, "latin-1")
show(b"abc".decode, "ascii")
show(b"abc".decode, "no-such-codec")
show("héllo".encode)
show("héllo".encode, "utf-8")
show("héllo".encode, "utf8")
show("héllo".encode, "ascii")
show("hello".encode, "ascii")
show("héllo".encode, "latin-1")

text = "the quick brown fox é 日 the the"
tables = [{ord("t"): "T", ord("h"): None, ord("e"): 69, ord("é"): "E'", ord("日"): None}, {}, str.maketrans("abc", "xyz", "q"), {ord("o"): ""}]
for tb in tables:
    show(text.translate, tb)
show(text.translate, {ord("t"): 1.5})
show(text.translate, {ord("t"): b"x"})
import collections
show(text.translate, collections.defaultdict(lambda: "*", {ord("t"): "T"}))
class D(dict):
    def __missing__(self, k):
        return chr(k).upper()
show(text.translate, D({ord("q"): "Q"}))
class M:
    def __getitem__(self, k):
        if k == ord("e"):
            raise LookupError
        return k + 1
show(text.translate, M())
show(text.translate, "not a table")

# the final sigma in title, capitalize and swapcase; errors that name their type
for t in ["ΟΔΟΣ ΟΔΟΣ", "ΑΣ", "Σ", "ΣΣ x", "aΣ'b Σ. xΣ̇ yΣ\u0307z", "İΣ İ ǅΣ", "ΑΣΑ ΑΣ1 ΑΣ_", "Ab aΣ\t"]:
    print(repr(t.title()), repr(t.capitalize()), repr(t.swapcase()), repr(t.lower()), repr(t.casefold()))
for text in ["F\tF1é", "g\n \naégg", "é", "0é", "01 é", "😀00"]:
    for kind in (bytes, bytearray):
        try:
            print(kind.fromhex(text))
        except ValueError as e:
            print(e)

class N(int): pass
class T(str): pass
class F(float): pass
for v, spec in [(True, "s"), (N(3), "s"), (T("a"), "d"), (F(1.5), "d"), (1, "s"), (False, "^#.1s"), (2.5, "x")]:
    try:
        print(format(v, spec))
    except (ValueError, TypeError) as e:
        print(type(e).__name__, e)
