"""Codec registry: the engine's text codecs plus the ones it lacks."""
import base64
import binascii
import builtins

BOM_UTF8 = b'\xef\xbb\xbf'
BOM_LE = BOM_UTF16_LE = b'\xff\xfe'
BOM_BE = BOM_UTF16_BE = b'\xfe\xff'
BOM = BOM_UTF16 = BOM_UTF16_LE
BOM_UTF32_LE = b'\xff\xfe\x00\x00'
BOM_UTF32_BE = b'\x00\x00\xfe\xff'
BOM_UTF32 = BOM_UTF32_LE

_ALIASES = {
    'utf-8': 'utf_8 utf8 u8 utf cp65001', 'utf-8-sig': 'utf_8_sig',
    'utf-16': 'utf_16 utf16 u16', 'utf-16-le': 'utf_16_le utf_16le', 'utf-16-be': 'utf_16_be utf_16be',
    'utf-32': 'utf_32 utf32 u32', 'utf-32-le': 'utf_32_le utf_32le', 'utf-32-be': 'utf_32_be utf_32be',
    'iso8859-1': 'latin_1 latin1 latin l1 iso_8859_1 iso8859_1 8859 cp819',
    'ascii': 'ascii us_ascii 646', 'cp1252': 'cp1252 windows_1252',
    'unicode-escape': 'unicode_escape', 'raw-unicode-escape': 'raw_unicode_escape',
    'rot-13': 'rot_13 rot13', 'hex': 'hex hex_codec', 'base64': 'base64 base_64 base64_codec',
    'zlib': 'zlib zip zlib_codec',
}
_NAMES = {alias: name for name, aliases in _ALIASES.items() for alias in aliases.split()}
_CP1252 = ('\u20ac\x00\u201a\u0192\u201e\u2026\u2020\u2021\u02c6\u2030\u0160\u2039\u0152\x00\u017d\x00'
           '\x00\u2018\u2019\u201c\u201d\u2022\u2013\u2014\u02dc\u2122\u0161\u203a\u0153\x00\u017e\u0178')
_search = []


def _text_in(obj, func):
    if not isinstance(obj, str):
        raise TypeError(f'{func}_encode() argument 1 must be str, not {type(obj).__name__}')


def _bytes_in(obj):
    if isinstance(obj, str):
        raise TypeError("a bytes-like object is required, not 'str'")
    return bytes(obj)


def _utf32(data, little, errors, name):
    order = 'little' if little else 'big'
    out = []
    for i in range(0, len(data), 4):
        code = int.from_bytes(data[i:i + 4], order)
        short = len(data) - i < 4
        if short or code > 0x10ffff or 0xd800 <= code < 0xe000:
            if errors == 'ignore':
                continue
            if errors == 'replace':
                out.append('\ufffd')
                continue
            reason = 'truncated data' if short else 'code point not in range(0x110000)'
            raise UnicodeDecodeError(name, data, i, min(i + 4, len(data)), reason)
        out.append(chr(code))
    return ''.join(out)


def _cp1252_encode(text, errors):
    out = bytearray()
    for i, ch in enumerate(text):
        code = ord(ch)
        if code < 0x80 or 0xa0 <= code < 0x100:
            out.append(code)
        elif ch != '\x00' and ch in _CP1252:
            out.append(0x80 + _CP1252.index(ch))
        elif errors == 'replace':
            out.append(63)
        elif errors == 'xmlcharrefreplace':
            out += f'&#{code};'.encode()
        elif errors != 'ignore':
            raise UnicodeEncodeError('charmap', text, i, i + 1, 'character maps to <undefined>')
    return bytes(out)


def _cp1252_decode(data, errors):
    out = []
    for i, byte in enumerate(data):
        if not 0x80 <= byte < 0xa0:
            out.append(chr(byte))
        elif _CP1252[byte - 0x80] != '\x00':
            out.append(_CP1252[byte - 0x80])
        elif errors == 'replace':
            out.append('\ufffd')
        elif errors != 'ignore':
            raise UnicodeDecodeError('charmap', data, i, i + 1, 'character maps to <undefined>')
    return ''.join(out)


def _escape(text, raw):
    out = []
    for ch in text:
        code = ord(ch)
        if code > 0xffff:
            out.append(f'\\U{code:08x}')
        elif code > 0xff:
            out.append(f'\\u{code:04x}')
        elif raw:
            out.append(ch)
        elif ch == '\\':
            out.append('\\\\')
        elif ch in '\t\n\r':
            out.append({'\t': '\\t', '\n': '\\n', '\r': '\\r'}[ch])
        elif code < 32 or code >= 127:
            out.append(f'\\x{code:02x}')
        else:
            out.append(ch)
    return ''.join(out).encode('latin-1')


_SIMPLE = {'n': '\n', 't': '\t', 'r': '\r', 'a': '\a', 'b': '\b', 'f': '\f', 'v': '\v',
           '\\': '\\', "'": "'", '"': '"', '\n': ''}
_WIDTHS = {'x': 2, 'u': 4, 'U': 8}


def _unescape(data, raw):
    text = data.decode('latin-1')
    out = []
    i = 0
    size = len(text)
    while i < size:
        ch = text[i]
        if ch != '\\' or i + 1 == size:
            out.append(ch)
            i += 1
            continue
        kind = text[i + 1]
        if kind in _WIDTHS and not (raw and kind == 'x'):
            digits = text[i + 2:i + 2 + _WIDTHS[kind]]
            if len(digits) < _WIDTHS[kind] or any(d not in '0123456789abcdefABCDEF' for d in digits):
                name = 'rawunicodeescape' if raw else 'unicodeescape'
                raise UnicodeDecodeError(name, data, i, i + 2 + len(digits),
                                         f'truncated \\{kind}{"X" * _WIDTHS[kind]} escape')
            out.append(chr(int(digits, 16)))
            i += 2 + _WIDTHS[kind]
        elif raw:
            out.append(ch)
            i += 1
        elif kind in _SIMPLE:
            out.append(_SIMPLE[kind])
            i += 2
        elif kind in '01234567':
            end = i + 2
            while end < min(i + 4, size) and text[end] in '01234567':
                end += 1
            out.append(chr(int(text[i + 1:end], 8)))
            i = end
        else:
            out.append(ch)
            i += 1
    return ''.join(out)


def _rot13(text, errors='strict'):
    out = []
    for ch in text:
        if 'a' <= ch <= 'z':
            ch = chr((ord(ch) - 84) % 26 + 97)
        elif 'A' <= ch <= 'Z':
            ch = chr((ord(ch) - 52) % 26 + 65)
        out.append(ch)
    return ''.join(out)


def _transforms(name):
    if name == 'rot-13':
        return _rot13, _rot13
    if name == 'hex':
        return (lambda data, errors: binascii.hexlify(_bytes_in(data)),
                lambda data, errors: binascii.unhexlify(_bytes_in(data)))
    if name == 'base64':
        def encode(data, errors):
            data = _bytes_in(data)
            return b''.join([base64.b64encode(data[i:i + 57]) + b'\n' for i in range(0, len(data), 57)])
        return encode, lambda data, errors: base64.b64decode(_bytes_in(data))
    import zlib
    return (lambda data, errors: zlib.compress(_bytes_in(data)),
            lambda data, errors: zlib.decompress(_bytes_in(data)))


def _functions(name):
    """(encode, decode) taking (input, errors) and returning the output."""
    if name in ('rot-13', 'hex', 'base64', 'zlib'):
        return _transforms(name)
    native = 'latin-1' if name == 'iso8859-1' else name
    func = native.replace('-', '_')

    def encode(text, errors):
        _text_in(text, func)
        if name == 'utf-8-sig':
            return BOM_UTF8 + text.encode('utf-8', errors)
        if name.startswith('utf-32'):
            order = 'big' if name.endswith('be') else 'little'
            data = b''.join([ord(c).to_bytes(4, order) for c in text])
            return BOM_UTF32 + data if name == 'utf-32' else data
        if name == 'cp1252':
            return _cp1252_encode(text, errors)
        if name.endswith('escape'):
            return _escape(text, name.startswith('raw'))
        return text.encode(native, errors)

    def decode(data, errors):
        data = _bytes_in(data)
        if name == 'utf-8-sig':
            return data.removeprefix(BOM_UTF8).decode('utf-8', errors)
        if name == 'utf-32':
            if data[:4] in (BOM_UTF32_LE, BOM_UTF32_BE):
                return _utf32(data[4:], data[:4] == BOM_UTF32_LE, errors, 'utf-32')
            return _utf32(data, True, errors, 'utf-32')
        if name in ('utf-32-le', 'utf-32-be'):
            return _utf32(data, name[-2] == 'l', errors, name)
        if name == 'cp1252':
            return _cp1252_decode(data, errors)
        if name.endswith('escape'):
            return _unescape(data, name.startswith('raw'))
        return data.decode(native, errors)

    return encode, decode


def _partial(name, data):
    """How many trailing bytes of `data` belong to a character still incomplete."""
    if name in ('utf-8', 'utf-8-sig'):
        for back in range(1, min(3, len(data)) + 1):
            byte = data[-back]
            if byte >= 0xc0:
                need = 2 if byte < 0xe0 else 3 if byte < 0xf0 else 4
                return back if need > back else 0
            if byte < 0x80:
                break
        return 0
    if name.startswith('utf-16'):
        odd = len(data) % 2
        high = len(data) - odd
        if high >= 2:
            unit = data[high - 2:high]
            if 0xd8 <= unit[0 if name.endswith('be') else 1] < 0xdc:
                return odd + 2
        return odd
    if name.startswith('utf-32'):
        return len(data) % 4
    return 0


class IncrementalDecoder:
    def __init__(self, errors='strict'):
        self.errors = errors
        self.reset()

    def reset(self):
        self.buffer = b''
        self._name = self.codec

    def decode(self, input, final=False):
        data = self.buffer + bytes(input)
        name = self._name
        if name in ('utf-16', 'utf-32', 'utf-8-sig'):
            width = {'utf-16': 2, 'utf-32': 4, 'utf-8-sig': 3}[name]
            if len(data) < width and not final:
                self.buffer = data
                return ''
            if name == 'utf-8-sig':
                data = data.removeprefix(BOM_UTF8)
                name = 'utf-8'
            else:
                little = BOM_UTF16_LE if name == 'utf-16' else BOM_UTF32_LE
                big = BOM_UTF16_BE if name == 'utf-16' else BOM_UTF32_BE
                if data.startswith(big):
                    data, name = data[width:], name + '-be'
                else:
                    data, name = data.removeprefix(little), name + '-le'
            self._name = name
        keep = 0 if final else _partial(name, data)
        if keep:
            data, self.buffer = data[:-keep], data[-keep:]
        else:
            self.buffer = b''
        return _functions(name)[1](data, self.errors)


class IncrementalEncoder:
    def __init__(self, errors='strict'):
        self.errors = errors
        self._started = False

    def reset(self):
        self._started = False

    def encode(self, input, final=False):
        name = self.codec
        if name in ('utf-16', 'utf-32', 'utf-8-sig') and self._started:
            name = 'utf-8' if name == 'utf-8-sig' else name + '-le'
        self._started = self._started or bool(input)
        return _functions(name)[0](input, self.errors)


class StreamWriter:
    def __init__(self, stream, errors='strict'):
        self.stream = stream
        self.errors = errors
        self._encoder = self._make_encoder(errors)

    def write(self, data):
        return self.stream.write(self._encoder.encode(data))

    def writelines(self, lines):
        self.write(''.join(lines))

    def reset(self):
        self._encoder.reset()

    def __getattr__(self, name):
        return getattr(self.stream, name)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.stream.close()


class StreamReader:
    def __init__(self, stream, errors='strict'):
        self.stream = stream
        self.errors = errors
        self._text = None
        self._pos = 0

    def _load(self):
        if self._text is None:
            self._text = self._decode_all(self.stream.read(), self.errors)
        return self._text

    def read(self, size=-1, chars=-1):
        text = self._load()
        count = chars if chars >= 0 else size
        end = len(text) if count < 0 else self._pos + count
        out = text[self._pos:end]
        self._pos += len(out)
        return out

    def readline(self, size=None, keepends=True):
        text = self._load()
        rest = text[self._pos:].splitlines(True)
        if not rest:
            return ''
        line = rest[0]
        self._pos += len(line)
        return line if keepends else line.splitlines()[0]

    def readlines(self, sizehint=None, keepends=True):
        return self.read().splitlines(keepends)

    def __iter__(self):
        while True:
            line = self.readline()
            if not line:
                return
            yield line

    def reset(self):
        self._text = None
        self._pos = 0

    def seek(self, offset, whence=0):
        self.reset()
        self.stream.seek(offset, whence)

    def __getattr__(self, name):
        return getattr(self.stream, name)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.stream.close()


class StreamReaderWriter(StreamReader):
    def __init__(self, stream, Reader, Writer, errors='strict'):
        self.stream = stream
        self.errors = errors
        self.reader = Reader(stream, errors)
        self.writer = Writer(stream, errors)

    def read(self, size=-1, chars=-1):
        return self.reader.read(size, chars)

    def readline(self, size=None, keepends=True):
        return self.reader.readline(size, keepends)

    def readlines(self, sizehint=None, keepends=True):
        return self.reader.readlines(sizehint, keepends)

    def write(self, data):
        return self.writer.write(data)

    def writelines(self, lines):
        return self.writer.writelines(lines)

    def reset(self):
        self.reader.reset()
        self.writer.reset()

    def seek(self, offset, whence=0):
        self.reset()
        self.stream.seek(offset, whence)


class CodecInfo:
    def __init__(self, name):
        self.name = name
        encode, decode = _functions(name)

        def encoder(input, errors='strict'):
            return encode(input, errors), len(input)

        def decoder(input, errors='strict'):
            return decode(input, errors), len(input)

        self.encode = encoder
        self.decode = decoder
        self.incrementaldecoder = type('IncrementalDecoder', (IncrementalDecoder,), {'codec': name})
        self.incrementalencoder = type('IncrementalEncoder', (IncrementalEncoder,), {'codec': name})
        incremental = self.incrementalencoder
        self.streamwriter = type('StreamWriter', (StreamWriter,),
                                 {'_make_encoder': lambda self, errors: incremental(errors)})
        self.streamreader = type('StreamReader', (StreamReader,),
                                 {'_decode_all': lambda self, data, errors: decode(data, errors)})

    def __repr__(self):
        return f'<codecs.CodecInfo object for encoding {self.name} at {hex(id(self))}>'


def register(search_function):
    _search.append(search_function)


def lookup(encoding):
    if not isinstance(encoding, str):
        raise TypeError(f'lookup() argument must be str, not {type(encoding).__name__}')
    key = ''.join([c if c.isalnum() or c == '.' else ' ' for c in encoding.lower()])
    key = '_'.join(key.split())
    if key in _NAMES:
        return CodecInfo(_NAMES[key])
    for search in _search:
        found = search(key)
        if found is not None:
            return found
    raise LookupError(f'unknown encoding: {encoding}')


def encode(obj, encoding='utf-8', errors='strict'):
    return lookup(encoding).encode(obj, errors)[0]


def decode(obj, encoding='utf-8', errors='strict'):
    return lookup(encoding).decode(obj, errors)[0]


def getencoder(encoding):
    return lookup(encoding).encode


def getdecoder(encoding):
    return lookup(encoding).decode


def getreader(encoding):
    return lookup(encoding).streamreader


def getwriter(encoding):
    return lookup(encoding).streamwriter


def getincrementaldecoder(encoding):
    return lookup(encoding).incrementaldecoder


def getincrementalencoder(encoding):
    return lookup(encoding).incrementalencoder


def open(filename, mode='r', encoding=None, errors='strict', buffering=-1):
    if encoding is None:
        return builtins.open(filename, mode)
    info = lookup(encoding)
    if 'b' not in mode:
        mode += 'b'
    out = StreamReaderWriter(builtins.open(filename, mode), info.streamreader, info.streamwriter, errors)
    out.encoding = encoding
    return out
