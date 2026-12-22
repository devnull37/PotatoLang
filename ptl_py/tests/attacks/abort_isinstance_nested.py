class _F:  # selects the full engine
    def __del__(self): pass
x = (int,)
for i in range(60000): x = (x,)
try: isinstance('', x)
except RecursionError: print('RecursionError')
