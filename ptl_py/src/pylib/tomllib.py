"""TOML 1.0 parser."""
import re

_BARE = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_'
_DATETIME = re.compile(r'([0-9]{4})-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])'
                       r'(?:[Tt ]([01][0-9]|2[0-3]):([0-5][0-9]):([0-5][0-9])(?:\.([0-9]+))?'
                       r'([Zz]|[+-](?:[01][0-9]|2[0-3]):[0-5][0-9])?)?')
_TIME = re.compile(r'([01][0-9]|2[0-3]):([0-5][0-9]):([0-5][0-9])(?:\.([0-9]+))?')
_NUMBER = re.compile(r'0(?:x[0-9A-Fa-f](?:_?[0-9A-Fa-f])*|b[01](?:_?[01])*|o[0-7](?:_?[0-7])*)'
                     r'|[+-]?(?:0|[1-9](?:_?[0-9])*)((?:\.[0-9](?:_?[0-9])*)?(?:[eE][+-]?[0-9](?:_?[0-9])*)?)')
_ESCAPES = {'b': '\b', 't': '\t', 'n': '\n', 'f': '\f', 'r': '\r', '"': '"', '\\': '\\'}
_FROZEN = 1
_EXPLICIT = 2


class TOMLDecodeError(ValueError):
    def __init__(self, msg, doc=None, pos=None):
        self.msg = msg
        self.doc = doc
        self.pos = pos
        if doc is not None and pos is not None:
            self.lineno = doc.count('\n', 0, pos) + 1
            self.colno = pos + 1 if self.lineno == 1 else pos - doc.rindex('\n', 0, pos)
            where = 'end of document' if pos >= len(doc) else f'line {self.lineno}, column {self.colno}'
            msg = f'{msg} (at {where})'
        super().__init__(msg)


def load(fp, /, *, parse_float=float):
    b = fp.read()
    try:
        s = b.decode()
    except AttributeError:
        raise TypeError("File must be opened in binary mode, e.g. use `open('foo.toml', 'rb')`") from None
    return loads(s, parse_float=parse_float)


def loads(s, /, *, parse_float=float):
    if not isinstance(s, str):
        raise TypeError(f"a bytes-like object is required, not '{type(s).__name__}'" if isinstance(s, (bytes, bytearray))
                        else f"Expected str object, not '{type(s).__qualname__}'")
    return _Parser(s.replace('\r\n', '\n'), parse_float).document()


class _Parser:
    def __init__(self, src, parse_float):
        self.src = src
        self.end = len(src)
        self.parse_float = parse_float
        # namespace tuple -> flags; containers are found through the data itself
        self.flags = {}
        self.data = {}

    def fail(self, message, pos):
        raise TOMLDecodeError(message, self.src, pos)

    def at(self, pos):
        return self.src[pos] if pos < self.end else ''

    def skip(self, pos, chars=' \t'):
        src, end = self.src, self.end
        while pos < end and src[pos] in chars:
            pos += 1
        return pos

    def comment(self, pos):
        if self.at(pos) != '#':
            return pos
        stop = self.src.find('\n', pos)
        stop = self.end if stop < 0 else stop
        for i in range(pos + 1, stop):
            c = self.src[i]
            if c != '\t' and (c < ' ' or c == '\x7f'):
                self.fail(f'Found invalid character {c!r}', i)
        return stop

    def blank(self, pos):
        """Whitespace, newlines and comments, as inside arrays."""
        while True:
            before = pos
            pos = self.comment(self.skip(pos, ' \t\n'))
            if pos == before:
                return pos

    def document(self):
        pos = 0
        header = ()
        while True:
            pos = self.skip(pos)
            c = self.at(pos)
            if not c:
                break
            if c == '\n':
                pos += 1
                continue
            if c == '[':
                header, pos = self.table(pos)
                pos = self.skip(pos)
            elif c in _BARE or c in '"\'':
                pos = self.skip(self.pair(pos, header))
            elif c != '#':
                self.fail('Invalid statement', pos)
            pos = self.comment(pos)
            c = self.at(pos)
            if not c:
                break
            if c != '\n':
                self.fail('Expected newline or end of document after a statement', pos)
            pos += 1
        return self.data

    def key_part(self, pos):
        c = self.at(pos)
        if c and c in _BARE:
            start = pos
            while pos < self.end and self.src[pos] in _BARE:
                pos += 1
            return self.src[start:pos], pos
        if c == "'":
            return self.literal(pos)
        if c == '"':
            return self.basic(pos)
        self.fail('Invalid initial character for a key part', pos)

    def key(self, pos):
        part, pos = self.key_part(pos)
        parts = [part]
        pos = self.skip(pos)
        while self.at(pos) == '.':
            part, pos = self.key_part(self.skip(pos + 1))
            parts.append(part)
            pos = self.skip(pos)
        return tuple(parts), pos

    def frozen(self, path):
        return any(self.flags.get(path[:i], 0) & _FROZEN for i in range(1, len(path) + 1))

    def nest(self, path, pos):
        """The table at `path`, made on the way; the last item of an array of tables."""
        node = self.data
        for part in path:
            if part not in node:
                node[part] = {}
            node = node[part]
            if isinstance(node, list) and node:
                node = node[-1]
            if not isinstance(node, dict):
                self.fail('Cannot overwrite a value', pos)
        return node

    def table(self, pos):
        array = self.at(pos + 1) == '['
        pos = self.skip(pos + (2 if array else 1))
        key, pos = self.key(pos)
        if array:
            if self.frozen(key):
                self.fail(f'Cannot mutate immutable namespace {key}', pos)
            for name in [k for k in self.flags if k[:len(key)] == key]:
                del self.flags[name]
            self.flags[key] = _EXPLICIT
            parent = self.nest(key[:-1], pos)
            items = parent.setdefault(key[-1], [])
            if not isinstance(items, list):
                self.fail('Cannot overwrite a value', pos)
            items.append({})
            closing, what = ']]', 'an array declaration'
        else:
            if self.flags.get(key, 0) & _EXPLICIT or self.frozen(key):
                self.fail(f'Cannot declare {key} twice', pos)
            self.flags[key] = _EXPLICIT
            self.nest(key, pos)
            closing, what = ']', 'a table declaration'
        if not self.src.startswith(closing, pos):
            self.fail(f"Expected '{closing}' at the end of {what}", pos)
        return key, pos + len(closing)

    def pair(self, pos, header):
        key, pos = self.key(pos)
        if self.at(pos) != '=':
            self.fail("Expected '=' after a key in a key/value pair", pos)
        value, pos = self.value(self.skip(pos + 1))
        parent = header + key[:-1]
        for i in range(1, len(key)):
            name = header + key[:i]
            if self.flags.get(name, 0) & _EXPLICIT:
                self.fail(f'Cannot redefine namespace {name}', pos)
            # tables made by dotted keys cannot be declared again later
            self.flags.setdefault(name, 0)
            self.flags[name] |= 4
        if self.frozen(parent):
            self.fail(f'Cannot mutate immutable namespace {parent}', pos)
        node = self.nest(parent, pos)
        if key[-1] in node:
            self.fail('Cannot overwrite a value', pos)
        node[key[-1]] = value
        if isinstance(value, (dict, list)):
            self.flags[header + key] = _FROZEN
        for i in range(1, len(key)):
            self.flags[header + key[:i]] |= _EXPLICIT if header else 0
        return pos

    def value(self, pos):
        src = self.src
        c = self.at(pos)
        if c == '"':
            if src.startswith('"""', pos):
                return self.multiline(pos + 3, '"', True)
            return self.basic(pos)
        if c == "'":
            if src.startswith("'''", pos):
                return self.multiline(pos + 3, "'", False)
            return self.literal(pos)
        if src.startswith('true', pos):
            return True, pos + 4
        if src.startswith('false', pos):
            return False, pos + 5
        if c == '[':
            return self.array(pos + 1)
        if c == '{':
            return self.inline_table(pos + 1)
        m = _DATETIME.match(src, pos)
        if m:
            return self.datetime(m, pos), m.end()
        m = _TIME.match(src, pos)
        if m:
            import datetime
            h, mi, sec, frac = m.groups()
            return datetime.time(int(h), int(mi), int(sec), _micros(frac)), m.end()
        m = _NUMBER.match(src, pos)
        if m:
            text = m.group(0)
            if m.group(1):
                return self.parse_float(text), m.end()
            return int(text, 0), m.end()
        for word in ('inf', 'nan', '+inf', '-inf', '+nan', '-nan'):
            if src.startswith(word, pos):
                return self.parse_float(word), pos + len(word)
        self.fail('Invalid value', pos)

    def datetime(self, m, pos):
        import datetime
        year, month, day, hour, minute, sec, frac, zone = m.groups()
        try:
            if hour is None:
                return datetime.date(int(year), int(month), int(day))
            tz = None
            if zone in ('Z', 'z'):
                tz = datetime.timezone.utc
            elif zone:
                delta = datetime.timedelta(hours=int(zone[1:3]), minutes=int(zone[4:6]))
                tz = datetime.timezone(-delta if zone[0] == '-' else delta)
            return datetime.datetime(int(year), int(month), int(day), int(hour), int(minute), int(sec), _micros(frac),
                                     tzinfo=tz)
        except ValueError:
            self.fail('Invalid date or datetime', pos)

    def array(self, pos):
        out = []
        pos = self.blank(pos)
        while True:
            if self.at(pos) == ']':
                return out, pos + 1
            value, pos = self.value(pos)
            out.append(value)
            pos = self.blank(pos)
            c = self.at(pos)
            if c == ']':
                return out, pos + 1
            if c != ',':
                self.fail('Unclosed array', pos)
            pos = self.blank(pos + 1)

    def inline_table(self, pos):
        out = {}
        sealed = []
        pos = self.skip(pos)
        if self.at(pos) == '}':
            return out, pos + 1
        while True:
            key, pos = self.key(pos)
            if self.at(pos) != '=':
                self.fail("Expected '=' after a key in a key/value pair", pos)
            value, pos = self.value(self.skip(pos + 1))
            node = out
            for part in key[:-1]:
                node = node.setdefault(part, {})
                if not isinstance(node, dict) or any(node is x for x in sealed):
                    self.fail(f'Cannot mutate immutable namespace {key}', pos)
            if key[-1] in node:
                self.fail(f'Duplicate inline table key {key[-1]!r}', pos)
            node[key[-1]] = value
            if isinstance(value, dict):
                sealed.append(value)
            pos = self.skip(pos)
            c = self.at(pos)
            if c == '}':
                return out, pos + 1
            if c != ',':
                self.fail('Unclosed inline table', pos)
            pos = self.skip(pos + 1)

    def literal(self, pos):
        start = pos + 1
        i = start
        while i < self.end:
            c = self.src[i]
            if c == "'":
                return self.src[start:i], i + 1
            if c != '\t' and (c < ' ' or c == '\x7f'):
                self.fail(f'Found invalid character {c!r}', i)
            i += 1
        self.fail('Expected "\'"', i)

    def escape(self, pos, multiline):
        """The text of the escape at `pos` (a backslash)."""
        c = self.at(pos + 1)
        if multiline and c in (' ', '\t', '\n'):
            i = self.skip(pos + 1)
            if i < self.end and self.src[i] != '\n':
                self.fail("Unescaped '\\' in a string", i)
            return '', self.skip(i, ' \t\n')
        if c in _ESCAPES:
            return _ESCAPES[c], pos + 2
        if c in ('u', 'U'):
            size = 4 if c == 'u' else 8
            digits = self.src[pos + 2:pos + 2 + size]
            if len(digits) != size or any(d not in '0123456789abcdefABCDEF' for d in digits):
                self.fail('Invalid hex value', pos + 2)
            code = int(digits, 16)
            if code > 0x10ffff or 0xd800 <= code <= 0xdfff:
                self.fail('Escaped character is not a Unicode scalar value', pos + 2 + size)
            return chr(code), pos + 2 + size
        self.fail("Unescaped '\\' in a string", pos + 2)

    def basic(self, pos):
        out = []
        i = pos + 1
        start = i
        while i < self.end:
            c = self.src[i]
            if c == '"':
                out.append(self.src[start:i])
                return ''.join(out), i + 1
            if c == '\\':
                out.append(self.src[start:i])
                text, i = self.escape(i, False)
                out.append(text)
                start = i
                continue
            if c != '\t' and (c < ' ' or c == '\x7f'):
                self.fail(f'Illegal character {c!r}', i)
            i += 1
        self.fail('Unterminated string', i)

    def multiline(self, pos, quote, escapes):
        if self.at(pos) == '\n':
            pos += 1
        out = []
        i = start = pos
        while i < self.end:
            c = self.src[i]
            if c == quote and self.src.startswith(quote * 3, i):
                out.append(self.src[start:i])
                i += 3
                for _ in range(2):
                    if self.at(i) == quote:
                        out.append(quote)
                        i += 1
                return ''.join(out), i
            if c == '\\' and escapes:
                out.append(self.src[start:i])
                text, i = self.escape(i, True)
                out.append(text)
                start = i
                continue
            if c != '\t' and c != '\n' and (c < ' ' or c == '\x7f'):
                self.fail(f'Illegal character {c!r}', i)
            i += 1
        self.fail('Unterminated string' if escapes else f"Expected \"{quote * 3}\"", i)


def _micros(frac):
    return int(frac[:6].ljust(6, '0')) if frac else 0
