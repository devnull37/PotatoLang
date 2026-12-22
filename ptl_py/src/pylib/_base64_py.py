"""Base85 and Ascii85 for `base64`."""

_B85 = b'0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz!#$%&()*+-;<=>?@^_`{|}~'
_B85_VALUE = {c: i for i, c in enumerate(_B85)}


def _data(b):
    if isinstance(b, str):
        try:
            return b.encode('ascii')
        except UnicodeEncodeError:
            raise ValueError('string argument should contain only ASCII characters') from None
    return bytes(b)


def _words(data):
    pad = -len(data) % 4
    data += bytes(pad)
    return [int.from_bytes(data[i:i + 4], 'big') for i in range(0, len(data), 4)], pad


def _digits(word, table):
    out = [0] * 5
    for i in range(4, -1, -1):
        word, out[i] = divmod(word, 85)
    return bytes(table[d] for d in out)


def b85encode(b, pad=False):
    words, padding = _words(bytes(b))
    out = b''.join(_digits(w, _B85) for w in words)
    if padding and not pad:
        out = out[:-padding]
    return out


def b85decode(b):
    b = _data(b)
    padding = -len(b) % 5
    b += b'~' * padding
    out = []
    for i in range(0, len(b), 5):
        word = 0
        for j, c in enumerate(b[i:i + 5]):
            if c not in _B85_VALUE:
                raise ValueError('bad base85 character at position %d' % (i + j))
            word = word * 85 + _B85_VALUE[c]
        if word > 0xffffffff:
            raise ValueError('base85 overflow in hunk starting at byte %d' % i)
        out.append(word.to_bytes(4, 'big'))
    out = b''.join(out)
    return out[:-padding] if padding else out


def a85encode(b, *, foldspaces=False, wrapcol=0, pad=False, adobe=False):
    words, padding = _words(bytes(b))
    table = bytes(range(33, 118))
    groups = []
    for w in words:
        if w == 0:
            groups.append(b'z')
        elif foldspaces and w == 0x20202020:
            groups.append(b'y')
        else:
            groups.append(_digits(w, table))
    if padding and not pad:
        if groups[-1] == b'z':
            groups[-1] = b'!!!!!'
        groups[-1] = groups[-1][:-padding]
    out = b''.join(groups)
    if adobe:
        out = b'<~' + out
    if wrapcol:
        width = max(2 if adobe else 1, wrapcol)
        lines = [out[i:i + width] for i in range(0, len(out), width)]
        if adobe and lines and len(lines[-1]) + 2 > width:
            lines.append(b'')
        out = b'\n'.join(lines)
    if adobe:
        out += b'~>'
    return out


def a85decode(b, *, foldspaces=False, adobe=False, ignorechars=b' \t\n\r\x0b'):
    b = _data(b)
    if adobe:
        if not b.endswith(b'~>'):
            raise ValueError("Ascii85 encoded byte sequences must end with b'~>'")
        b = b[2:-2] if b.startswith(b'<~') else b[:-2]
    out = bytearray()
    group = []

    def flush(digits):
        word = 0
        for d in digits:
            word = word * 85 + d
        if word > 0xffffffff:
            raise ValueError('Ascii85 overflow')
        out.extend(word.to_bytes(4, 'big'))

    for c in b:
        if 33 <= c <= 117:
            group.append(c - 33)
            if len(group) == 5:
                flush(group)
                group.clear()
        elif c == ord('z'):
            if group:
                raise ValueError('z inside Ascii85 5-tuple')
            out.extend(bytes(4))
        elif foldspaces and c == ord('y'):
            if group:
                raise ValueError('y inside Ascii85 5-tuple')
            out.extend(b'    ')
        elif c not in ignorechars:
            raise ValueError('Non-Ascii85 digit found: %c' % c)
    if group:
        padding = 5 - len(group)
        flush(group + [84] * padding)
        del out[-padding:]
    return bytes(out)
