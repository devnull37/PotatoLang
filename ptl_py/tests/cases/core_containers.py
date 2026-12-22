a = [3, 1, 2]
b = a
b.append(4); print(a, a is b, a == [3, 1, 2, 4]); a += [5]; print(b); a = a + [6]; print(b, a)
a.sort(); print(a); a.sort(reverse=True); print(a); a.sort(key=lambda x: (x % 2, x)); print(a, sorted(a, key=str), a.index(3), a.count(3))
a.insert(0, 9); a.insert(-1, 8); a.insert(100, 7); print(a, a.pop(), a.pop(0), a); a.remove(8); a.reverse(); a.extend('ab'); a.extend(x for x in (1, 2)); print(a); del a[0]; del a[1:3]; a[1:1] = [10, 11]; a[::2] = [0] * len(a[::2]); print(a); a.clear(); print(a, not a)
m = [[0] * 3 for _ in range(2)]; m[0][1] = 5; n = [[0] * 2] * 2; n[0][0] = 1; print(m, n, [1, 2] * 2, [1, [2, 3]] == [1, [2, 3]])
r = []; r.append(r); print(r); q = {}; q['q'] = q; print(q); t = (1, [2]); t[1].append(3); print(t)
import copy
s = [1, [2, 3], {'a': [4]}]; c = copy.copy(s); d = copy.deepcopy(s); s[1].append(9); s[2]['a'].append(9); print(s, c, d); u = s[:]; print(u[1] is s[1], d[1] is s[1])
x, y = 1, 2; x, y = y, x; print(x, y); (p, q), *rest = (1, 2), 3, 4; print(p, q, rest); first, *mid, last = range(6); print(first, mid, last); *h, = 'ab'; print(h); [i, j] = [1, 2]; print(i, j)
for bad in (lambda: [1, 2][2], lambda: exec('a, b = 1'), lambda: exec('a, b = [1]'), lambda: exec('a, b = [1,2,3]'), lambda: exec('a, *b, c = [1]')):
    try: bad()
    except Exception as e: print(type(e).__name__, e)
d = {'b': 1, 'a': 2}
d['c'] = 3; d.update(z=26, b=0); d.update([('k', 1)]); print(d, len(d), 'a' in d, d.get('x'), d.get('x', 5), d.setdefault('n', []), d.setdefault('a', 9), d.pop('z'), d.pop('zz', None), list(d), list(d.values()), list(d.items()), d.popitem())
print({**d, 'x': 1}, d | {'y': 2}, dict(zip('ab', [1, 2])), dict(a=1, b=2), dict([('a', 1)]), dict.fromkeys('abc', 0), {k: v for k, v in d.items() if v}, sorted(d.items(), key=lambda kv: -kv[1]), max(d, key=d.get), {1: 'a', 1.0: 'b', True: 'c'})
del d['c']; print(d, d == {'a': 2, 'b': 0, 'k': 1}, list(reversed(d)), d.keys() & {'a', 'q'}, d.keys() | {'q'} >= {'a'}, d.items() == dict(d).items(), d.copy() is d); d |= {'w': 5}; print(d)
try:
    for k in d: d[k + 'x'] = 1
except RuntimeError as e: print(e)
try:
    for k in d: del d[k]
except RuntimeError as e: print(e)
s = {3, 1, 2}; s.add(5); s.discard(9); s |= {7}; print(s, len(s), s & {1, 2}, s | {9}, s - {1}, s ^ {1, 100}, s.issubset({1, 2, 3, 5, 7}), s.isdisjoint({8}), {1} < {1, 2}, frozenset([1, 2]) == {1, 2}, s.union([8], [9]), s.copy() is s)
s.update([1, 10]); s.remove(10); s.intersection_update({1, 2, 3}); print(s, sorted(s, reverse=True), {x % 3 for x in range(10)}, {frozenset([1]): 'f'}[frozenset([1])])
print({'a', 'b'} == {'b', 'a'}, set([1, 2, 2, 3]), {(1, 2), (3, 4)} >= {(1, 2)}, set() == frozenset())
t = 1, 2, 3; print(t, t[1:], t + (4,), t * 2, len(t), t.count(1), t.index(3), (1,), (), tuple([1, 2]), t == (1, 2, 3), 2 in t, t[::-1], hash(t) == hash((1, 2, 3)))
print(list(range(10, 0, -3)), range(5)[2], range(10)[2:5], 3 in range(5), len(range(0, 10, 3)), range(3) == range(0, 3), list(reversed(range(4))), range(0), range(1, 10, 2).index(5))
print([x for x in range(10) if x % 2 if x > 3], [(x, y) for x in range(3) for y in 'ab' if x], [[y for y in range(x)] for x in range(3)], sum(x * x for x in range(5)), any(x > 3 for x in range(5)), all([]))
print(list(enumerate('ab', 1)), list(zip([1, 2, 3], 'ab')), list(map(lambda a, b: a + b, [1, 2], [3, 4])), list(filter(None, [0, 1, '', 'a'])), list(reversed([1, 2])), list(iter(lambda it=iter([1, 2, 0]): next(it), 0)))
print([1, 2, 3][-2:], [1, 2, 3][:-1], [0, 1, 2, 3, 4][4:1:-1], [1, 2, 3][slice(None, None, 2)], slice(1, 5, 2).indices(4), 'abcdef'[slice(1, 3)])
x = [1, 2, 3]; x[0], x[2] = x[2], x[0]; print(x); i = 0; i, x[i] = 1, 5; print(i, x); x[len(x):] = [7]; print(x); x *= 2; print(x)
from collections import defaultdict, Counter, deque, OrderedDict, namedtuple, ChainMap
g = defaultdict(list); g['a'].append(1); g['b']; print(g, dict(g), g.get('z'), 'z' in g, g.default_factory); w = defaultdict(int); w['x'] += 5; print(w); nest = defaultdict(lambda: defaultdict(int)); nest['a']['b'] += 1; print(nest['a']['b'], len(nest))
c = Counter('abracadabra'); print(c, c.most_common(2), c['z'], sum(c.values()), c + Counter('aaz'), c - Counter('aaaaaaa'), c & Counter('ab'), c | Counter('zz'), list(Counter(a=2, b=1).elements())); c.update('aa'); c.subtract('b'); print(c.total(), c); print(Counter([1, 1, 2]) == Counter([2, 1, 1]), Counter(), +Counter(a=1, b=-1))
q = deque([1, 2, 3], maxlen=3); q.append(4); q.appendleft(0); print(q, q[0], q[-1], len(q), list(q)); q.rotate(1); print(q); q = deque(); q.extend([1, 2]); q.extendleft([3, 4]); print(q, q.pop(), q.popleft(), q, 1 in q); q.clear()
try: q.pop()
except IndexError as e: print(e)
o = OrderedDict([('a', 1), ('b', 2)]); o.move_to_end('a'); print(o, o.popitem(last=False), list(o)); P = namedtuple('P', 'x y'); p = P(1, y=2); print(p, p.x, p[1], p._replace(x=5), p._asdict(), P._fields, p == (1, 2), P._make([3, 4]), isinstance(p, tuple)); a, b = p; print(a, b, P.__name__)
try: P(1)
except TypeError as e: print(e)
cm = ChainMap({'a': 1}, {'a': 2, 'b': 3}); print(cm['a'], cm['b'], dict(cm), cm)
