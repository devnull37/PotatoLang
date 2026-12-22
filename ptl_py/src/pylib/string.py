"""String constants, Template and Formatter."""

import re

__all__ = ['ascii_letters', 'ascii_lowercase', 'ascii_uppercase', 'capwords', 'digits', 'hexdigits',
           'octdigits', 'printable', 'punctuation', 'whitespace', 'Formatter', 'Template']

whitespace = ' \t\n\r\x0b\x0c'
ascii_lowercase = 'abcdefghijklmnopqrstuvwxyz'
ascii_uppercase = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ'
ascii_letters = ascii_lowercase + ascii_uppercase
digits = '0123456789'
hexdigits = digits + 'abcdef' + 'ABCDEF'
octdigits = '01234567'
punctuation = '!"#$%&\'()*+,-./:;<=>?@[\\]^_`{|}~'
printable = digits + ascii_letters + punctuation + whitespace


def capwords(s, sep=None):
    return (sep or ' ').join([word.capitalize() for word in s.split(sep)])


_NOTHING = object()


class _Chain:
    def __init__(self, first, second):
        self.first = first
        self.second = second

    def __getitem__(self, key):
        try:
            return self.first[key]
        except KeyError:
            return self.second[key]


def _mapping(mapping, kws):
    if mapping is _NOTHING:
        return kws
    if kws:
        return _Chain(kws, mapping)
    return mapping


class Template:
    """A string with $-placeholders."""

    delimiter = '$'
    idpattern = '[_a-zA-Z][_a-zA-Z0-9]*'
    braceidpattern = None
    flags = re.IGNORECASE
    pattern = None

    def __init__(self, template):
        self.template = template

    @classmethod
    def _compiled(cls):
        regex = cls.__dict__.get('_regex')
        if regex is None:
            if cls.pattern is not None:
                regex = re.compile(cls.pattern, cls.flags | re.VERBOSE)
            else:
                delim = re.escape(cls.delimiter)
                braced = cls.braceidpattern or cls.idpattern
                regex = re.compile(
                    delim + '(?:(?P<escaped>' + delim + ')|(?P<named>' + cls.idpattern
                    + ')|\\{(?P<braced>' + braced + ')\\}|(?P<invalid>))', cls.flags)
            cls._regex = regex
        return regex

    def _invalid(self, match):
        index = match.start('invalid')
        lines = self.template[:index].splitlines(True)
        if not lines:
            column = 1
            line = 1
        else:
            column = index - len(''.join(lines[:-1]))
            line = len(lines)
        raise ValueError('Invalid placeholder in string: line %d, col %d' % (line, column))

    def substitute(self, mapping=_NOTHING, /, **kws):
        mapping = _mapping(mapping, kws)
        regex = self._compiled()

        def convert(match):
            name = match.group('named') or match.group('braced')
            if name is not None:
                return str(mapping[name])
            if match.group('escaped') is not None:
                return self.delimiter
            if match.group('invalid') is not None:
                self._invalid(match)
            raise ValueError('Unrecognized named group in pattern', regex)

        return regex.sub(convert, self.template)

    def safe_substitute(self, mapping=_NOTHING, /, **kws):
        mapping = _mapping(mapping, kws)
        regex = self._compiled()

        def convert(match):
            name = match.group('named') or match.group('braced')
            if name is not None:
                try:
                    return str(mapping[name])
                except KeyError:
                    return match.group()
            if match.group('escaped') is not None:
                return self.delimiter
            if match.group('invalid') is not None:
                return match.group()
            raise ValueError('Unrecognized named group in pattern', regex)

        return regex.sub(convert, self.template)

    def is_valid(self):
        for match in self._compiled().finditer(self.template):
            if match.group('invalid') is not None:
                return False
        return True

    def get_identifiers(self):
        found = []
        for match in self._compiled().finditer(self.template):
            name = match.group('named') or match.group('braced')
            if name is not None and name not in found:
                found.append(name)
        return found


def _parse_field(text, i):
    """Read a replacement field that starts after '{' at index i."""
    size = len(text)
    start = i
    c = ''
    end = ''
    while i < size:
        c = text[i]
        i += 1
        if c == '{':
            raise ValueError("unexpected '{' in field name")
        if c == '[':
            while i < size and text[i] != ']':
                i += 1
        elif c == '}' or c == ':' or c == '!':
            end = c
            break
    if not end:
        raise ValueError("expected '}' before end of string")
    name = text[start:i - 1]
    conversion = None
    if end == '!':
        if i >= size:
            raise ValueError('end of string while looking for conversion specifier')
        conversion = text[i]
        i += 1
        if i < size:
            c = text[i]
            i += 1
            if c == '}':
                return name, '', conversion, i
            if c != ':':
                raise ValueError("expected ':' after conversion specifier")
    elif end == '}':
        return name, '', conversion, i
    start = i
    depth = 1
    while i < size:
        c = text[i]
        i += 1
        if c == '{':
            depth += 1
        elif c == '}':
            depth -= 1
            if not depth:
                return name, text[start:i - 1], conversion, i
    raise ValueError("unmatched '{' in format spec")


def _first_end(name):
    size = len(name)
    i = 0
    while i < size and name[i] != '.' and name[i] != '[':
        i += 1
    return i


def _steps(name, i):
    """The (is_attribute, key) steps of 'a.b[0]' after the first part."""
    size = len(name)
    while i < size:
        c = name[i]
        i += 1
        if c == '.':
            start = i
            while i < size and name[i] != '.' and name[i] != '[':
                i += 1
            key = name[start:i]
        elif c == '[':
            start = i
            while i < size and name[i] != ']':
                i += 1
            if i >= size:
                raise ValueError("Missing ']' in format string")
            key = name[start:i]
            i += 1
        else:
            raise ValueError("Only '.' or '[' may follow ']' in format field specifier")
        if not key:
            raise ValueError('Empty attribute in format string')
        if c == '[' and key.isdigit():
            key = int(key)
        yield c == '.', key


class Formatter:
    def format(self, format_string, /, *args, **kwargs):
        return self.vformat(format_string, args, kwargs)

    def vformat(self, format_string, args, kwargs):
        used_args = set()
        result, _ = self._vformat(format_string, args, kwargs, used_args, 2)
        self.check_unused_args(used_args, args, kwargs)
        return result

    def _vformat(self, format_string, args, kwargs, used_args, depth, auto_index=0):
        if depth < 0:
            raise ValueError('Max string recursion exceeded')
        result = []
        for literal, name, spec, conversion in self.parse(format_string):
            if literal:
                result.append(literal)
            if name is None:
                continue
            if name == '':
                if auto_index is False:
                    raise ValueError('cannot switch from manual field specification to automatic '
                                     'field numbering')
                name = str(auto_index) + name
                auto_index += 1
            elif name.isdigit():
                if auto_index:
                    raise ValueError('cannot switch from manual field specification to automatic '
                                     'field numbering')
                auto_index = False
            value, used = self.get_field(name, args, kwargs)
            used_args.add(used)
            value = self.convert_field(value, conversion)
            spec, auto_index = self._vformat(spec, args, kwargs, used_args, depth - 1, auto_index)
            result.append(self.format_field(value, spec))
        return ''.join(result), auto_index

    def get_value(self, key, args, kwargs):
        if isinstance(key, int):
            return args[key]
        return kwargs[key]

    def check_unused_args(self, used_args, args, kwargs):
        pass

    def format_field(self, value, format_spec):
        return format(value, format_spec)

    def convert_field(self, value, conversion):
        if conversion is None:
            return value
        if conversion == 's':
            return str(value)
        if conversion == 'r':
            return repr(value)
        if conversion == 'a':
            return ascii(value)
        raise ValueError('Unknown conversion specifier %s' % conversion)

    def parse(self, format_string):
        i = 0
        size = len(format_string)
        while i < size:
            start = i
            while i < size and format_string[i] != '{' and format_string[i] != '}':
                i += 1
            if i >= size:
                yield format_string[start:], None, None, None
                return
            brace = format_string[i]
            if i + 1 < size and format_string[i + 1] == brace:
                yield format_string[start:i + 1], None, None, None
                i += 2
                continue
            if brace == '}':
                raise ValueError("Single '}' encountered in format string")
            if i + 1 >= size:
                raise ValueError("Single '{' encountered in format string")
            literal = format_string[start:i]
            name, spec, conversion, i = _parse_field(format_string, i + 1)
            yield literal, name, spec, conversion

    def get_field(self, field_name, args, kwargs):
        end = _first_end(field_name)
        first = field_name[:end]
        if first.isdigit():
            first = int(first)
        value = self.get_value(first, args, kwargs)
        for is_attribute, key in _steps(field_name, end):
            value = getattr(value, key) if is_attribute else value[key]
        return value, first
