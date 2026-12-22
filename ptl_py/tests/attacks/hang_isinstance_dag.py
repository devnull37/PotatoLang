class _F:  # selects the full engine
    def __del__(self): pass
x = (int,)
for i in range(60): x = (x, x)
isinstance('a', x)
