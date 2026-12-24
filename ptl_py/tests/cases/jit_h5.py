import itertools, random, collections
def m(n):
    d = {}; o = []; r = random.Random(3); g = r.getrandbits; t = 0
    for i in range(n):
        d.setdefault(i % 7, []).append(i)
        d.setdefault("k", {})[i % 3] = i
        x = [3, 1, 2]; x.insert(1, i); x.sort(); x.reverse(); o.append(x.pop(0)); o.append(x.index(1)); o.append(x.count(2))
        for v in reversed(x): t += v
        for v in reversed("abc"): o.append(v)
        for j, v in enumerate(x, 5): t += j * v
        o.append("-".join(["a", "b", str(i)])); o.append(",".join(("x", "y")))
        o.append("{} {:>4}".format(i, "z"))
        t += r.random() > 0.5; t += g(5); t += r.getrandbits(3)
        o.append((i, 1) == (i, 1)); o.append((1, 2, "a") < (1, 2, "b")); o.append([1, 2] != [1, 3]); o.append(b"a" == b"a"); o.append(b"a" < b"b")
        if "ell" in "hello": t += 1
        if "zz" not in "hello": t += 1
        t += int("ff", 16) + int("12")
        o.append(d.pop("nope", None)); o.append(d.pop(i % 7)[-1])
        for a in itertools.chain([1, 2], range(3), "q"): o.append(a)
        for a, b in itertools.combinations([1, 2, 3], 2): t += a * b
        for a in itertools.accumulate([1, 2, 3]): t += a
        o.append(list(zip([1, 2], "ab")))
        y = []; y.append(y) if i == 5 else y.append(i); o.append(len(y))
        for a in map(str, [1, 2]): o.append(a)
        for a in itertools.islice(itertools.count(1), 3): t += a
    return t, len(o), o[-60:], sorted(map(str, d))
print(m(150))
def err(n):
    o = []
    for i in range(n):
        for f in (lambda: (1, "a") < (1, 2), lambda: [].pop(), lambda: [1].index(5), lambda: {}.pop(3), lambda: "a".join([1]), lambda: 1 in "abc", lambda: [3, "a"].sort(), lambda: int("zz", 10), lambda: reversed(5)):
            try: o.append(f())
            except Exception as e: o.append((type(e).__name__, str(e)))
    return o[-9:]
print(err(60))
class K:
    def __init__(s, v): s.v = v
    def __eq__(s, o): cnt[0] += 1; return s.v == o.v
    def __lt__(s, o): cnt[0] += 1; return s.v < o.v
    def __hash__(s): return hash(s.v)
cnt = [0]
def user(n):
    t = 0
    for i in range(n):
        x = [K(3), K(1)]; x.sort(); t += x[0].v; t += x.index(K(3)); t += x.count(K(1))
        d = {}; d.setdefault(K(1), []).append(i); t += len(d.pop(K(1)))
        t += (K(1), 2) == (K(1), 2); t += (K(1), 2) < (K(2), 2)
        t += sum(a.v for a in itertools.chain(x, (K(9),)))
    return t, cnt
print(user(120))
