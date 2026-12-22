class _F:  # selects the full engine
    def __del__(self): pass
x = (ValueError,)
for i in range(60): x = (x, x)
try: 1 / 0
except x: pass
