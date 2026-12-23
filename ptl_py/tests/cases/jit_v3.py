# ctx3s
class L:
    def __init__(self, bad): self.bad = bad
    def __eq__(self, o):
        if self.bad: raise OSError("eq")
        return True
def run(n):
    for i in range(n):
        x = L(i == n - 1)
        try:
            raise ValueError("outer")
        except ValueError:
            try:
                x == 2
            except OSError as e:
                print(repr(e.__context__))
run(300)

# m6
N = 260
body = "".join(f"    d[i % {k+3}] = d.get(i % {k+2}, 0) + len(s) + o.v; o.v = i + {k}; s = s[:3] + str(i)\n" for k in range(N))
with open("amod.py", "w") as h:
    h.write("def f0(x): return x + 1\n")
with open("bigmod.py", "w") as h:
    h.write("class O: pass\ndef f0(i):\n    o = O(); o.v = 1; d = {}; s = 'abc'\n" + body + "    return i\n")
many = " = ".join(f"v{i}" for i in range(400))
with open("driver.py", "w") as h:
    h.write(f'''import amod, importlib
imp = importlib.import_module
names = ["amod"] * 300 + ["bigmod"] * 300
def work(i):
    {many} = 0
    m = imp(names[i])
    if i == 300:
        note(m)
    if i < 300:
        return 3
    f = m.f0
    return f(2)
def note(m):
    x = 0
    for _ in (1, 2):
        x += 1; x += 1; x += 1; x += 1; x += 1; x += 1; x += 1; x += 1; x += 1; x += 1; x += 1; x += 1
        x += 1; x += 1; x += 1; x += 1; x += 1; x += 1; x += 1; x += 1; x += 1; x += 1; x += 1; x += 1
        x += 1; x += 1; x += 1; x += 1; x += 1; x += 1; x += 1; x += 1; x += 1; x += 1; x += 1; x += 1
        if _ == 2: break
    m.f0(2); m.f0(3); m.f0(4)
def run(n):
    t = 0
    for i in range(n):
        t += work(i)
    return t
print(run(600))
''')
import sys
sys.path.insert(0, ".")
import driver

# lims
import sys
def down(n):
    return 0 if n == 0 else 1 + down(n - 1)
def lim(k):
    sys.setrecursionlimit(k)
    return down(90)
def run():
    for i in range(300):
        k = 1000 if i < 200 else 70
        try:
            lim(k)
        except RecursionError:
            return "RecursionError at " + str(i)
    return "no error"
print(run())

