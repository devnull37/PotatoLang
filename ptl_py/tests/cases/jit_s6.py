# errors that cost no more in compiled code, and texts of attribute errors
import re
def say(f, *a):
    r = None
    for _ in range(80):
        try: r = f(*a)
        except Exception as e: r = type(e).__name__ + ": " + str(e)
    return r
def setx(o): o.x = 1; return o.x
def miss(o): return o.copy()
def miss2(o, k): return o.append(k)
for o in (5, "a", 2.5, None, True, b"b", (1,), [1], {}, {1}, range(2), len, NotImplemented, object(), 1j, slice(1), iter([])): print(say(setx, o))
for o in (5, "a", None, b"b", (1,), [1], {1: 2}, range(2)): print(say(miss, o), say(miss2, o, 1) if type(o) is not list else 0)
