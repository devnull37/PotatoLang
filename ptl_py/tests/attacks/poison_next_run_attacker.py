class D:
    def __init__(self, i): self.b = [self] * 100; self.p = str(i) * 1000
    def __del__(self): pass
for i in range(5000): D(i)
