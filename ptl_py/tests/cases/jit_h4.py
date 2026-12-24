import itertools, collections
mix = [1, 2.5, "a", None, True, 10**20, "b", 3, -1.5, False]
def poly(n):
    out = []; d = {}; s = set()
    for r in range(n):
        for x in mix:
            t = (x, r)
            out.append(x)
            d[x] = r
            s.add(x)
            if x is None: out.append("none")
            if x is not None and x == 3: out.append([x])
            if x in d: out.append(1)
            if x: out.append((x,))
            y = d[x]
            out.append(f"{x}|{x!r}|{str(x)}")
            u = [x, y]; w = {x: y}; z = {x, y}
            out.append(u); out.append(len(w) + len(z))
    return out, d, s
a, b, c = poly(40)
print(len(a), a[-30:], b, len(c))
nums = [1, 2.0, 3, 4.5, 10**19, True]
def arith(n):
    t = 0; k = 0
    for r in range(n):
        for x in nums:
            for y in nums:
                if x < y: k += 1
                if x == y: k += 2
                if x >= y: k += 3
                t = x * y + x - y
                if y != 0: k += (x / y) > 1
    return t, k
print(arith(60))
def errs(n):
    k = []
    for r in range(n):
        for x in (1, "a", None, 2.0):
            try: k.append(x + 1)
            except TypeError as e: k.append(str(e))
            try: k.append(x < 1)
            except TypeError as e: k.append(str(e))
    return k[-8:], len(k)
print(errs(50))
def iters(n):
    r = 0; o = []
    for q in range(n):
        for a, b, c in zip([1, 2, 3], (4, 5, 6), range(9)): r += a * b + c
        for i, (a, b) in enumerate(zip("abc", "xyz")): o.append(a + b * i)
        for a, b in itertools.combinations(range(5), 2): r += a * b
        for a, b in itertools.product([1, 2], repeat=2): r += a - b
        for a, b in itertools.pairwise([1, 5, 9]): r += b - a
        for a, b in itertools.permutations("abc", 2): o.append(a + b)
        for x in itertools.chain([1, 2], (3,), "ab", {7}): o.append(x)
        for x in reversed([1, 2, 3]): r = r * 2 % 1000003 + x
        for x in {5, 6}: r += x
        for x in collections.deque([1, 2, 3]): r += x
        for x in b"abc": r += x
        for x in bytearray(b"xyz"): r += x
        for i, x in enumerate(bytearray(b"xyz")): r += x * i
        for x in itertools.islice(itertools.count(3, 2), 2, 9, 3): r += x
        for x in itertools.count(q):
            if x > q + 3: break
            r += x
        for a, b in itertools.zip_longest([1, 2, 3], [4], fillvalue=0): r += a * b
        for x in itertools.repeat(4, 3): r += x
        c = itertools.cycle("ab"); o.append(next(c) + next(c) + next(c))
    return r, o[-40:], len(o)
print(iters(80))
def bad(n):
    msgs = []
    for q in range(n):
        d = {1: 2, 3: 4}; s = {1, 2}; dq = collections.deque([1, 2])
        for what in (d, s, dq):
            try:
                for x in what:
                    if what is d: d[x + 10] = 1
                    elif what is s: s.add(x + 10)
                    else: dq.append(3)
            except RuntimeError as e: msgs.append(str(e))
        z = iter([1, 2, 3, 4]); w = iter([1])
        for a, b in zip(z, w): pass
        msgs.append(next(z))
        try:
            for a, b in zip([1, 2], [1], strict=True): msgs.append(a)
        except ValueError as e: msgs.append(str(e))
    return msgs[-8:], len(msgs)
print(bad(60))
class L:
    def __init__(s, v): s.v = v
    def __eq__(s, o): return isinstance(o, L) and s.v == o.v
    def __lt__(s, o): return s.v < (o.v if isinstance(o, L) else o)
    def __hash__(s): return hash(s.v)
    def __bool__(s): return s.v > 2
    def __add__(s, o): return s.v + (o.v if isinstance(o, L) else o)
def objs(n):
    k = 0; xs = [1, L(2), 3.0, L(5)]; seen = {}
    for q in range(n):
        for x in xs:
            seen[x] = q
            if x: k += 1
            if x < 4: k += 1
            if x == 3: k += 1
            if x in seen: k += 1
            k += x + 1
    return k, len(seen)
print(objs(90))
