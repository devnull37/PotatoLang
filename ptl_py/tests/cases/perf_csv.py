import csv, io
def rd(text, **kw):
    try:
        return [list(r) for r in [list(csv.reader(io.StringIO(text, newline=""), **kw))][0]]
    except (csv.Error, ValueError) as e:
        return "Error: %s" % e
def show(text, **kw): print(repr(text)[:70], kw, rd(text, **kw))
show("")
show("\n")
show("\r\n")
show("a,b,c")
show("a,b,c\n")
show("a,b,c\r\n")
show("a,b,c\r")
show("a,,c\n")
show(",\n")
show(",,\n")
show("a,\n")
show(",a\n")
show('"a","b"\n')
show('"a,b",c\n')
show('"a""b",c\n')
show('"a\nb",c\nd,e\n')
show('"a\r\nb",c\r\nd,e\r\n')
show('a,"b\n')
show('a,"b')
show('"a" ,b\n')
show('"a"b,c\n')
show('"a"b,c\n', strict=True)
show('"a" ,b\n', strict=True)
show('a"b,c\n')
show('a,b"c"d\n')
show('""\n')
show('"",""\n')
show('"""",x\n')
show('"a""",x\n')
show('"a""b""c",x\n')
show('"é,ü","日本"\n')
show('é,ü,日本語\n')
show('a;b;c\n', delimiter=';')
show('a\tb\tc\n', delimiter='\t')
show('a§b§c\n', delimiter='§')
show('a,b§c\n', delimiter='§')
show("'a,b',c\n", quotechar="'")
show("a, b, c\n", skipinitialspace=True)
show("a,  b,   \n", skipinitialspace=True)
show('a, "b,c", d\n', skipinitialspace=True)
show('a, "b,c", d\n')
show("   \n", skipinitialspace=True)
show('a\\,b,c\n', escapechar='\\')
show('a\\"b,c\n', escapechar='\\')
show('"a\\"b",c\n', escapechar='\\')
show('"a\\"b",c\n', escapechar='\\', doublequote=False)
show('"a""b",c\n', doublequote=False)
show('a\\\nb,c\n', escapechar='\\')
show('"a\\\nb",c\n', escapechar='\\')
show('a\\', escapechar='\\')
show('a\\é,c\n', escapechar='\\')
show('"a\\é",c\n', escapechar='\\')
show('a,b\\\n', escapechar='\\')
show('a,"b"\\c\n', escapechar='\\')
show('a,"b"c\n', doublequote=False)
show('"a"b\n', doublequote=False, strict=True)
show('a,"b"c,"d"\n', doublequote=False)
show('a,b,c\n', quoting=csv.QUOTE_NONE)
show('"a",b\n', quoting=csv.QUOTE_NONE)
show('a\\,b\n', quoting=csv.QUOTE_NONE, escapechar='\\')
show('1,2.5,x\n', quoting=csv.QUOTE_NONNUMERIC)
show('1,"2.5",x\n', quoting=csv.QUOTE_NONNUMERIC)
show('1,,x\n', quoting=csv.QUOTE_STRINGS)
show('1,,"x"\n', quoting=csv.QUOTE_NOTNULL)
show('1,,"x"\n', quoting=csv.QUOTE_ALL)
show('a\rb\n')
show('a\r\rb\n')
show('a,b\n\n\nc,d\n')
show('a,b\r\n\r\nc,d\r\n')
show('a,b\n,\n"",\n')
show('x' * 200 + ',y\n')
old = csv.field_size_limit(10)
show('abcdefghijkl,b\n')
show('"abcdefghijkl",b\n')
show('abcdefghij,b\n')
show('abcdefghijk,b\n')
csv.field_size_limit(old)
class L(list): pass
print(list(csv.reader(["a,b", "c,d\n", "", "\n", "e"])))
print(list(csv.reader(iter(["a,b\n"]))))
try: list(csv.reader([b"a,b"]))
except csv.Error as e: print("Error", e)
try: list(csv.reader([1]))
except csv.Error as e: print("Error", e)
class S(str): pass
print(list(csv.reader([S("a,b"), S('"c,d"')])))
r = csv.reader(io.StringIO('a,b\n"c\nd",e\nf,g\n', newline=""))
for row in r: print(r.line_num, row)
r = csv.reader(["a,b", '"c', 'd",e', "f"])
for row in r: print(r.line_num, row)
# dict reader
def dr(text, **kw):
    try:
        f = csv.DictReader(io.StringIO(text, newline=""), **kw)
        return [dict(x) for x in f] if False else list(f), f.fieldnames, f.line_num
    except (csv.Error, ValueError) as e:
        return "Error: %s" % e
print(dr("a,b,c\n1,2,3\n4,5,6\n"))
print(dr("a,b,c\n1,2\n4,5,6,7,8\n"))
print(dr("a,b,c\n1,2\n4,5,6,7,8\n", restkey="rest", restval="?"))
print(dr("a,b,c\n\n1,2,3\n\n\n4,5,6\n"))
print(dr("a,a,b\n1,2,3\n"))
print(dr("1,2\n3,4\n", fieldnames=["x", "y"]))
print(dr("1,2\n3,4\n", fieldnames=("x", "y", "z")))
print(dr("1,2,3\n", fieldnames=["x"]))
print(dr(""))
print(dr("a,b\n"))
print(dr("a,b\n", fieldnames=["q"]))
print(dr('a,b\n"x,1","y\n2"\n'))
print(dr("a;b\n1;2\n", delimiter=";"))
print(dr("a,b\n1,2\n", fieldnames=[1, 2.5]))
print(dr("a,b\n1,2\n", fieldnames=[(1, 2), None]))
print(dr("a,b\n1,2\n", fieldnames=iter(["x", "y"])))
d = csv.DictReader(io.StringIO("a,b\n1,2\n3,4\n"))
print(next(d), d.line_num, d.fieldnames)
d.fieldnames = ["p", "q"]
print(next(d), d.line_num)
d = csv.DictReader(["a,b", "1,2"])
print(type(next(d)).__name__)
big = "k,v,w\n" + "".join("%d,x%d,\"y,%d\"\n" % (i, i, i) for i in range(2000))
rows = list(csv.DictReader(io.StringIO(big)))
print(len(rows), rows[0], rows[-1], sum(int(r["k"]) for r in rows))
rows = list(csv.reader(io.StringIO(big)))
print(len(rows), rows[1], rows[-1])
# writer round trip
out = io.StringIO()
w = csv.writer(out)
w.writerows([["a", "b,c", 'd"e', "f\ng", 1, 2.5, None, ""], [], [""], ["é", " "]])
print(repr(out.getvalue()))
print(rd(out.getvalue()))
# iteration protocol and line numbers
r = csv.reader(["a,b", "", "c,d", "e,f"])
print(next(r), r.line_num, next(r), r.line_num)
print([x for x in r], r.line_num)
print(list(r), r.line_num)
r = csv.reader(["1,2", "3,4"])
it = iter(r)
print(next(it), next(r), r.line_num)
for _ in range(2):
    try: next(r)
    except StopIteration: print("stop", r.line_num)
d = csv.DictReader(["a,b", "", "1,2", "", "", "3,4"])
print(d.line_num, next(d), d.line_num, next(d), d.line_num, d.reader.line_num)
d = csv.DictReader(["x,y", "1,2", "3,4", "5"], restval="-")
print(d.fieldnames, d.line_num)
d.restval = "!"
d.restkey = "more"
print(list(d), d.line_num)
d = csv.DictReader(["1,2", "3,4"])
d.fieldnames = ["p", "q"]
print(next(d), d.fieldnames, d.line_num)
d.fieldnames = ["r", "s"]
print(next(d), d.line_num)
d = csv.DictReader(["a,b", "1,2,3,4"], restkey="r")
print(next(d))
lines = iter(["a,b\n", "1,2\n"])
d = csv.DictReader(lines)
print(next(d), next(lines, "end"))
def gen():
    yield "k,v"
    yield "1,2"
    yield '"3'
    yield '4",5'
print(list(csv.DictReader(gen())))
class Lines:
    def __init__(s): s.n = 0
    def __iter__(s): return s
    def __next__(s):
        s.n += 1
        if s.n > 3: raise StopIteration
        return "%d,x\n" % s.n
print(list(csv.reader(Lines())), list(csv.DictReader(Lines())))
class Bad:
    def __iter__(s): return s
    def __next__(s): raise KeyError("boom")
for mk in (csv.reader, csv.DictReader):
    try: list(mk(Bad()))
    except KeyError as e: print("KeyError", e)
r = csv.reader(["a,b", 5, "c,d"])
print(next(r), r.line_num)
try: next(r)
except csv.Error as e: print("Error", e, r.line_num)
print(next(r), r.line_num)
import itertools
print(list(itertools.islice(csv.reader(["a", "b", "c"]), 2)), list(zip(csv.reader(["a", "b"]), csv.reader(["c", "d"]))))
print(dict(csv.reader(["a,1", "b,2"])), sorted(csv.reader(["b", "a"])), [r for r in csv.reader(io.StringIO("x\ny\n"))])
d = csv.DictReader(io.StringIO("a,b\n1,2\n"))
print(d.restkey, d.restval, d.dialect, d.reader.dialect.delimiter)
# many columns: distinct and repeated names
import csv
names = [f"c{i}" for i in range(40)]
for d in csv.DictReader([",".join(names), ",".join(str(i) for i in range(40)), "1,2", ",".join("x" * 1 for _ in range(43))]):
    print(sorted(d.items(), key=str)[:6], len(d), d.get(None))
dup = [f"c{i % 30}" for i in range(40)]
for d in csv.DictReader([",".join(dup), ",".join(str(i) for i in range(40))]):
    print(len(d), d["c0"], d["c9"], d["c29"])

# characters that cannot do two jobs in a dialect
import itertools as _it
for kw in [dict(delimiter="|", quotechar="|"), dict(delimiter=",", escapechar=","), dict(quotechar="\\", escapechar="\\"),
           dict(delimiter="\n"), dict(delimiter="\r"), dict(escapechar="\n"), dict(quotechar="\r"), dict(delimiter=" "),
           dict(delimiter=" ", skipinitialspace=True), dict(escapechar=" "), dict(escapechar=" ", skipinitialspace=True),
           dict(quotechar=" ", skipinitialspace=True), dict(lineterminator=","), dict(lineterminator='"'),
           dict(quoting=True), dict(lineterminator=None), dict(quotechar=None, delimiter='"')]:
    try:
        print(kw, list(csv.reader(['a,"b c"|d'], **kw)))
    except (TypeError, ValueError) as e:
        print(kw, type(e).__name__, e)
