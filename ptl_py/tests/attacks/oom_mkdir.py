class _F:  # selects the full engine
    def __del__(self): pass
import os
os._mkdir('a/' * 200_000)
