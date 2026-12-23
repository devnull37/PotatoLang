# names of a module that its `globals()` dict has seen
def err(): return 1


g = globals()
try:
    raise ValueError(1)
except ValueError as err:
    pass
try: print(err)
except NameError as z: print(z)
print('err' in globals())
a = 1
globals()
del a
try: print(a)
except NameError as z: print(z)
g['b'] = 2
print(b)
g.update(c=3); g.setdefault('d', 4); g |= {'e': 5}
print(c, d, e)
print(g.pop('c'), g.popitem()[0])
for n in ('c', 'e'):
    try: print(eval(n))
    except NameError as z: print(z)
del g['d']
try: print(d)
except NameError as z: print(z)
len = lambda x: 'mine'
print(len([]))
del globals()['len']
print(len([]))
ns = {'x': 1}
exec('def f(): return x\ndel x', ns)
try: ns['f']()
except NameError as z: print(z)
ns['x'] = 5
print(ns['f']())
exec('try: 1 / 0\nexcept ZeroDivisionError as x: pass', ns)
print('x' in ns)
try: ns['f']()
except NameError as z: print(z)
h = ns['f']
ns.clear()
try: h()
except NameError as z: print(z)


def loop(n):
    r = []
    for i in range(n):
        exec(f'k = {i}', globals())
        r.append(k)
        if i % 3 == 0:
            del globals()['k']
            try: k
            except NameError as z: r.append(str(z))
    return r[-6:]


print(loop(300))
globals().clear()
try: loop
except NameError as z: print(z)
