# one-character pieces and list(str)
import csv
def show(x):
    print(ascii(x))

for s in ["", "a", "abc", "a,b,c", ",,a,,", "a b  c ", " x ", "é,日,a", "日 é  x", "ab,c"]:
    show(list(s))
    show(tuple(s))
    show(sorted(s))
    show(sorted(set(s)))
    show(s.split(","))
    show(s.rsplit(","))
    show(s.split())
    show(s.rsplit())
    show(s.split(None, 1))
    show(s.rsplit(None, 1))
    show(s.split(",", 1))
    show(s.rsplit(",", 1))
    show("".join(s))
    show([x + x for x in s])
x = "a,b,c".split(",")
show((x[0] == "a", x[0] is "a", list("ab")[0] is "a"))
a, b = "xy"
show((a, b))
show(list(csv.reader(["a,b,c", "1,,22", '"q",r'])))
