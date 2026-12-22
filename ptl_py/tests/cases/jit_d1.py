from collections import OrderedDict, Counter
d = {i: str(i) for i in range(3000)}
t = 0
while d:
    k, v = d.popitem(); t += k + len(v)
print(t, d)
for i in range(50): d[i] = i
for i in range(50, 30, -1): d.pop(i, None)
print(d.popitem(), len(d)); d["z"] = 1; print(d.popitem(), d.popitem(), list(d)[-3:])
o = OrderedDict((i, i) for i in range(300))
for i in range(0, 300, 2): o.move_to_end(i)
for i in range(1, 300, 90): o.move_to_end(i, last=False)
print(list(o)[:6], list(o)[-3:], o.popitem(), o.popitem(last=False), len(o))
try: o.move_to_end("no")
except KeyError as e: print(repr(e))
while o: o.popitem(last=len(o) % 2 == 0)
try: o.popitem()
except KeyError as e: print(repr(e))
class L(OrderedDict):
    def __getitem__(self, k): v = super().__getitem__(k); self.move_to_end(k); return v
    def __setitem__(self, k, v):
        super().__setitem__(k, v)
        if len(self) > 20: del self[next(iter(self))]
l = L()
for i in range(500): l[i % 37] = i; l[max(0, i % 37 - 3)] if max(0, i % 37 - 3) in l else None
print(list(l.items())[:4], len(l))
