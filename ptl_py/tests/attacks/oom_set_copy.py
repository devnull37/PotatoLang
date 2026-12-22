class _F:  # selects the full engine
    def __del__(self): pass
s = set(range(300000))
keep = [s.copy() for i in range(1000)]
