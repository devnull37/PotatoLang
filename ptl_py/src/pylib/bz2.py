"""The bzip2 format: a full decoder and a simple encoder."""
import binascii
import heapq
import io
import re
from _compression import CompressedFile, open_file

__all__ = ['BZ2File', 'BZ2Compressor', 'BZ2Decompressor', 'open', 'compress', 'decompress']

_BLOCK, _END = 0x314159265359, 0x177245385090
_REVERSED = bytes([int(format(i, '08b')[::-1], 2) for i in range(256)])
_RUNS = re.compile(rb'(.)\1{3,}', re.DOTALL)
_PACKED = re.compile(rb'(.)\1{3}(.)', re.DOTALL)


def _crc(data):
    """CRC-32 with the bits in the other order."""
    return int(format(binascii.crc32(data.translate(_REVERSED)), '032b')[::-1], 2)


class _Short(Exception):
    pass


def _bad():
    raise OSError('Invalid data stream')


class _Bits:
    def __init__(self, data, position):
        self.data = data
        self.pos = position >> 3
        self.acc = self.n = 0
        if position & 7:
            self.read(position & 7)

    def read(self, k):
        while self.n < k:
            if self.pos >= len(self.data):
                raise _Short
            self.acc = self.acc << 8 | self.data[self.pos]
            self.pos += 1
            self.n += 8
        self.n -= k
        value = self.acc >> self.n
        self.acc &= (1 << self.n) - 1
        return value

    def position(self):
        return self.pos * 8 - self.n


def _decoding_table(lengths):
    low, high = min(lengths), max(lengths)
    symbols = [s for n in range(low, high + 1) for s in range(len(lengths)) if lengths[s] == n]
    limit, base = [0] * (high + 1), [0] * (high + 1)
    code = index = 0
    for n in range(low, high + 1):
        count = lengths.count(n)
        limit[n] = code + count - 1
        base[n] = code - index
        code = (code + count) << 1
        index += count
    return low, high, limit, base, symbols


def _block(bits, size):
    """Decode one block; the magic number has been read."""
    read = bits.read
    crc = read(32)
    if read(1):
        _bad()
    origin = read(24)
    ranges = read(16)
    used = []
    for i in range(16):
        if ranges & 0x8000 >> i:
            here = read(16)
            used += [i * 16 + j for j in range(16) if here & 0x8000 >> j]
    groups = read(3)
    count = read(15)
    if not used or not 2 <= groups <= 6 or not count:
        _bad()
    order = list(range(groups))
    selectors = []
    for _ in range(count):
        j = 0
        while read(1):
            j += 1
            if j >= groups:
                _bad()
        order.insert(0, order.pop(j))
        selectors.append(order[0])
    alphabet = len(used) + 2
    tables = []
    for _ in range(groups):
        length = read(5)
        lengths = []
        for _ in range(alphabet):
            while True:
                if not 1 <= length <= 20:
                    _bad()
                if not read(1):
                    break
                length += -1 if read(1) else 1
            lengths.append(length)
        tables.append(_decoding_table(lengths))
    end = alphabet - 1
    recent = list(used)
    column = bytearray()
    run, weight, left, group = 0, 1, 0, -1
    while True:
        if not left:
            group += 1
            if group >= count:
                _bad()
            low, high, limit, base, symbols = tables[selectors[group]]
            left = 50
        left -= 1
        n = low
        code = read(n)
        while code > limit[n]:
            n += 1
            if n > high:
                _bad()
            code = code << 1 | read(1)
        symbol = symbols[code - base[n]]
        if symbol <= 1:
            run += weight << symbol
            weight <<= 1
            if run > size:
                _bad()
            continue
        if run:
            column += bytes([recent[0]]) * run
            run, weight = 0, 1
        if symbol == end:
            break
        value = recent.pop(symbol - 1)
        recent.insert(0, value)
        column.append(value)
        if len(column) > size:
            _bad()
    total = len(column)
    if origin >= total or total > size:
        _bad()
    column = bytes(column)
    start, running = [0] * 256, 0
    for value in used:
        start[value] = running
        running += column.count(value)
    links = [0] * total
    for i, value in enumerate(column):
        links[start[value]] = i
        start[value] += 1
    text = bytearray(total)
    at = links[origin]
    for i in range(total):
        text[i] = column[at]
        at = links[at]
    out = _PACKED.sub(lambda m: m.group(1) * (4 + m.group(2)[0]), bytes(text))
    if _crc(out) != crc:
        _bad()
    return out, crc


class BZ2Decompressor:
    def __init__(self):
        self.eof = False
        self.unused_data = b''
        self.needs_input = True
        self._input = bytearray()
        self._output = bytearray()
        self._position = 0
        self._size = 0
        self._combined = 0
        self._ended = False

    def _step(self):
        """Take one header, block or trailer from the input."""
        data = self._input
        if not self._size:
            head = bytes(data[:4])
            if head[:3] != b'BZh'[:len(head)] or len(head) == 4 and not 49 <= head[3] <= 57:
                _bad()
            if len(head) < 4:
                raise _Short
            self._size = (head[3] - 48) * 100000
            self._position = 32
        bits = _Bits(data, self._position)
        magic = bits.read(48)
        if magic == _BLOCK:
            out, crc = _block(bits, self._size)
            self._combined = ((self._combined << 1 | self._combined >> 31) ^ crc) & 0xffffffff
            self._output += out
            self._position = bits.position()
        elif magic == _END:
            if bits.read(32) != self._combined:
                _bad()
            self._ended = True
            self.unused_data = bytes(data[(bits.position() + 7) // 8:])
            self._input = bytearray()
        else:
            _bad()

    def decompress(self, data, max_length=-1):
        if self.eof:
            raise EOFError('End of stream already reached')
        self._input += data
        try:
            while not self._ended and (max_length < 0 or len(self._output) < max_length):
                self._step()
        except _Short:
            pass
        n = len(self._output) if max_length < 0 else min(max_length, len(self._output))
        out = bytes(self._output[:n])
        del self._output[:n]
        self.eof = self._ended and not self._output
        self.needs_input = not self._ended and not self._output
        return out


def _squeeze_run(found):
    byte = found.group(1)
    full, rest = divmod(len(found.group()), 255)
    tail = byte * 4 + bytes([rest - 4]) if rest >= 4 else byte * rest
    return (byte * 4 + b'\xfb') * full + tail


def _rotation_order(text):
    """Start positions of all rotations of `text` in sorted order (prefix doubling)."""
    n = len(text)
    k = 16
    around = text * (k // n + 2)
    keys = [around[i:i + k] for i in range(n)]
    order = sorted(range(n), key=keys.__getitem__)
    while True:
        rank = [0] * n
        r = 0
        previous = keys[order[0]]
        for i in order:
            key = keys[i]
            if key != previous:
                r += 1
                previous = key
            rank[i] = r
        if r == n - 1 or k >= n:
            return order
        keys = [rank[i] * n + rank[(i + k) % n] for i in range(n)]
        order.sort(key=keys.__getitem__)
        k *= 2


def _code_lengths(counts):
    weights = [c or 1 for c in counts]
    while True:
        depth = [0] * len(weights)
        heap = [(w, i, [i]) for i, w in enumerate(weights)]
        heapq.heapify(heap)
        serial = len(heap)
        while len(heap) > 1:
            a, b = heapq.heappop(heap), heapq.heappop(heap)
            members = a[2] + b[2]
            for s in members:
                depth[s] += 1
            heapq.heappush(heap, (a[0] + b[0], serial, members))
            serial += 1
        if max(depth) <= 17:
            return depth
        weights = [1 + w // 2 for w in weights]


class _Writer:
    def __init__(self):
        self.out = bytearray()
        self.acc = self.n = 0

    def put(self, value, k):
        self.acc = self.acc << k | value
        self.n += k
        while self.n >= 8:
            self.n -= 8
            self.out.append(self.acc >> self.n & 255)
        self.acc &= (1 << self.n) - 1


def _write_block(writer, data):
    crc = _crc(data)
    text = _RUNS.sub(_squeeze_run, data)
    order = _rotation_order(text)
    column = bytes([text[i - 1] for i in order])
    used = sorted(set(column))
    recent = list(used)
    symbols = []
    zeros = 0

    def flush(n):
        n += 1
        while n > 1:
            symbols.append(n & 1)
            n >>= 1

    for byte in column:
        j = recent.index(byte)
        if not j:
            zeros += 1
            continue
        if zeros:
            flush(zeros)
            zeros = 0
        recent.insert(0, recent.pop(j))
        symbols.append(j + 1)
    if zeros:
        flush(zeros)
    alphabet = len(used) + 2
    symbols.append(alphabet - 1)
    counts = [0] * alphabet
    for s in symbols:
        counts[s] += 1
    lengths = _code_lengths(counts)
    codes = [0] * alphabet
    code = 0
    for n in range(min(lengths), max(lengths) + 1):
        for s in range(alphabet):
            if lengths[s] == n:
                codes[s] = code
                code += 1
        code <<= 1
    put = writer.put
    put(_BLOCK, 48)
    put(crc, 32)
    put(0, 1)
    put(order.index(0), 24)
    rows = sorted({b >> 4 for b in used})
    put(sum(0x8000 >> i for i in rows), 16)
    for i in rows:
        put(sum(0x8000 >> (b & 15) for b in used if b >> 4 == i), 16)
    selectors = (len(symbols) + 49) // 50
    put(2, 3)
    put(selectors, 15)
    put(0, selectors)
    for _ in range(2):
        current = lengths[0]
        put(current, 5)
        for n in lengths:
            while current < n:
                put(2, 2)
                current += 1
            while current > n:
                put(3, 2)
                current -= 1
            put(0, 1)
    for s in symbols:
        put(codes[s], lengths[s])
    return crc


def compress(data, compresslevel=9):
    if not 1 <= compresslevel <= 9:
        raise ValueError('compresslevel must be between 1 and 9')
    data = bytes(memoryview(data))
    writer = _Writer()
    writer.out += b'BZh%d' % compresslevel
    combined = 0
    for i in range(0, len(data), 80000):
        crc = _write_block(writer, data[i:i + 80000])
        combined = ((combined << 1 | combined >> 31) ^ crc) & 0xffffffff
    writer.put(_END, 48)
    writer.put(combined, 32)
    writer.put(0, -writer.n % 8)
    return bytes(writer.out)


class BZ2Compressor:
    def __init__(self, compresslevel=9):
        if not 1 <= compresslevel <= 9:
            raise ValueError('compresslevel must be between 1 and 9')
        self._level = compresslevel
        self._parts = []

    def compress(self, data):
        if self._parts is None:
            raise ValueError('Compressor has been flushed')
        self._parts.append(bytes(memoryview(data)))
        return b''

    def flush(self):
        if self._parts is None:
            raise ValueError('Repeated call to flush()')
        data, self._parts = b''.join(self._parts), None
        return compress(data, self._level)


def decompress(data):
    """Decompress one or more concatenated streams."""
    data = bytes(memoryview(data))
    parts = []
    while data:
        engine = BZ2Decompressor()
        try:
            out = engine.decompress(data)
        except OSError:
            if parts:
                break
            raise
        if not engine.eof:
            raise ValueError('Compressed data ended before the end-of-stream marker was reached')
        parts.append(out)
        data = engine.unused_data
    return b''.join(parts)


class BZ2File(CompressedFile):
    def __init__(self, filename, mode='r', *, compresslevel=9):
        if not 1 <= compresslevel <= 9:
            raise ValueError('compresslevel must be between 1 and 9')
        CompressedFile.__init__(self, filename, mode, lambda data: compress(data, compresslevel), decompress)


def open(filename, mode='rb', compresslevel=9, encoding=None, errors=None, newline=None):
    return open_file(lambda m: BZ2File(filename, m, compresslevel=compresslevel), mode, encoding, errors, newline)
