class _F:  # selects the full engine
    def __del__(self): pass
a='a'*5_000_000; t=(a+'b',)*1
x=a+'c'
print(x.startswith(t*1_000_000))
