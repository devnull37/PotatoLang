class _F:  # selects the full engine
    def __del__(self): pass
import hashlib
h = hashlib.sha256(b'x' * 7_000_000)
keep = [h.copy() for i in range(1000)]
