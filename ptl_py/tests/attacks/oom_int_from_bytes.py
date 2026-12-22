class _F:  # selects the full engine
    def __del__(self): pass
b = b'a' * 20_000_000
keep = [int.from_bytes(b, 'big') for i in range(1000)]
