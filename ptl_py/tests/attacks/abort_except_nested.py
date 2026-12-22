class _F:  # selects the full engine
    def __del__(self): pass
x = (ValueError,)
for i in range(400000): x = (x,)
try:
    try: raise KeyError
    except x: pass
except Exception as e: print(type(e).__name__)
