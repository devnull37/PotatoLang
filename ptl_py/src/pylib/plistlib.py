"""Read and write property list files (XML and binary)."""
import binascii
import datetime
import enum
import itertools
import re
import struct
from io import BytesIO

__all__ = ['InvalidFileException', 'FMT_XML', 'FMT_BINARY', 'load', 'dump', 'loads', 'dumps', 'UID']


class PlistFormat(enum.Enum):
    FMT_XML = 1
    FMT_BINARY = 2


FMT_XML, FMT_BINARY = PlistFormat.FMT_XML, PlistFormat.FMT_BINARY


class InvalidFileException(ValueError):
    def __init__(self, message='Invalid file'):
        ValueError.__init__(self, message)


class UID:
    def __init__(self, data):
        if not isinstance(data, int):
            raise TypeError('data must be an int')
        if data >= 1 << 64:
            raise ValueError('UIDs cannot be >= 2**64')
        if data < 0:
            raise ValueError('UIDs must be positive')
        self.data = data

    def __index__(self):
        return self.data

    def __repr__(self):
        return f'{type(self).__name__}({self.data!r})'

    def __reduce__(self):
        return type(self), (self.data,)

    def __eq__(self, other):
        return self.data == other.data if isinstance(other, UID) else NotImplemented

    def __hash__(self):
        return hash(self.data)


_HEADER = ('<?xml version="1.0" encoding="UTF-8"?>\n'
           '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n'
           '<plist version="1.0">\n')
_CONTROL = re.compile('[\x00-\x08\x0b\x0c\x0e-\x1f]')
_DATE = re.compile(r'(\d\d\d\d)(?:-(\d\d)(?:-(\d\d)(?:T(\d\d)(?::(\d\d)(?::(\d\d))?)?)?)?)?Z')


def _escape(text):
    if _CONTROL.search(text):
        raise ValueError("strings can't contain control characters; use bytes instead")
    text = text.replace('\r\n', '\n').replace('\r', '\n')
    return text.replace('&', '&amp;').replace('<', '&lt;').replace('>', '&gt;')


def _items(d, sort_keys, skipkeys):
    out = []
    for key, value in sorted(d.items()) if sort_keys else d.items():
        if not isinstance(key, str):
            if skipkeys:
                continue
            raise TypeError('keys must be strings')
        out.append((key, value))
    return out


def _write_xml(out, value, depth, options):
    pad = '\t' * depth
    if isinstance(value, str):
        out.append(f'{pad}<string>{_escape(value)}</string>\n')
    elif value is True or value is False:
        out.append(f'{pad}<{str(value).lower()}/>\n')
    elif isinstance(value, int):
        if not -1 << 63 <= value < 1 << 64:
            raise OverflowError(value)
        out.append(f'{pad}<integer>{int.__repr__(value)}</integer>\n')
    elif isinstance(value, float):
        out.append(f'{pad}<real>{float.__repr__(value)}</real>\n')
    elif isinstance(value, dict):
        items = _items(value, options[0], options[1])
        if not items:
            out.append(f'{pad}<dict/>\n')
            return
        out.append(f'{pad}<dict>\n')
        for key, item in items:
            out.append(f'{pad}\t<key>{_escape(key)}</key>\n')
            _write_xml(out, item, depth + 1, options)
        out.append(f'{pad}</dict>\n')
    elif isinstance(value, (bytes, bytearray)):
        out.append(f'{pad}<data>\n')
        width = max(16, 76 - 8 * depth) // 4 * 3
        for i in range(0, len(value), width):
            out.append(pad + binascii.b2a_base64(value[i:i + width]).decode('ascii'))
        out.append(f'{pad}</data>\n')
    elif isinstance(value, datetime.datetime):
        d = value
        if options[2] and d.tzinfo is not None:
            d = d.astimezone(datetime.timezone.utc)
        out.append(f'{pad}<date>{d.year:04d}-{d.month:02d}-{d.day:02d}T{d.hour:02d}:{d.minute:02d}:{d.second:02d}Z</date>\n')
    elif isinstance(value, (tuple, list)):
        if not value:
            out.append(f'{pad}<array/>\n')
            return
        out.append(f'{pad}<array>\n')
        for item in value:
            _write_xml(out, item, depth + 1, options)
        out.append(f'{pad}</array>\n')
    else:
        raise TypeError('unsupported type: %s' % type(value))


_ENTITIES = {'lt': '<', 'gt': '>', 'amp': '&', 'apos': "'", 'quot': '"'}
_TOKEN = re.compile(r'<!--.*?-->|<\?.*?\?>|<!\[CDATA\[(.*?)\]\]>|<!(?:[^\[\]>]|\[.*?\])*>|<(/?)([A-Za-z_:][\w.:-]*)'
                    r'((?:\s+[\w.:-]+\s*=\s*(?:"[^"]*"|\'[^\']*\'))*)\s*(/?)>|([^<]+)', re.DOTALL)


def _unescape(text):
    def one(found):
        name = found.group(1)
        if name.startswith('#x'):
            return chr(int(name[2:], 16))
        if name.startswith('#'):
            return chr(int(name[1:]))
        if name not in _ENTITIES:
            raise InvalidFileException()
        return _ENTITIES[name]

    return re.sub(r'&([^;&]*);', one, text) if '&' in text else text


class _XMLReader:
    def __init__(self, dict_type, aware):
        self.dict_type, self.aware = dict_type, aware
        self.stack = []
        self.keys = []
        self.root = None
        self.done = False

    def add(self, value):
        if not self.stack:
            if self.done:
                raise InvalidFileException()
            self.root, self.done = value, True
            return
        top = self.stack[-1]
        if isinstance(top, list):
            top.append(value)
        else:
            if self.keys[-1] is None:
                raise ValueError('unexpected element at line %d' % self.line())
            top[self.keys[-1]] = value
            self.keys[-1] = None

    def line(self):
        return self.text.count('\n', 0, self.pos) + 1

    def parse(self, text):
        self.text = text
        pos, open_tags, data = 0, [], []
        while pos < len(text):
            found = _TOKEN.match(text, pos)
            if not found:
                raise InvalidFileException()
            pos = self.pos = found.end()
            cdata, closing, tag, _, empty, chars = found.groups()
            if cdata is not None:
                data.append(cdata)
            elif chars is not None:
                data.append(_unescape(chars.replace('\r\n', '\n').replace('\r', '\n')))
            elif tag is None:
                if found.group().startswith('<!') and '<!ENTITY' in found.group():
                    raise InvalidFileException('XML entity declarations are not supported in plist files')
            else:
                if not closing:
                    open_tags.append(tag)
                    data = []
                    self.begin(tag)
                if closing or empty:
                    if not open_tags or open_tags.pop() != tag:
                        raise InvalidFileException()
                    self.end(tag, ''.join(data))
                    data = []
        if open_tags or not self.done:
            raise InvalidFileException()
        return self.root

    def begin(self, tag):
        if tag == 'dict':
            value = self.dict_type()
            self.add(value)
            self.stack.append(value)
            self.keys.append(None)
        elif tag == 'array':
            value = []
            self.add(value)
            self.stack.append(value)
            self.keys.append(None)

    def end(self, tag, text):
        if tag in ('dict', 'array'):
            if tag == 'dict' and self.keys[-1] is not None:
                raise ValueError("missing value for key '%s' at line %d" % (self.keys[-1], self.line()))
            self.stack.pop()
            self.keys.pop()
        elif tag == 'key':
            if not self.stack or not isinstance(self.stack[-1], dict) or self.keys[-1] is not None:
                raise ValueError('unexpected key at line %d' % self.line())
            self.keys[-1] = text
        elif tag == 'string':
            self.add(text)
        elif tag == 'integer':
            text = text.strip()
            self.add(int(text, 16) if text.startswith(('0x', '0X')) else int(text))
        elif tag == 'real':
            self.add(float(text))
        elif tag == 'true':
            self.add(True)
        elif tag == 'false':
            self.add(False)
        elif tag == 'data':
            self.add(binascii.a2b_base64(text.encode('utf-8')))
        elif tag == 'date':
            found = _DATE.match(text.strip())
            if not found:
                raise InvalidFileException()
            parts = []
            for part in found.groups():
                if part is None:
                    break
                parts.append(int(part))
            zone = datetime.timezone.utc if self.aware else None
            self.add(datetime.datetime(*parts, tzinfo=zone))


def _size(count):
    return 1 if count < 1 << 8 else 2 if count < 1 << 16 else 4 if count < 1 << 32 else 8


def _write_binary(value, sort_keys, skipkeys, aware):
    objects, known = [], {}

    def key_of(v):
        if isinstance(v, (str, int, float, datetime.datetime, bytes, bytearray)):
            return type(v), bytes(v) if isinstance(v, bytearray) else v
        return 'id', id(v)

    def flatten(v):
        key = key_of(v)
        if key in known:
            return
        known[key] = len(objects)
        objects.append(v)
        if isinstance(v, dict):
            items = _items(v, sort_keys, skipkeys)
            for o in itertools.chain([k for k, _ in items], [x for _, x in items]):
                flatten(o)
        elif isinstance(v, (list, tuple)):
            for o in v:
                flatten(o)

    flatten(value)
    out = bytearray(b'bplist00')
    ref = _size(len(objects))

    def head(token, size):
        if size < 15:
            out.append(token | size)
        else:
            width = _size(size)
            out.append(token | 0xF)
            out.append(0x10 | (0, 1, 2, 4, 8).index(width) - 1)
            out.extend(size.to_bytes(width, 'big'))

    def refs(values):
        for v in values:
            out.extend(known[key_of(v)].to_bytes(ref, 'big'))

    offsets = []
    for v in objects:
        offsets.append(len(out))
        if v is None:
            out.append(0)
        elif v is False or v is True:
            out.append(9 if v else 8)
        elif isinstance(v, int):
            if v < 0:
                out.extend(struct.pack('>Bq', 0x13, v))
            elif v < 1 << 63:
                width = _size(v)
                out.append(0x10 | (1, 2, 4, 8).index(width))
                out.extend(v.to_bytes(width, 'big'))
            elif v < 1 << 64:
                out.append(0x14)
                out.extend(v.to_bytes(16, 'big', signed=True))
            else:
                raise OverflowError(v)
        elif isinstance(v, float):
            out.extend(struct.pack('>Bd', 0x23, v))
        elif isinstance(v, datetime.datetime):
            d = v
            if aware and d.tzinfo is not None:
                d = d.astimezone(datetime.timezone.utc)
            seconds = (d.replace(tzinfo=None) - datetime.datetime(2001, 1, 1)).total_seconds()
            out.extend(struct.pack('>Bd', 0x33, seconds))
        elif isinstance(v, (bytes, bytearray)):
            head(0x40, len(v))
            out.extend(v)
        elif isinstance(v, str):
            if v.isascii():
                head(0x50, len(v))
                out.extend(v.encode('ascii'))
            else:
                raw = v.encode('utf-16be')
                head(0x60, len(raw) // 2)
                out.extend(raw)
        elif isinstance(v, UID):
            width = _size(v.data)
            out.append(0x80 | width - 1)
            out.extend(v.data.to_bytes(width, 'big'))
        elif isinstance(v, (list, tuple)):
            head(0xA0, len(v))
            refs(v)
        elif isinstance(v, dict):
            items = _items(v, sort_keys, skipkeys)
            head(0xD0, len(items))
            refs([k for k, _ in items])
            refs([x for _, x in items])
        else:
            raise TypeError('unsupported type: %s' % type(v))
    table = len(out)
    width = _size(table)
    for offset in offsets:
        out.extend(offset.to_bytes(width, 'big'))
    out.extend(struct.pack('>5xBBBQQQ', 0, width, ref, len(objects), known[key_of(value)], table))
    return bytes(out)


def _read_binary(data, dict_type, aware):
    try:
        if len(data) < 32:
            raise InvalidFileException()
        offset_size, ref_size, count, top, table = struct.unpack('>6xBBQQQ', data[-32:])
        if not offset_size or not ref_size or count * offset_size > len(data):
            raise InvalidFileException()

        def number(pos, width):
            piece = data[pos:pos + width]
            if len(piece) != width:
                raise InvalidFileException()
            return int.from_bytes(piece, 'big')

        offsets = [number(table + i * offset_size, offset_size) for i in range(count)]
        done = {}

        def read(index):
            if index in done:
                return done[index]
            pos = offsets[index]
            token = data[pos]
            pos += 1
            high, low = token & 0xF0, token & 0x0F

            def size():
                nonlocal pos
                if low != 15:
                    return low
                width = 1 << (data[pos] & 3)
                n = number(pos + 1, width)
                pos += 1 + width
                if n > len(data):
                    raise InvalidFileException()
                return n

            if token in (0, 8, 9, 15):
                result = {0: None, 8: False, 9: True, 15: b''}[token]
            elif high == 0x10:
                result = number(pos, 1 << low)
                if low >= 3 and result >= 1 << (8 << low) - 1:
                    result -= 1 << (8 << low)
            elif token == 0x22:
                result = struct.unpack('>f', data[pos:pos + 4])[0]
            elif token == 0x23:
                result = struct.unpack('>d', data[pos:pos + 8])[0]
            elif token == 0x33:
                zone = datetime.timezone.utc if aware else None
                result = datetime.datetime(2001, 1, 1, tzinfo=zone) + datetime.timedelta(seconds=struct.unpack('>d', data[pos:pos + 8])[0])
            elif high == 0x40:
                n = size()
                result = bytes(data[pos:pos + n])
                if len(result) != n:
                    raise InvalidFileException()
            elif high == 0x50:
                n = size()
                result = data[pos:pos + n].decode('ascii')
            elif high == 0x60:
                n = size() * 2
                result = data[pos:pos + n].decode('utf-16be')
            elif high == 0x80:
                result = UID(number(pos, 1 + low))
            elif high == 0xA0:
                n = size()
                result = done[index] = []
                items = [number(pos + i * ref_size, ref_size) for i in range(n)]
                result.extend(read(i) for i in items)
            elif high == 0xD0:
                n = size()
                keys = [number(pos + i * ref_size, ref_size) for i in range(n)]
                values = [number(pos + (n + i) * ref_size, ref_size) for i in range(n)]
                result = done[index] = dict_type()
                for k, v in zip(keys, values):
                    result[read(k)] = read(v)
            else:
                raise InvalidFileException()
            done[index] = result
            return result

        return read(top)
    except (OSError, IndexError, struct.error, OverflowError, UnicodeDecodeError, TypeError, RecursionError):
        raise InvalidFileException()


_XML_STARTS = (b'<?xml', b'<plist', b'\xef\xbb\xbf<?xml', b'\xef\xbb\xbf<plist')


def _parse(data, fmt, dict_type, aware):
    if fmt is None:
        if data.startswith(_XML_STARTS):
            fmt = FMT_XML
        elif data.startswith(b'bplist00'):
            fmt = FMT_BINARY
        elif data.startswith((b'\xfe\xff', b'\xff\xfe')):
            fmt = FMT_XML
        else:
            raise InvalidFileException()
    if fmt is FMT_BINARY:
        return _read_binary(data, dict_type, aware)
    encoding = 'utf-16' if data.startswith((b'\xfe\xff', b'\xff\xfe')) else 'utf-8-sig'
    try:
        text = data.decode(encoding)
        return _XMLReader(dict_type, aware).parse(text)
    except UnicodeDecodeError:
        raise InvalidFileException()


def load(fp, *, fmt=None, dict_type=dict, aware_datetime=False):
    return _parse(fp.read(), fmt, dict_type, aware_datetime)


def loads(value, *, fmt=None, dict_type=dict, aware_datetime=False):
    if isinstance(value, str):
        if fmt is FMT_BINARY:
            raise TypeError('value must be bytes-like object when fmt is FMT_BINARY')
        value = value.encode()
    return _parse(bytes(value), fmt, dict_type, aware_datetime)


def dumps(value, *, fmt=FMT_XML, skipkeys=False, sort_keys=True, aware_datetime=False):
    if fmt == FMT_BINARY:
        return _write_binary(value, sort_keys, skipkeys, aware_datetime)
    if fmt != FMT_XML:
        raise ValueError('Unsupported format: %r' % fmt)
    out = [_HEADER]
    _write_xml(out, value, 0, (sort_keys, skipkeys, aware_datetime))
    out.append('</plist>\n')
    return ''.join(out).encode('utf-8')


def dump(value, fp, *, fmt=FMT_XML, sort_keys=True, skipkeys=False, aware_datetime=False):
    fp.write(dumps(value, fmt=fmt, skipkeys=skipkeys, sort_keys=sort_keys, aware_datetime=aware_datetime))
