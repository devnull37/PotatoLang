# OSError subclasses from an error number, module listings, pprint of dict subclasses,
# NaN identity in containers, text codecs and file encodings.
import math, itertools, operator, functools, os, codecs
from collections import defaultdict, OrderedDict, Counter, deque
from pprint import pprint, pformat

print(len(vars(math)) > 40, "sqrt" in dir(math), "chain" in dir(itertools), "add" in vars(operator), "reduce" in dir(functools))
d = defaultdict(list)
d["a"].append(1)
pprint(d)
pprint({"k": d, "o": OrderedDict(a=1), "c": Counter("aab"), "q": deque([1, 2], 5)})
pprint(defaultdict(int, {f"key_{i}": i * 1000 for i in range(8)}))
print(pformat(defaultdict(None)))

for n in (1, 13, 17, 21, 20, 32, 110, 111, 11, 4, 10, 3, 5, 12, 95, 2):
    e = OSError(n, "m", "f.txt")
    print(n, type(e).__name__, e, e.args, e.filename)
e = FileNotFoundError(2, "gone")
print(e, e.errno, e.strerror, e.filename)
print(OSError("plain"), OSError(), OSError(1, "a", "x", None, "y"))


class Mine(OSError):
    pass


print(type(Mine(2, "m")).__name__, Mine(2, "m", "p"))

x = float("nan")
print(x == x, x in [x], [x] == [x], (x,) == (x,), [1, x].index(x), [x].count(x), {x: 1}[x], x != x, math.nan in (math.nan,))

s = "café € “q” ½"
for enc in ("cp1252", "windows-1252", "utf-8-sig", "UTF8", "utf-16"):
    b = s.encode(enc)
    print(enc, b, b.decode(enc) == s, str(b, enc) == s, bytes(s, enc) == b)
print("é".encode("unicode_escape"), "a\\nb".encode().decode("unicode_escape"), codecs.encode("Hello", "rot13"))
try:
    "x".encode("rot13")
except LookupError as e:
    print(e)
try:
    b"\x81".decode("cp1252")
except UnicodeDecodeError as e:
    print(type(e).__name__)

for enc, text in (("latin-1", "é ñ"), ("cp1252", "€5"), ("utf-8-sig", "né"), ("utf-16", "hi é")):
    with open("fix_enc.txt", "w", encoding=enc) as f:
        f.write(text)
        print(f.encoding)
    with open("fix_enc.txt", "rb") as f:
        print(f.read())
    with open("fix_enc.txt", encoding=enc) as f:
        print(f.read() == text)
    with open("fix_enc.txt", "a", encoding=enc) as f:
        f.write("!")
    with open("fix_enc.txt", encoding=enc) as f:
        print(f.read() == text + "!")
os.remove("fix_enc.txt")
class E(OSError):
    def __init__(self, url, code, msg):
        pass
e = E('u', 'c', 'm')
print(e.args, e.strerror, e.filename)
class F(OSError):
    def __init__(self, path):
        super().__init__(2, "gone", path)
f = F('x')
print(f.args, f.errno, f.strerror, f.filename, f)
class G(Exception):
    def __init__(self, a, b):
        super().__init__(a)
print(G(1, 2).args, G(1, 2))
class H(OSError):
    pass
print(H(2, "m").args, H(2, "m", "p"), type(H(2, "m")).__name__)
class I(FileNotFoundError):
    def __init__(self, msg):
        super().__init__(msg)
print(I("boo"), I("boo").args)
