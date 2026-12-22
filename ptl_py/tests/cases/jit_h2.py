def a(rows):
    out = []; x = y = -1; w = 0
    for r in rows:
        for x in r: w += x
        out.append(x)
    return out[-5:], w
def b(rows):
    out = []; x = y = 0; w = 0
    for r in rows:
        for x, y in r: w += x * y
        out.append((x, y)); 
        x += 1
        for x, y in r[:0]: pass
        out.append(x)
    return out[-6:], w
def c(rows):
    out = []; x = 0.5
    for r in rows:
        x = x + 1
        for x in r: pass
        for q in iter(r): x += q
        out.append(x)
    return out[-5:]
def d(ds):
    k = v = None; out = []
    for t in ds:
        for k, v in t.items(): pass
        out.append((k, v)); k = 5
        for k in t: pass
        for i, k in enumerate(()): pass
        out.append(k)
    return out[-5:]
print(a([[i, i + 1] if i % 3 else [] for i in range(900)]))
print(b([[(i, i + 1)] * (i % 3) for i in range(900)]))
print(c([[i, i + 1] if i % 3 else [] for i in range(900)]))
print(d([{i: i + 1} if i % 3 else {} for i in range(900)]))
