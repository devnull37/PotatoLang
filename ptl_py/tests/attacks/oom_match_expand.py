class _F:  # selects the full engine
    def __del__(self): pass
import re
re.match('(a+)', 'a' * 1_000_000).expand('\\1' * 100_000)
