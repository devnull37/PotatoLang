class _F:  # selects the full engine
    def __del__(self): pass
a='a'*5_000_000; l=[a+'b',a+'a']*200_000
l.sort(); print(len(l))
