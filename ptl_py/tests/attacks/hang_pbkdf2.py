class _F:  # selects the full engine
    def __del__(self): pass
import hashlib
hashlib.pbkdf2_hmac('sha256', b'p', b's' * 8_000_000, 1, 1_000_000)
