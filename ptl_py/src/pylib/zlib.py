"""DEFLATE: compression with fixed Huffman codes or stored blocks, full decompression."""
import binascii
from itertools import accumulate

DEFLATED = 8
DEF_BUF_SIZE = 16384
DEF_MEM_LEVEL = 8
MAX_WBITS = 15
Z_NO_COMPRESSION = 0
Z_BEST_SPEED = 1
Z_BEST_COMPRESSION = 9
Z_DEFAULT_COMPRESSION = -1
Z_FILTERED = 1
Z_HUFFMAN_ONLY = 2
Z_RLE = 3
Z_FIXED = 4
Z_DEFAULT_STRATEGY = 0
Z_NO_FLUSH = 0
Z_PARTIAL_FLUSH = 1
Z_SYNC_FLUSH = 2
Z_FULL_FLUSH = 3
Z_FINISH = 4
Z_BLOCK = 5
Z_TREES = 6
ZLIB_VERSION = ZLIB_RUNTIME_VERSION = '1.3.1'


class error(Exception):
    pass


error.__module__ = 'zlib'


def _bytes(data):
    if isinstance(data, str):
        raise TypeError("a bytes-like object is required, not 'str'")
    return data if type(data) is bytes else bytes(memoryview(data))


def crc32(data, value=0):
    return binascii.crc32(_bytes(data), value)


def adler32(data, value=1):
    data = _bytes(data)
    a, b = value & 0xffff, (value >> 16) & 0xffff
    for i in range(0, len(data), 4096):
        chunk = data[i:i + 4096]
        b = (b + a * len(chunk) + sum(accumulate(chunk))) % 65521
        a = (a + sum(chunk)) % 65521
    return b << 16 | a


_LBASE = (3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227,
          258)
_LEXTRA = (0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0)
_DBASE = (1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097,
          6145, 8193, 12289, 16385, 24577)
_DEXTRA = (0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13)
_ORDER = (16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15)
_cache = {}


def _reverse(code, length):
    out = 0
    for _ in range(length):
        out = out << 1 | code & 1
        code >>= 1
    return out


def _encoder():
    """(literal bits, literal lengths, match table) for the fixed codes."""
    found = _cache.get('encoder')
    if found is None:
        lit = []
        for s in range(288):
            if s < 144:
                lit.append((_reverse(0x30 + s, 8), 8))
            elif s < 256:
                lit.append((_reverse(0x190 + s - 144, 9), 9))
            elif s < 280:
                lit.append((_reverse(s - 256, 7), 7))
            else:
                lit.append((_reverse(0xc0 + s - 280, 8), 8))
        lengths = [None] * 259
        for i, base in enumerate(_LBASE):
            code, size = lit[257 + i]
            for extra in range(1 << _LEXTRA[i]):
                if base + extra <= 258:
                    lengths[base + extra] = (code | extra << size, size + _LEXTRA[i])
        lengths[258] = lit[285]
        found = _cache['encoder'] = lit, lengths
    return found


def _distance(d):
    lo, hi = 0, 29
    while lo < hi:
        mid = (lo + hi + 1) // 2
        if _DBASE[mid] <= d:
            lo = mid
        else:
            hi = mid - 1
    return _reverse(lo, 5) | (d - _DBASE[lo]) << 5, 5 + _DEXTRA[lo]


class _Writer:
    def __init__(self):
        self.out = bytearray()
        self.bits = 0
        self.count = 0

    def write(self, value, size):
        self.bits |= value << self.count
        self.count += size
        while self.count >= 8:
            self.out.append(self.bits & 255)
            self.bits >>= 8
            self.count -= 8

    def align(self):
        if self.count:
            self.write(0, 8 - self.count)


def _stored(w, data, final):
    n = len(data)
    start = 0
    while True:
        chunk = data[start:start + 65535]
        start += len(chunk)
        last = start >= n
        w.write(1 if final and last else 0, 3)
        w.align()
        w.out += len(chunk).to_bytes(2, 'little')
        w.out += (len(chunk) ^ 0xffff).to_bytes(2, 'little')
        w.out += chunk
        if last:
            return


def _tokens(data, level):
    """Literals (ints) and matches ((length, distance))."""
    chain = (4, 4, 8, 16, 16, 32, 32, 64, 96, 128)[level]
    lazy = level >= 4
    n = len(data)
    head = {}
    out = []

    def longest(i):
        key = data[i:i + 3]
        seen = head.get(key)
        if seen is None:
            head[key] = [i]
            return 0, 0
        best, where = 0, 0
        limit = n - i if n - i < 258 else 258
        tried = 0
        for j in reversed(seen):
            # like zlib, which uses 0 to mean "no match", never refer to the first byte
            if not j or i - j > 32768 or tried >= chain:
                break
            tried += 1
            if best and data[j + best] != data[i + best]:
                continue
            k = 3
            while k + 32 <= limit and data[j + k:j + k + 32] == data[i + k:i + k + 32]:
                k += 32
            while k < limit and data[j + k] == data[i + k]:
                k += 1
            if k > best:
                best, where = k, i - j
                if k >= limit:
                    break
        seen.append(i)
        if len(seen) > 256:
            del seen[:128]
        if best == 3 and where > 4096:
            return 0, 0
        return best, where

    i = 0
    pending = None
    while i < n:
        if i + 2 >= n:
            length = dist = 0
        else:
            length, dist = pending if pending is not None else longest(i)
        pending = None
        if length < 3:
            out.append(data[i])
            i += 1
            continue
        first = i + 1
        if lazy and length < 258 and i + 3 < n:
            pending = longest(i + 1)
            if pending[0] > length:
                out.append(data[i])
                i += 1
                continue
            pending = None
            first = i + 2
        out.append((length, dist))
        end = i + length
        for k in range(first, end if end < n - 2 else n - 2):
            seen = head.get(data[k:k + 3])
            if seen is None:
                head[data[k:k + 3]] = [k]
            else:
                seen.append(k)
                if len(seen) > 256:
                    del seen[:128]
        i = end
    return out


def _block(w, data, level, final):
    if level == 0:
        if data or final:
            _stored(w, data, final)
        return
    lit, lengths = _encoder()
    tokens = _tokens(data, level)
    cost = 10
    for t in tokens:
        if t.__class__ is int:
            cost += 8 if t < 144 else 9
        else:
            cost += lengths[t[0]][1] + _distance(t[1])[1]
    if cost // 8 > len(data) + 5 * (len(data) // 65535 + 1):
        _stored(w, data, final)
        return
    w.write(3 if final else 2, 3)
    for t in tokens:
        if t.__class__ is int:
            w.write(*lit[t])
        else:
            w.write(*lengths[t[0]])
            w.write(*_distance(t[1]))
    w.write(*lit[256])


def _check_level(level):
    if level == -1:
        return 6
    if not 0 <= level <= 9:
        raise error('Bad compression level')
    return level


def _header(level, wbits):
    """(header bytes, kind) for compression."""
    if 25 <= wbits <= 31:
        xfl = 2 if level == 9 else 4 if level < 2 else 0
        return b'\x1f\x8b\x08\x00\x00\x00\x00\x00' + bytes([xfl, 3]), 'gzip'
    if -15 <= wbits <= -8:
        return b'', 'raw'
    if 8 <= wbits <= 15:
        cmf = 8 | (max(wbits, 9) - 8) << 4
        flg = (0 if level < 2 else 1 if level < 6 else 2 if level == 6 else 3) << 6
        flg += 31 - (cmf << 8 | flg) % 31
        return bytes([cmf, flg]), 'zlib'
    raise ValueError('Invalid initialization option')


class _Compress:
    def __init__(self, level, wbits):
        self._level = _check_level(level)
        self._head, self._kind = _header(self._level, wbits)
        self._writer = _Writer()
        self._pending = []
        self._check = 1 if self._kind == 'zlib' else 0
        self._size = 0
        self._done = False

    def compress(self, data):
        if self._done:
            raise error('Error -2 while compressing data: inconsistent stream state')
        data = _bytes(data)
        self._pending.append(data)
        self._size += len(data)
        if self._kind == 'zlib':
            self._check = adler32(data, self._check)
        elif self._kind == 'gzip':
            self._check = binascii.crc32(data, self._check)
        return b''

    def flush(self, mode=Z_FINISH):
        if mode == Z_NO_FLUSH:
            return b''
        if self._done:
            raise error('Error -2 while flushing: inconsistent stream state')
        data = b''.join(self._pending)
        self._pending = []
        w = self._writer
        if mode == Z_FINISH:
            _block(w, data, self._level, True)
            w.align()
            if self._kind == 'zlib':
                w.out += self._check.to_bytes(4, 'big')
            elif self._kind == 'gzip':
                w.out += self._check.to_bytes(4, 'little')
                w.out += (self._size & 0xffffffff).to_bytes(4, 'little')
            self._done = True
        else:
            if data:
                _block(w, data, self._level, False)
            _stored(w, b'', False)
        out = self._head + bytes(w.out)
        self._head = b''
        w.out = bytearray()
        return out


def compress(data, /, level=-1, wbits=MAX_WBITS):
    c = _Compress(level, wbits)
    c.compress(data)
    return c.flush()


def compressobj(level=-1, method=DEFLATED, wbits=MAX_WBITS, memLevel=DEF_MEM_LEVEL, strategy=Z_DEFAULT_STRATEGY,
                zdict=None):
    if zdict is not None:
        raise NotImplementedError('preset dictionaries are not supported')
    return _Compress(level, wbits)


class _Short(Exception):
    pass


def _table(sizes):
    """(lookup by the next `width` bits, width); entries are symbol << 4 | length."""
    width = max(sizes)
    if not width:
        return [None], 0
    count = [0] * (width + 1)
    for s in sizes:
        count[s] += 1
    count[0] = 0
    code = 0
    following = [0] * (width + 1)
    left = 1
    for length in range(1, width + 1):
        code = (code + count[length - 1]) << 1
        following[length] = code
        left = (left << 1) - count[length]
        if left < 0:
            raise error('Error -3 while decompressing data: invalid code lengths set')
    table = [None] * (1 << width)
    for symbol, length in enumerate(sizes):
        if length:
            code = _reverse(following[length], length)
            following[length] += 1
            step = 1 << length
            table[code::step] = [symbol << 4 | length] * len(range(code, 1 << width, step))
    return table, width


def _fail(message):
    raise error('Error -3 while decompressing data: ' + message)


def _inflate(data, pos, limit=1 << 28):
    """(output, position after the last block)."""
    out = bytearray()
    bits = 0
    have = 0
    end = len(data)

    def take(n):
        nonlocal bits, have, pos
        while have < n:
            if pos >= end:
                raise _Short()
            bits |= data[pos] << have
            have += 8
            pos += 1
        value = bits & (1 << n) - 1
        bits >>= n
        have -= n
        return value

    def symbol(table, width):
        nonlocal bits, have, pos
        while have < width and pos < end:
            bits |= data[pos] << have
            have += 8
            pos += 1
        entry = table[bits & (1 << width) - 1]
        if entry is None:
            if have < width:
                raise _Short()
            _fail('invalid code')
        length = entry & 15
        if length > have:
            raise _Short()
        bits >>= length
        have -= length
        return entry >> 4

    final = 0
    while not final:
        final = take(1)
        kind = take(2)
        if kind == 0:
            take(have & 7)
            size = take(16)
            if take(16) != size ^ 0xffff:
                _fail('invalid stored block lengths')
            while size and have:
                out.append(take(8))
                size -= 1
            if pos + size > end:
                raise _Short()
            out += data[pos:pos + size]
            pos += size
            continue
        if kind == 1:
            tables = _cache.get('fixed')
            if tables is None:
                tables = _cache['fixed'] = (_table([8] * 144 + [9] * 112 + [7] * 24 + [8] * 8), _table([5] * 32))
            (lit, lw), (dist, dw) = tables
        elif kind == 2:
            nlit = take(5) + 257
            ndist = take(5) + 1
            ncode = take(4) + 4
            if nlit > 286 or ndist > 30:
                _fail('too many length or distance symbols')
            sizes = [0] * 19
            for i in range(ncode):
                sizes[_ORDER[i]] = take(3)
            meta, mw = _table(sizes)
            sizes = []
            while len(sizes) < nlit + ndist:
                s = symbol(meta, mw)
                if s < 16:
                    sizes.append(s)
                    continue
                if s == 16:
                    if not sizes:
                        _fail('invalid bit length repeat')
                    sizes += [sizes[-1]] * (3 + take(2))
                else:
                    sizes += [0] * (3 + take(3) if s == 17 else 11 + take(7))
            if len(sizes) > nlit + ndist:
                _fail('invalid bit length repeat')
            if not sizes[256]:
                _fail('invalid code -- missing end-of-block')
            lit, lw = _table(sizes[:nlit])
            dist, dw = _table(sizes[nlit:])
        else:
            _fail('invalid block type')
        while True:
            if have < 32 and pos < end:
                chunk = data[pos:pos + 3]
                bits |= int.from_bytes(chunk, 'little') << have
                have += 8 * len(chunk)
                pos += len(chunk)
            s = symbol(lit, lw)
            if s < 256:
                out.append(s)
            elif s == 256:
                break
            else:
                s -= 257
                if s >= 29:
                    _fail('invalid literal/length code')
                length = _LBASE[s] + (take(_LEXTRA[s]) if _LEXTRA[s] else 0)
                d = symbol(dist, dw)
                if d >= 30:
                    _fail('invalid distance code')
                back = _DBASE[d] + (take(_DEXTRA[d]) if _DEXTRA[d] else 0)
                start = len(out) - back
                if start < 0:
                    _fail('invalid distance too far back')
                if back >= length:
                    out += out[start:start + length]
                else:
                    piece = out[start:]
                    out += (piece * (length // back + 1))[:length]
                if len(out) > limit:
                    raise MemoryError('decompressed data is too large')
    return out, pos - have // 8


def _unwrap(data, wbits):
    """Decompress one stream: (output, bytes used)."""
    gz = 24 <= wbits <= 31
    if 40 <= wbits <= 47:
        if len(data) < 2:
            raise _Short()
        gz = data[:2] == b'\x1f\x8b'
    if -15 <= wbits <= -8:
        out, pos = _inflate(data, 0)
        return bytes(out), pos
    if gz:
        if len(data) < 10:
            raise _Short()
        if data[:2] != b'\x1f\x8b':
            _fail('incorrect header check')
        if data[2] != 8:
            _fail('unknown compression method')
        flags = data[3]
        pos = 10
        if flags & 4:
            pos += 2 + int.from_bytes(data[pos:pos + 2], 'little')
        for bit in (8, 16):
            if flags & bit:
                pos = data.find(b'\0', pos) + 1
                if not pos:
                    raise _Short()
        if flags & 2:
            pos += 2
        out, pos = _inflate(data, pos)
        out = bytes(out)
        if len(data) < pos + 8:
            raise _Short()
        if int.from_bytes(data[pos:pos + 4], 'little') != binascii.crc32(out):
            _fail('incorrect data check')
        if int.from_bytes(data[pos + 4:pos + 8], 'little') != len(out) & 0xffffffff:
            _fail('incorrect length check')
        return out, pos + 8
    if len(data) < 2:
        raise _Short()
    if (data[0] << 8 | data[1]) % 31:
        _fail('incorrect header check')
    if data[0] & 15 != 8:
        _fail('unknown compression method')
    window = (data[0] >> 4) + 8
    if window > 15 or (wbits % 16 and window > wbits % 16):
        _fail('invalid window size')
    if data[1] & 32:
        raise error('Error 2 while decompressing data')
    out, pos = _inflate(data, 2)
    out = bytes(out)
    if len(data) < pos + 4:
        raise _Short()
    if int.from_bytes(data[pos:pos + 4], 'big') != adler32(out):
        _fail('incorrect data check')
    return out, pos + 4


def decompress(data, /, wbits=MAX_WBITS, bufsize=DEF_BUF_SIZE):
    try:
        return _unwrap(_bytes(data), wbits)[0]
    except _Short:
        raise error('Error -5 while decompressing data: incomplete or truncated stream') from None


class _Decompress:
    def __init__(self, wbits):
        self._wbits = wbits
        self._input = bytearray()
        self._output = b''
        self.eof = False
        self.unused_data = b''
        self.unconsumed_tail = b''

    def decompress(self, data, max_length=0):
        if max_length < 0:
            raise ValueError('max_length must be non-negative')
        data = _bytes(data)
        if self.eof:
            self.unused_data += data
        else:
            self._input += data
            try:
                out, used = _unwrap(bytes(self._input), self._wbits)
            except _Short:
                pass
            else:
                self.eof = True
                self.unused_data = bytes(self._input[used:])
                self._output = out
                self._input = bytearray()
        out, self._output = self._output, b''
        if max_length and len(out) > max_length:
            out, self._output = out[:max_length], out[max_length:]
        return out

    def flush(self, length=DEF_BUF_SIZE):
        out, self._output = self._output, b''
        return out


def decompressobj(wbits=MAX_WBITS, zdict=None):
    return _Decompress(wbits)
