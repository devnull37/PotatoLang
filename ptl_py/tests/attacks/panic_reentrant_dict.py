class K:
    def __hash__(self): return 1
    def __eq__(self, o): d.clear(); return True
d = {K(): 1}
d[K()] = 2
