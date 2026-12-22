class _F:  # selects the full engine
    def __del__(self): pass
from collections import deque
d = deque([0] * 1_000_000)
keep = [d.copy() for i in range(1000)]
