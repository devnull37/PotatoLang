class I:
    def __index__(self): l.clear(); return 2
l = [1, 2, 3]
l[I()] = 5
