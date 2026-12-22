class _F:  # selects the full engine
    def __del__(self): pass
import io
f = io.BytesIO(); p = 0
for i in range(1000):
    p += 60_000_000
    f.seek(p); f.write(b'x')
