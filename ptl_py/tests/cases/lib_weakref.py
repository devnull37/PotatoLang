import weakref


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


class Node:
    def __init__(self, name):
        self.name = name

    def hello(self):
        return 'hello ' + self.name


a, b = Node('a'), Node('b')
r = weakref.ref(a)
print(r() is a, r().name, r == weakref.ref(a), r == weakref.ref(b), hash(r) == hash(a), isinstance(r, weakref.ReferenceType))
q = weakref.proxy(a)
q.extra = 1
print(q.name, a.extra, q.hello())
p(lambda: weakref.ref(5))
p(lambda: weakref.ref('s'))
p(lambda: weakref.ref([1]))
p(lambda: weakref.ref(None))
wm = weakref.WeakMethod(a.hello)
print(wm()())

d = weakref.WeakValueDictionary()
d['a'] = a
d['b'] = b
print(len(d), d['a'] is a, d.get('b').name, d.get('z'), 'a' in d, sorted(d), sorted(d.keys()), [v.name for v in d.values()])
del d['a']
print(len(d), d.pop('b').name, len(d))
p(lambda: d.__setitem__('n', 3))
p(lambda: d['missing'])

k = weakref.WeakKeyDictionary()
k[a] = 1
k[b] = 2
k[a] += 10
print(len(k), k[a], k.get(b), a in k, sorted(x.name for x in k), sorted(k.values()))

s = weakref.WeakSet([a, b])
s.add(a)
print(len(s), a in s, sorted(x.name for x in s))
s.discard(a)
print(len(s), a in s)
p(lambda: s.add(1))

log = []
f = weakref.finalize(a, log.append, 'gone')
print(f.alive, f.peek()[1:][1:])
f()
f()
print(log, f.alive, f.peek(), f.detach())
g = weakref.finalize(b, print, 'never', sep='')
print(g.alive, g.detach()[2], g.alive, g())
h = weakref.finalize(b, print, 'at exit')
print(h.atexit)
p(lambda: weakref.getweakrefcount(Node('z')))

import atexit
atexit._run_exitfuncs()
print(h.alive)
