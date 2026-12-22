class _F:  # selects the full engine
    def __del__(self): pass
x = slice(1); y = slice(1)
for i in range(60000): x = slice(x, 1, 2); y = slice(y, 1, 2)
try: x == y
except RecursionError: print('RecursionError')
