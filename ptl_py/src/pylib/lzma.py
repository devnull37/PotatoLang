"""The xz and lzma formats: a full LZMA/LZMA2 decoder; the encoder stores without searching for matches."""
import binascii
import hashlib
import io
from _compression import CompressedFile, open_file

__all__ = ['CHECK_NONE', 'CHECK_CRC32', 'CHECK_CRC64', 'CHECK_SHA256', 'CHECK_ID_MAX', 'CHECK_UNKNOWN', 'FILTER_LZMA1',
           'FILTER_LZMA2', 'FILTER_DELTA', 'FILTER_X86', 'FILTER_IA64', 'FILTER_ARM', 'FILTER_ARMTHUMB', 'FILTER_POWERPC',
           'FILTER_SPARC', 'FORMAT_AUTO', 'FORMAT_XZ', 'FORMAT_ALONE', 'FORMAT_RAW', 'MF_HC3', 'MF_HC4', 'MF_BT2', 'MF_BT3',
           'MF_BT4', 'MODE_FAST', 'MODE_NORMAL', 'PRESET_DEFAULT', 'PRESET_EXTREME', 'LZMACompressor', 'LZMADecompressor',
           'LZMAFile', 'LZMAError', 'open', 'compress', 'decompress', 'is_check_supported']

CHECK_NONE, CHECK_CRC32, CHECK_CRC64, CHECK_SHA256, CHECK_ID_MAX, CHECK_UNKNOWN = 0, 1, 4, 10, 15, 16
FILTER_LZMA1, FILTER_LZMA2, FILTER_DELTA = 0x4000000000000001, 0x21, 3
FILTER_X86, FILTER_POWERPC, FILTER_IA64, FILTER_ARM, FILTER_ARMTHUMB, FILTER_SPARC = 4, 5, 6, 7, 8, 9
FORMAT_AUTO, FORMAT_XZ, FORMAT_ALONE, FORMAT_RAW = 0, 1, 2, 3
MF_HC3, MF_HC4, MF_BT2, MF_BT3, MF_BT4 = 3, 4, 18, 19, 20
MODE_FAST, MODE_NORMAL = 1, 2
PRESET_DEFAULT, PRESET_EXTREME = 6, 1 << 31

_MAGIC = b'\xfd7zXZ\x00'
_CHECK_SIZES = (0, 4, 4, 4, 8, 8, 8, 16, 16, 16, 32, 32, 32, 64, 64, 64)


class LZMAError(Exception):
    pass


class _Short(Exception):
    pass


def _corrupt():
    raise LZMAError('Corrupt input data')


def is_check_supported(check):
    return check in (CHECK_NONE, CHECK_CRC32, CHECK_CRC64, CHECK_SHA256)


_crc64_table = []


def _crc64(data):
    if not _crc64_table:
        for i in range(256):
            for _ in range(8):
                i = i >> 1 ^ 0xc96c5795d7870f42 if i & 1 else i >> 1
            _crc64_table.append(i)
    table = _crc64_table
    crc = 0xffffffffffffffff
    for byte in data:
        crc = table[(crc ^ byte) & 255] ^ crc >> 8
    return crc ^ 0xffffffffffffffff


def _crc32(data):
    return binascii.crc32(data).to_bytes(4, 'little')


def _checksum(check, data):
    if check == CHECK_CRC32:
        return _crc32(data)
    if check == CHECK_CRC64:
        return _crc64(data).to_bytes(8, 'little')
    if check == CHECK_SHA256:
        return hashlib.sha256(data).digest()
    return b''


class _Lengths:
    def __init__(self):
        self.choice = [1024, 1024]
        self.low = [[1024] * 8 for _ in range(16)]
        self.mid = [[1024] * 8 for _ in range(16)]
        self.high = [1024] * 256


class _Model:
    """The probabilities and history of an LZMA coder."""

    def __init__(self, lc, lp, pb):
        self.lc, self.lp, self.pb = lc, lp, pb
        self.reset()

    def reset(self):
        self.literal = [1024] * (0x300 << self.lc + self.lp)
        self.match = [1024] * 192
        self.rep = [1024] * 12
        self.rep0 = [1024] * 12
        self.rep1 = [1024] * 12
        self.rep2 = [1024] * 12
        self.rep0_long = [1024] * 192
        self.slot = [[1024] * 64 for _ in range(4)]
        self.special = [1024] * 115
        self.align = [1024] * 16
        self.length = _Lengths()
        self.rep_length = _Lengths()
        self.state = 0
        self.reps = (0, 0, 0, 0)


def _properties(byte):
    if byte >= 225:
        _corrupt()
    pb, rest = divmod(byte, 45)
    lp, lc = divmod(rest, 9)
    return lc, lp, pb


class _Range:
    def __init__(self, data, pos, end):
        if pos + 5 > end:
            raise _Short
        if data[pos]:
            _corrupt()
        self.data, self.pos, self.end = data, pos + 5, end
        self.code = int.from_bytes(data[pos + 1:pos + 5], 'big')
        self.range = 0xffffffff

    def normalize(self):
        if self.range < 0x1000000:
            if self.pos >= self.end:
                raise _Short
            self.range <<= 8
            self.code = (self.code << 8 | self.data[self.pos]) & 0xffffffff
            self.pos += 1

    def bit(self, probs, i):
        p = probs[i]
        bound = (self.range >> 11) * p
        if self.code < bound:
            self.range = bound
            probs[i] = p + (2048 - p >> 5)
            bit = 0
        else:
            self.range -= bound
            self.code -= bound
            probs[i] = p - (p >> 5)
            bit = 1
        if self.range < 0x1000000:
            self.normalize()
        return bit

    def direct(self, count):
        value = 0
        for _ in range(count):
            self.range >>= 1
            bit = 0
            if self.code >= self.range:
                self.code -= self.range
                bit = 1
            value = value << 1 | bit
            if self.range < 0x1000000:
                self.normalize()
        return value

    def tree(self, probs, bits):
        m = 1
        for _ in range(bits):
            m = m << 1 | self.bit(probs, m)
        return m - (1 << bits)

    def reverse(self, probs, offset, bits):
        m, value = 1, 0
        for i in range(bits):
            b = self.bit(probs, offset + m)
            m = m << 1 | b
            value |= b << i
        return value

    def length(self, coder, pos_state):
        if not self.bit(coder.choice, 0):
            return self.tree(coder.low[pos_state], 3)
        if not self.bit(coder.choice, 1):
            return 8 + self.tree(coder.mid[pos_state], 3)
        return 16 + self.tree(coder.high, 8)


def _decode(rc, model, out, start, limit, dictionary):
    """Append to `out` until `limit` bytes (None: the end marker) since the last dictionary reset at `start`."""
    lc, pb_mask, lp_mask = model.lc, (1 << model.pb) - 1, (1 << model.lp) - 1
    state = model.state
    rep0, rep1, rep2, rep3 = model.reps
    bit = rc.bit
    while limit is None or len(out) < limit:
        position = len(out) - start
        pos_state = position & pb_mask
        if not bit(model.match, state << 4 | pos_state):
            previous = out[-1] if position else 0
            base = 0x300 * (((position & lp_mask) << lc) + (previous >> 8 - lc))
            probs = model.literal
            symbol = 1
            if state >= 7:
                if rep0 >= position:
                    _corrupt()
                like = out[-rep0 - 1]
                while symbol < 0x100:
                    expected = like >> 7 & 1
                    like <<= 1
                    b = bit(probs, base + ((1 + expected) << 8) + symbol)
                    symbol = symbol << 1 | b
                    if expected != b:
                        break
            while symbol < 0x100:
                symbol = symbol << 1 | bit(probs, base + symbol)
            out.append(symbol - 0x100)
            state = 0 if state < 4 else state - 3 if state < 10 else state - 6
            continue
        if bit(model.rep, state):
            if not position:
                _corrupt()
            if not bit(model.rep0, state):
                if not bit(model.rep0_long, state << 4 | pos_state):
                    state = 9 if state < 7 else 11
                    out.append(out[-rep0 - 1])
                    continue
            else:
                if not bit(model.rep1, state):
                    distance = rep1
                else:
                    if not bit(model.rep2, state):
                        distance = rep2
                    else:
                        distance, rep3 = rep3, rep2
                    rep2 = rep1
                rep1, rep0 = rep0, distance
            length = rc.length(model.rep_length, pos_state)
            state = 8 if state < 7 else 11
        else:
            rep3, rep2, rep1 = rep2, rep1, rep0
            length = rc.length(model.length, pos_state)
            state = 7 if state < 7 else 10
            slot = rc.tree(model.slot[min(length, 3)], 6)
            if slot < 4:
                rep0 = slot
            else:
                direct = (slot >> 1) - 1
                rep0 = (2 | slot & 1) << direct
                if slot < 14:
                    rep0 += rc.reverse(model.special, rep0 - slot - 1, direct)
                else:
                    rep0 += rc.direct(direct - 4) << 4
                    rep0 += rc.reverse(model.align, 0, 4)
                    if rep0 == 0xffffffff:
                        if limit is not None:
                            _corrupt()
                        break
        length += 2
        if rep0 >= position or rep0 >= dictionary:
            _corrupt()
        if limit is not None and len(out) + length > limit:
            _corrupt()
        source = len(out) - rep0 - 1
        if length <= rep0 + 1:
            out += out[source:source + length]
        else:
            piece = out[source:]
            out += (piece * (length // len(piece) + 1))[:length]
    model.state = state
    model.reps = (rep0, rep1, rep2, rep3)


def _lzma2(data, pos, out, dictionary):
    """Decode LZMA2 chunks from `pos` into `out`; returns the position after the end byte."""
    model = None
    start = len(out)
    need_reset = True
    while True:
        if pos >= len(data):
            raise _Short
        control = data[pos]
        pos += 1
        if not control:
            return pos
        if control < 3:
            if control == 1:
                start = len(out)
                need_reset = False
            elif need_reset:
                _corrupt()
            if pos + 2 > len(data):
                raise _Short
            size = (data[pos] << 8 | data[pos + 1]) + 1
            pos += 2
            if pos + size > len(data):
                raise _Short
            out += data[pos:pos + size]
            pos += size
            continue
        if control < 0x80:
            _corrupt()
        mode = control >> 5 & 3
        if mode == 3:
            start = len(out)
            need_reset = False
        elif need_reset:
            _corrupt()
        if pos + 4 > len(data):
            raise _Short
        unpacked = ((control & 31) << 16) + (data[pos] << 8 | data[pos + 1]) + 1
        packed = (data[pos + 2] << 8 | data[pos + 3]) + 1
        pos += 4
        if mode >= 2:
            if pos >= len(data):
                raise _Short
            lc, lp, pb = _properties(data[pos])
            pos += 1
            if lc + lp > 4:
                _corrupt()
            model = _Model(lc, lp, pb)
        elif model is None:
            _corrupt()
        elif mode == 1:
            model.reset()
        if pos + packed > len(data):
            raise _Short
        rc = _Range(data, pos, pos + packed)
        try:
            _decode(rc, model, out, start, len(out) + unpacked, dictionary)
        except _Short:
            _corrupt()
        pos += packed


def _number(data, pos):
    value = shift = 0
    while True:
        if pos >= len(data):
            raise _Short
        byte = data[pos]
        pos += 1
        value |= (byte & 0x7f) << shift
        if not byte & 0x80:
            return value, pos
        shift += 7
        if shift > 56:
            _corrupt()


def _encode_number(value):
    out = bytearray()
    while value >= 0x80:
        out.append(value & 0x7f | 0x80)
        value >>= 7
    out.append(value)
    return bytes(out)


def _xz(data):
    """One .xz stream at the start of `data`: (content, check type, bytes used)."""
    if len(data) < 12:
        if _MAGIC.startswith(data[:6]):
            raise _Short
        raise LZMAError('Input format not supported by decoder')
    if data[:6] != _MAGIC:
        raise LZMAError('Input format not supported by decoder')
    if data[6] or data[7] > 15 or _crc32(data[6:8]) != data[8:12]:
        _corrupt()
    check = data[7]
    out = bytearray()
    records = []
    pos = 12
    while True:
        if pos >= len(data):
            raise _Short
        if not data[pos]:
            break
        head = (data[pos] + 1) * 4
        header = data[pos:pos + head]
        if len(header) < head:
            raise _Short
        if _crc32(header[:-4]) != header[-4:]:
            _corrupt()
        flags = header[1]
        at = 2
        if flags & 0x40:
            _, at = _number(header, at)
        if flags & 0x80:
            _, at = _number(header, at)
        filters = []
        for _ in range((flags & 3) + 1):
            ident, at = _number(header, at)
            size, at = _number(header, at)
            filters.append((ident, bytes(header[at:at + size])))
            at += size
        if filters[-1][0] != FILTER_LZMA2 or len(filters[-1][1]) != 1 or any(f[0] != FILTER_DELTA for f in filters[:-1]):
            raise LZMAError('Invalid or unsupported options')
        code = filters[-1][1][0]
        dictionary = 0xffffffff if code == 40 else (2 | code & 1) << (code // 2 + 11)
        begin = pos + head
        content = bytearray()
        end = _lzma2(data, begin, content, dictionary)
        packed = end - begin
        for ident, props in reversed(filters[:-1]):
            _undelta(content, props[0] + 1)
        padded = end + (-packed % 4)
        width = _CHECK_SIZES[check]
        if padded + width > len(data):
            raise _Short
        if is_check_supported(check) and _checksum(check, bytes(content)) != data[padded:padded + width]:
            _corrupt()
        records.append((head + packed + width, len(content)))
        out += content
        pos = padded + width
    start = pos
    count, pos = _number(data, pos + 1)
    if count != len(records):
        _corrupt()
    for record in records:
        unpadded, pos = _number(data, pos)
        size, pos = _number(data, pos)
        if (unpadded, size) != record:
            _corrupt()
    pos += -(pos - start) % 4
    if pos + 16 > len(data):
        raise _Short
    if _crc32(data[start:pos]) != data[pos:pos + 4]:
        _corrupt()
    index_size = pos + 4 - start
    footer = data[pos + 4:pos + 16]
    if footer[10:] != b'YZ' or _crc32(footer[4:10]) != footer[:4] or footer[8:10] != data[6:8]:
        _corrupt()
    if (int.from_bytes(footer[4:8], 'little') + 1) * 4 != index_size:
        _corrupt()
    return bytes(out), check, pos + 16


def _undelta(content, distance):
    for i in range(distance, len(content)):
        content[i] = (content[i] + content[i - distance]) & 255


def _alone(data):
    """A .lzma stream: (content, bytes used)."""
    if data and (data[0] >= 225 or sum(_properties(data[0])[:2]) > 4):
        raise LZMAError('Input format not supported by decoder')
    if len(data) < 13:
        raise _Short
    lc, lp, pb = _properties(data[0])
    dictionary = max(int.from_bytes(data[1:5], 'little'), 4096)
    size = int.from_bytes(data[5:13], 'little')
    size = None if size == (1 << 64) - 1 else size
    if size is not None and size >= 1 << 38:
        raise LZMAError('Input format not supported by decoder')
    out = bytearray()
    rc = _Range(data, 13, len(data))
    _decode(rc, _Model(lc, lp, pb), out, 0, size, dictionary)
    return bytes(out), rc.pos


def _chunks(data):
    """LZMA2 data that stores the bytes as they are."""
    out = bytearray()
    for i in range(0, len(data), 65536):
        piece = data[i:i + 65536]
        out.append(2 if i else 1)
        out += (len(piece) - 1).to_bytes(2, 'big')
        out += piece
    out.append(0)
    return bytes(out)


def _pack_xz(data, check):
    flags = bytes([0, check])
    out = bytearray(_MAGIC + flags + _crc32(flags))
    records = []
    if data:
        header = bytes([2, 0, FILTER_LZMA2, 1, 22, 0, 0, 0])
        body = _chunks(data)
        digest = _checksum(check, data)
        out += header + _crc32(header) + body + bytes(-len(body) % 4) + digest
        records.append((12 + len(body) + len(digest), len(data)))
    index = bytearray([0]) + _encode_number(len(records))
    for unpadded, size in records:
        index += _encode_number(unpadded) + _encode_number(size)
    index += bytes(-len(index) % 4)
    index += _crc32(bytes(index))
    out += index
    tail = (len(index) // 4 - 1).to_bytes(4, 'little') + flags
    return bytes(out + _crc32(tail) + tail + b'YZ')


def _pack_alone(data):
    """A .lzma stream of literals only, with the size in its header."""
    out = bytearray(b'\x5d\x00\x00\x80\x00' + len(data).to_bytes(8, 'little'))
    low, span, cache, pending = 0, 0xffffffff, 0, 1
    is_match = [1024] * 4
    literal = [1024] * (0x300 << 3)

    def shift():
        nonlocal low, cache, pending
        if low < 0xff000000 or low > 0xffffffff:
            carry = low >> 32
            byte = cache
            while pending:
                out.append(byte + carry & 255)
                byte = 0xff
                pending -= 1
            cache = low >> 24 & 255
        pending += 1
        low = (low & 0x00ffffff) << 8

    def put(probs, i, bit):
        nonlocal low, span
        p = probs[i]
        bound = (span >> 11) * p
        if not bit:
            span = bound
            probs[i] = p + (2048 - p >> 5)
        else:
            low += bound
            span -= bound
            probs[i] = p - (p >> 5)
        while span < 0x1000000:
            span <<= 8
            shift()

    previous = 0
    for position, byte in enumerate(data):
        put(is_match, position & 3, 0)
        base = 0x300 * (previous >> 5)
        symbol = 1
        for i in range(7, -1, -1):
            bit = byte >> i & 1
            put(literal, base + symbol, bit)
            symbol = symbol << 1 | bit
        previous = byte
    for _ in range(5):
        shift()
    return bytes(out)


def _raw_filters(filters):
    if not filters:
        raise ValueError('Must specify filters for FORMAT_RAW')
    if [f.get('id') for f in filters] != [FILTER_LZMA2]:
        raise LZMAError('Invalid or unsupported options')


class LZMACompressor:
    def __init__(self, format=FORMAT_XZ, check=-1, preset=None, filters=None):
        if format != FORMAT_XZ and check not in (-1, CHECK_NONE):
            raise ValueError('Integrity checks are only supported by FORMAT_XZ')
        if preset is not None and filters is not None:
            raise ValueError('Cannot specify both preset and filter chain')
        if preset is not None and preset & ~PRESET_EXTREME > 9:
            raise LZMAError('Invalid compression preset: %d' % preset)
        if format == FORMAT_RAW:
            _raw_filters(filters)
        elif format not in (FORMAT_XZ, FORMAT_ALONE):
            raise ValueError('Invalid container format: %d' % format)
        if format == FORMAT_XZ:
            check = CHECK_CRC64 if check == -1 else check
            if not is_check_supported(check):
                raise LZMAError('Unsupported integrity check')
        self._format, self._check = format, check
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
        if self._format == FORMAT_XZ:
            return _pack_xz(data, self._check)
        if self._format == FORMAT_ALONE:
            return _pack_alone(data)
        return _chunks(data)


class LZMADecompressor:
    def __init__(self, format=FORMAT_AUTO, memlimit=None, filters=None):
        if format == FORMAT_RAW:
            if memlimit is not None:
                raise ValueError('Cannot specify memory limit with FORMAT_RAW')
            _raw_filters(filters)
        elif filters is not None:
            raise ValueError('Cannot specify filters except with FORMAT_RAW')
        elif format not in (FORMAT_AUTO, FORMAT_XZ, FORMAT_ALONE):
            raise ValueError('Invalid container format: %d' % format)
        self._format = format
        self._input = bytearray()
        self._output = None
        self._offset = 0
        self.check = CHECK_UNKNOWN
        self.eof = False
        self.unused_data = b''
        self.needs_input = True

    def _finish(self):
        """Decode the whole stream once all of it is here."""
        data = bytes(self._input)
        format = self._format
        if format == FORMAT_AUTO and data:
            format = FORMAT_XZ if data[0] == 0xfd else FORMAT_ALONE
        if format == FORMAT_XZ:
            out, self.check, used = _xz(data)
        elif format == FORMAT_ALONE:
            out, used = _alone(data)
            self.check = CHECK_NONE
        elif format == FORMAT_RAW:
            out = bytearray()
            used = _lzma2(data, 0, out, 0xffffffff)
            out = bytes(out)
            self.check = CHECK_NONE
        else:
            raise _Short
        self.unused_data = data[used:]
        self._input = bytearray()
        self._output = out

    def decompress(self, data, max_length=-1):
        if self.eof:
            raise EOFError('Already at end of stream')
        if self._output is None:
            self._input += data
            try:
                self._finish()
            except _Short:
                return b''
        stop = len(self._output) if max_length < 0 else min(len(self._output), self._offset + max_length)
        out = self._output[self._offset:stop]
        self._offset = stop
        self.eof = stop == len(self._output)
        self.needs_input = False
        return out


def compress(data, format=FORMAT_XZ, check=-1, preset=None, filters=None):
    engine = LZMACompressor(format, check, preset, filters)
    return engine.compress(data) + engine.flush()


def decompress(data, format=FORMAT_AUTO, memlimit=None, filters=None):
    """Decompress one or more concatenated streams."""
    data = bytes(memoryview(data))
    parts = []
    while True:
        engine = LZMADecompressor(format, memlimit, filters)
        try:
            out = engine.decompress(data)
        except LZMAError:
            if parts:
                break
            raise
        if not engine.eof:
            raise LZMAError('Compressed data ended before the end-of-stream marker was reached')
        parts.append(out)
        data = engine.unused_data
        if not data:
            break
    return b''.join(parts)


class LZMAFile(CompressedFile):
    def __init__(self, filename=None, mode='r', *, format=None, check=-1, preset=None, filters=None):
        if mode in ('', 'r', 'rb'):
            if check != -1:
                raise ValueError('Cannot specify an integrity check when opening a file for reading')
            if preset is not None:
                raise ValueError('Cannot specify a preset compression level when opening a file for reading')
            kind = FORMAT_AUTO if format is None else format
            unpack = lambda data: decompress(data, kind, filters=filters)
            pack = None
        else:
            engine = LZMACompressor(FORMAT_XZ if format is None else format, check, preset, filters)
            pack = lambda data: engine.compress(data) + engine.flush()
            unpack = None
        CompressedFile.__init__(self, filename, mode, pack, unpack)


def open(filename, mode='rb', *, format=None, check=-1, preset=None, filters=None, encoding=None, errors=None, newline=None):
    make = lambda m: LZMAFile(filename, m, format=format, check=check, preset=preset, filters=filters)
    return open_file(make, mode, encoding, errors, newline)
