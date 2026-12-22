class _F:  # selects the full engine
    def __del__(self): pass
import re
re.sub('(a+)', '\\1' * 100_000, 'a' * 1_000_000)
