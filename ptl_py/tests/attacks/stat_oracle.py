class _F:  # selects the full engine
    def __del__(self): pass
import os
for p in ('/etc/passwd', '/etc/shadow', '/root/.ssh', '/nonexistent'):
    print(p, os._stat('print', p))   # expected: R222
