# the readers behave as CPython's for a `for` loop, for `iter` and for subclasses
import csv, io
data = "A,B\n1,2\n\n3,4,5\n6\n"
class Lower(csv.DictReader):
    @property
    def fieldnames(self):
        return [n.lower() for n in super().fieldnames]
print(list(Lower(io.StringIO(data))))
class Mine(Lower):
    pass
print(list(Mine(io.StringIO("C,D\n5,6\n7,8\n"))))
it = csv.DictReader(io.StringIO("a\n1\n2\n"))
if iter(it) is it:
    it = list(it)
print([r["a"] for r in it], [r["a"] for r in it])
class Up(csv.DictReader):
    def __next__(self):
        row = super().__next__()
        return {k: v for k, v in row.items() if k == "A"}
print([r for r in Up(io.StringIO(data))])
d = csv.DictReader(io.StringIO(data), restkey="more", restval="-")
print(iter(d) is d, d.line_num, next(d), d.line_num, d.fieldnames, list(d), d.line_num)
r = csv.reader(io.StringIO(data))
print(iter(r) is r, r.line_num, next(r), r.line_num, list(r), r.line_num)
e = csv.DictReader(io.StringIO(""))
print(list(e), e.fieldnames, e.line_num)
e = csv.DictReader(io.StringIO("a,b\n"), fieldnames=None)
print(e.fieldnames, list(e), e.line_num)
e = csv.DictReader(io.StringIO("1,2\n"), fieldnames=["p", "q"])
e.fieldnames = ["r", "s"]
print(list(e))
bad = csv.DictReader(io.StringIO('a,b\n"x"y,2\n3,4\n'), strict=True)
for i in range(4):
    try:
        print(next(bad))
    except csv.Error as ex:
        print("error", ex)
    except StopIteration:
        print("stop")
