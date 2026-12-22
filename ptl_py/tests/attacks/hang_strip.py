class _F:  # selects the full engine
    def __del__(self): pass
s = 'a' * 5_000_000
s.strip(''.join(chr(i) for i in range(1000, 60000) if not 0xd800 <= i < 0xe000) + 'a')
