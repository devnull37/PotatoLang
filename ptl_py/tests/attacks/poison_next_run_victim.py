class F:
    def __del__(self): pass
def f(): F()
for i in range(20000): f()
