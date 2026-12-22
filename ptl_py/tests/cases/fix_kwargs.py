# Native functions and methods take their parameters by keyword where CPython does,
# and a wrong keyword raises TypeError instead of failing inside the engine.
import bisect, copy, itertools, json, io, math, re, collections

def show(label, f):
    try:
        print(label, repr(f()))
    except Exception as e:
        print(label, type(e).__name__)

show("round", lambda: (round(number=2.675, ndigits=2), round(number=7)))
show("pow", lambda: (pow(base=2, exp=10), pow(2, exp=5, mod=7)))
show("enumerate", lambda: list(enumerate(iterable="ab", start=1)))
show("from_bytes", lambda: (int.from_bytes(bytes=b"\x01\x02"), int.from_bytes(b"\xff", byteorder="little", signed=True)))
show("to_bytes", lambda: ((5).to_bytes(), (1000).to_bytes(length=4, byteorder="little"), (-1).to_bytes(2, signed=True)))
show("split", lambda: ("a b c".split(maxsplit=1), "a,b,c".rsplit(sep=",", maxsplit=1)))
show("splitlines", lambda: "a\nb".splitlines(keepends=True))
show("expandtabs", lambda: "a\tb".expandtabs(tabsize=4))
show("encode", lambda: ("é".encode(errors="ignore", encoding="ascii"), b"\xc3\xa9".decode(encoding="utf-8")))
show("replace", lambda: "aaa".replace("a", "b", count=2))
show("sort", lambda: (lambda x: (x.sort(key=lambda v: -v), x)[1])([1, 3, 2]))
show("bisect", lambda: (bisect.bisect_left(a=[1, 2, 3], x=2), bisect.bisect(a=[1, 2, 3], x=2, hi=1)))
show("isclose", lambda: math.isclose(a=1.0, b=1.0 + 1e-12))
show("combinations", lambda: list(itertools.combinations(iterable="abc", r=2)))
show("permutations", lambda: list(itertools.permutations(iterable="ab")))
show("accumulate", lambda: list(itertools.accumulate(iterable=[1, 2, 3], initial=10)))
show("repeat", lambda: list(itertools.repeat(object="x", times=3)))
show("compress", lambda: list(itertools.compress(data="abc", selectors=[1, 0, 1])))
show("deepcopy", lambda: copy.deepcopy(x=[1, [2]]))
show("compile", lambda: re.compile(pattern="a+", flags=re.I).findall("AAa b a"))
show("json.dumps", lambda: json.dumps(obj={"a": 1}))
show("json.loads", lambda: json.loads(s="[1, 2]"))
buf = io.StringIO()
json.dump(obj=[1, 2], fp=buf)
show("json.dump", buf.getvalue)
show("json.load", lambda: json.load(fp=io.StringIO("{\"k\": 3}")))
d = collections.OrderedDict(a=1, b=2, c=3)
d.move_to_end(key="a")
show("move_to_end", lambda: list(d))
show("popitem", lambda: d.popitem(last=False))
show("groups", lambda: re.match(r"(a)(b)?", "a").groups(default="-"))
show("groupdict", lambda: re.match(r"(?P<x>a)(?P<y>b)?", "a").groupdict(default=0))

# wrong calls
show("sum(start)", lambda: sum(start=1))
show("int(base)", lambda: int(base=2))
show("open()", lambda: open(mode="r"))
show("zfill", lambda: "1".zfill(width=3))
show("upper", lambda: "a".upper(x=1))
show("append", lambda: [].append(object=1))
show("issubset", lambda: {1}.issubset(other={1}))
show("startswith", lambda: b"ab".startswith(prefix=b"a"))
show("deque.count", lambda: collections.deque().count(value=1))
show("split twice", lambda: "a".split(",", sep=","))
show("maketrans", lambda: str.maketrans())
show("fromhex", lambda: bytes.fromhex())
show("hash.update", lambda: __import__("hashlib").sha256().update())
show("getter", lambda: property().getter(fget=None))
show("json.load()", lambda: json.load())
show("json.dump()", lambda: json.dump(1))
show("import", lambda: __import__())

# keywords in place of required arguments must raise, on every kind of object
import functools
for name, f in (("getattribute", functools.partial(int).__getattribute__), ("delattr", functools.lru_cache(len).__delattr__), ("getitem", list[int].__getitem__),
                ("classmethod get", classmethod(len).__get__), ("static delattr", staticmethod(len).__delattr__), ("upper", "a".upper), ("append", [].append), ("count", (1,).count)):
    for kw in ({}, {"a": 1}, {"obj": 1, "x": 2}):
        try:
            f(**kw)
            print(name, kw, "no error")
        except TypeError:
            print(name, kw, "TypeError")

# too many arguments are refused; the valid forms still work
import operator
from collections import deque
d, ba, r = deque([1, 2, 3]), bytearray(b"ab"), range(5)
for bad in (lambda: d.copy(1), lambda: ba.copy(1), lambda: d.pop(0), lambda: d.count(1, 2), lambda: r.count(1, 2), lambda: r.index(1, 2), lambda: [].count(1, 2),
            lambda: operator.concat(1, 2), lambda: bytes(1, 2), lambda: bytearray(1, "ascii"), lambda: b"%s" % "x"):
    try:
        bad()
        print("accepted")
    except TypeError:
        print("TypeError")
print(d.copy(), d.pop(), ba.copy(), r.count(1), r.index(2), [1, 1].count(1), {1: 2}.copy(), {1}.copy(), [3].copy(), operator.concat([1], [2]), operator.concat("a", "b"), bytes("a", "ascii"), bytearray(3), bytes([65]))
print([1, 2, 1].index(1, 1), "aaa".count("a", 1), b"aaa".count(b"a", 0, 2), (1, 2).index(2))
