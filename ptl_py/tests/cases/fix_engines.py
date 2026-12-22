# programs the two engines must agree on: values changed inside a statement, number formats
results = []
def compute(x):
    results.append(('in', x))
    return x * 2
results.append(('final', compute(3)))
print(results)
g = [1]
def grow():
    g.append(2)
    return 0
g.insert(0, grow())
g.extend([grow()])
print(g, g[grow()], g.count(grow()))
queue = [1, 2, 3]
def expand(n):
    if n < 10: queue.append(n * 5)
    return n
print([expand(n) for n in queue])
d = {'a': 1}
def put():
    d['b'] = 2
    return 'b'
print(d.get(put(), 0))
def more():
    if len(g) < 20: grow()
    return True
def walk():
    return [x for x in g if more()]
print(walk())
a = [1]
for x in [a, [5]][0]:
    a.append(x + 1)
    if len(a) > 5: break
print(a)
total = 1
def bump():
    global total
    total = 5
    return 1
print(total + bump(), total)
print(9007199254740993 / 9007199254740995, 9223372036854775807 / 3, -9007199254740993 / 7)
x = 100.0
print(f'{x:.3}|{x:.4}|{1.0:.3}|{0.0:.2}|{123456.0:.6}|{3.14:.1}|{1e16:.17}')
print(f'{1234567.891:#}|{1e10:#,}|{65:5c}|{float("inf"):%}|{float("-inf"):.1f}')
print(f'{x:010.2f}|{x:+.1f}|{x:,.2f}|{1234567:,}|{x:.0%}|{"ab":>5}|{"abcdef":.3}|{255:x}|{255:08b}|{x:g}|{x:e}')
print(round(9223372036854775807, -1), round(1.7976931348623157e308, -300), round(1234.5, -2), round(2.675, 2), round(2.5))
for bad in (lambda: f"{'abc':-5}|", lambda: round(1.7976931348623157e308, -308), lambda: 'abc'.startswith((1,)), lambda: str(1, 2), lambda: round()):
    try: print(bad())
    except Exception as e: print(type(e).__name__, e)
class Base:
    "Base doc."
class Child(Base): pass
print(Base.__doc__, Child.__doc__, Child().__doc__, Base().__doc__)
import json, re
print(json.dumps('\x7f'), json.dumps('\x7f', ensure_ascii=False) == '"\x7f"')
print(re.search('(a)(x)?', 'ba').regs)
n = 2
def next_n():
    global n
    n = n + 1
    return 1
n -= (5 - next_n()) + next_n()
print(n)
def local(v=2):
    v += (v := 10) + 1
    w = 3
    def z():
        nonlocal w
        w = 100
        return 1
    w += z()
    w *= z() + 1
    return v, w
print(local())
text = 'a'
for i in range(5): text += str(len(text))
print(text)
