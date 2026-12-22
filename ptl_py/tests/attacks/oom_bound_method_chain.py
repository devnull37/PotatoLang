class _F:  # selects the full engine
    def __del__(self): pass
import types
def f(*a): return 1
x = f
for i in range(60000): x = types.MethodType(x, 1)
x()
