class _F:  # selects the full engine
    def __del__(self): pass
import types
x = lambda *a: 1
for i in range(5000): x = types.MethodType(x, 1)
x(); print('done')
