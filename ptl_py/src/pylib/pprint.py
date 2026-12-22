"""Pretty printing of data structures."""

import collections
import re
import sys

__all__ = ['pprint', 'pformat', 'isreadable', 'isrecursive', 'saferepr', 'PrettyPrinter', 'pp']


def pprint(object, stream=None, indent=1, width=80, depth=None, *, compact=False,
           sort_dicts=True, underscore_numbers=False):
    PrettyPrinter(indent=indent, width=width, depth=depth, stream=stream, compact=compact,
                  sort_dicts=sort_dicts, underscore_numbers=underscore_numbers).pprint(object)


def pformat(object, indent=1, width=80, depth=None, *, compact=False, sort_dicts=True,
            underscore_numbers=False):
    return PrettyPrinter(indent=indent, width=width, depth=depth, compact=compact,
                         sort_dicts=sort_dicts,
                         underscore_numbers=underscore_numbers).pformat(object)


def pp(object, *args, sort_dicts=False, **kwargs):
    pprint(object, *args, sort_dicts=sort_dicts, **kwargs)


def saferepr(object):
    return PrettyPrinter()._safe_repr(object, {}, None, 0)[0]


def isreadable(object):
    return PrettyPrinter()._safe_repr(object, {}, None, 0)[1]


def isrecursive(object):
    return PrettyPrinter()._safe_repr(object, {}, None, 0)[2]


class _SafeKey:
    """Order keys even when their types cannot be compared."""

    def __init__(self, obj):
        self.obj = obj

    def __lt__(self, other):
        try:
            return self.obj < other.obj
        except TypeError:
            return (str(type(self.obj)), id(self.obj)) < (str(type(other.obj)), id(other.obj))


def _pair_key(pair):
    return _SafeKey(pair[0]), _SafeKey(pair[1])


def _sorted_keys(values):
    try:
        return sorted(values)
    except TypeError:
        return sorted(values, key=_SafeKey)


def _sorted_items(mapping):
    try:
        return sorted(mapping.items())
    except TypeError:
        return sorted(mapping.items(), key=_pair_key)


def _recursion(object):
    return '<Recursion on %s with id=%s>' % (type(object).__name__, id(object))


def _kind(cls, base):
    # defaultdict has a repr of its own
    if base is dict and issubclass(cls, collections.defaultdict):
        return False
    return cls is base or (issubclass(cls, base) and cls.__repr__ is base.__repr__)


class PrettyPrinter:
    def __init__(self, indent=1, width=80, depth=None, stream=None, *, compact=False,
                 sort_dicts=True, underscore_numbers=False):
        indent = int(indent)
        width = int(width)
        if indent < 0:
            raise ValueError('indent must be >= 0')
        if depth is not None and depth <= 0:
            raise ValueError('depth must be > 0')
        if not width:
            raise ValueError('width must be != 0')
        self._depth = depth
        self._indent = indent
        self._width = width
        self._stream = stream
        self._compact = bool(compact)
        self._sort_dicts = sort_dicts
        self._underscores = underscore_numbers

    def pprint(self, object):
        stream = self._stream if self._stream is not None else sys.stdout
        if stream is not None:
            stream.write(self.pformat(object) + '\n')

    def pformat(self, object):
        out = []
        self._format(object, out, 0, 0, {}, 0)
        return ''.join(out)

    def isrecursive(self, object):
        return self.format(object, {}, 0, 0)[2]

    def isreadable(self, object):
        _, readable, recursive = self.format(object, {}, 0, 0)
        return readable and not recursive

    def format(self, object, context, maxlevels, level):
        return self._safe_repr(object, context, maxlevels, level)

    def _repr(self, object, context, level):
        return self.format(object, context.copy(), self._depth, level)[0]

    def _format(self, object, out, indent, allowance, context, level):
        key = id(object)
        if key in context:
            out.append(_recursion(object))
            return
        rep = self._repr(object, context, level)
        if len(rep) > self._width - indent - allowance:
            method = self._formatter(object)
            if method is not None:
                context[key] = 1
                method(object, out, indent, allowance, context, level + 1)
                del context[key]
                return
        out.append(rep)

    def _formatter(self, object):
        cls = type(object)
        if _kind(cls, str):
            return self._pprint_str
        if _kind(cls, bytes):
            return self._pprint_bytes
        if _kind(cls, bytearray):
            return self._pprint_bytearray
        if _kind(cls, dict):
            return self._pprint_dict
        if _kind(cls, list):
            return self._pprint_list
        if _kind(cls, tuple):
            return self._pprint_tuple
        if _kind(cls, set) or _kind(cls, frozenset):
            return self._pprint_set
        if cls is collections.defaultdict:
            return self._pprint_default_dict
        if cls is collections.Counter:
            return self._pprint_counter
        if cls is getattr(collections, 'OrderedDict', None):
            return self._pprint_ordered_dict
        if cls is collections.deque:
            return self._pprint_deque
        if cls.__name__ in ('SimpleNamespace', 'namespace'):
            return self._pprint_namespace
        params = getattr(cls, '__dataclass_params__', None)
        if params is not None and params.repr and getattr(cls.__repr__, '_generated', False):
            return self._pprint_dataclass
        return None

    def _pprint_dict(self, object, out, indent, allowance, context, level):
        out.append('{')
        if self._indent > 1:
            out.append((self._indent - 1) * ' ')
        if len(object):
            items = _sorted_items(object) if self._sort_dicts else list(object.items())
            self._dict_items(items, out, indent, allowance + 1, context, level)
        out.append('}')

    def _dict_items(self, items, out, indent, allowance, context, level):
        indent += self._indent
        separator = ',\n' + ' ' * indent
        last = len(items) - 1
        for i, (key, value) in enumerate(items):
            rep = self._repr(key, context, level)
            out.append(rep)
            out.append(': ')
            self._format(value, out, indent + len(rep) + 2, allowance if i == last else 1,
                         context, level)
            if i != last:
                out.append(separator)

    def _pprint_list(self, object, out, indent, allowance, context, level):
        out.append('[')
        self._items(object, out, indent, allowance + 1, context, level)
        out.append(']')

    def _pprint_tuple(self, object, out, indent, allowance, context, level):
        end = ',)' if len(object) == 1 else ')'
        out.append('(')
        self._items(object, out, indent, allowance + len(end), context, level)
        out.append(end)

    def _pprint_set(self, object, out, indent, allowance, context, level):
        if not len(object):
            out.append(repr(object))
            return
        cls = type(object)
        if cls is set:
            out.append('{')
            end = '}'
        else:
            out.append(cls.__name__ + '({')
            end = '})'
            indent += len(cls.__name__) + 1
        self._items(_sorted_keys(object), out, indent, allowance + len(end), context, level)
        out.append(end)

    def _items(self, items, out, indent, allowance, context, level):
        indent += self._indent
        if self._indent > 1:
            out.append((self._indent - 1) * ' ')
        newline = ',\n' + ' ' * indent
        separator = ''
        width = limit = self._width - indent + 1
        items = list(items)
        last = len(items) - 1
        for i, item in enumerate(items):
            if i == last:
                limit -= allowance
                width -= allowance
            if self._compact:
                rep = self._repr(item, context, level)
                size = len(rep) + 2
                if width < size:
                    width = limit
                    if separator:
                        separator = newline
                if width >= size:
                    width -= size
                    out.append(separator)
                    separator = ', '
                    out.append(rep)
                    continue
            out.append(separator)
            separator = newline
            self._format(item, out, indent, allowance if i == last else 1, context, level)

    def _pprint_str(self, object, out, indent, allowance, context, level):
        if not len(object):
            out.append(repr(object))
            return
        lines = object.splitlines(True)
        if level == 1:
            indent += 1
            allowance += 1
        full = self._width - indent
        limit = full
        last = len(lines) - 1
        chunks = []
        rep = ''
        for i, line in enumerate(lines):
            rep = repr(line)
            if i == last:
                limit -= allowance
            if len(rep) <= limit:
                chunks.append(rep)
                continue
            parts = re.findall(r'\S*\s*', line)
            parts.pop()
            room = full
            current = ''
            for j, part in enumerate(parts):
                candidate = current + part
                if j == len(parts) - 1 and i == last:
                    room -= allowance
                if len(repr(candidate)) > room:
                    if current:
                        chunks.append(repr(current))
                    current = part
                else:
                    current = candidate
            if current:
                chunks.append(repr(current))
        if len(chunks) == 1:
            out.append(rep)
            return
        if level == 1:
            out.append('(')
        out.append(('\n' + ' ' * indent).join(chunks))
        if level == 1:
            out.append(')')

    def _bytes_chunks(self, data, width, allowance):
        # whole groups of four bytes on each line
        current = b''
        last = len(data) // 4 * 4
        for i in range(0, len(data), 4):
            part = bytes(data[i:i + 4])
            if i == last:
                width -= allowance
            if len(repr(current + part)) > width:
                if current:
                    yield repr(current)
                current = part
            else:
                current += part
        if current:
            yield repr(current)

    def _pprint_bytes(self, object, out, indent, allowance, context, level):
        if len(object) <= 4:
            out.append(repr(object))
            return
        parens = level == 1
        if parens:
            indent += 1
            allowance += 1
            out.append('(')
        out.append(('\n' + ' ' * indent).join(self._bytes_chunks(object, self._width - indent, allowance)))
        if parens:
            out.append(')')

    def _pprint_bytearray(self, object, out, indent, allowance, context, level):
        out.append('bytearray(')
        self._pprint_bytes(bytes(object), out, indent + 10, allowance + 1, context, level + 1)
        out.append(')')

    def _named_items(self, items, out, indent, allowance, context, level):
        separator = ',\n' + ' ' * indent
        last = len(items) - 1
        for i, (name, value) in enumerate(items):
            out.append(name)
            out.append('=')
            if id(value) in context:
                out.append('...')
            else:
                self._format(value, out, indent + len(name) + 1, allowance if i == last else 1,
                             context, level)
            if i != last:
                out.append(separator)

    def _pprint_dataclass(self, object, out, indent, allowance, context, level):
        name = type(object).__name__
        indent += len(name) + 1
        items = [(f.name, getattr(object, f.name)) for f in object.__dataclass_fields__.values()
                 if f.repr and repr(f._field_type) == '_FIELD']
        out.append(name + '(')
        self._named_items(items, out, indent, allowance, context, level)
        out.append(')')

    def _pprint_namespace(self, object, out, indent, allowance, context, level):
        cls = type(object)
        name = 'namespace' if cls.__name__ == 'SimpleNamespace' else cls.__name__
        indent += len(name) + 1
        out.append(name + '(')
        self._named_items(list(object.__dict__.items()), out, indent, allowance, context, level)
        out.append(')')

    def _pprint_default_dict(self, object, out, indent, allowance, context, level):
        if not len(object):
            out.append(repr(object))
            return
        factory = self._repr(object.default_factory, context, level)
        name = type(object).__name__
        indent += len(name) + 1
        out.append('%s(%s,\n%s' % (name, factory, ' ' * indent))
        self._pprint_dict(object, out, indent, allowance + 1, context, level)
        out.append(')')

    def _pprint_counter(self, object, out, indent, allowance, context, level):
        if not len(object):
            out.append(repr(object))
            return
        name = type(object).__name__
        out.append(name + '({')
        if self._indent > 1:
            out.append((self._indent - 1) * ' ')
        self._dict_items(object.most_common(), out, indent + len(name) + 1, allowance + 2, context,
                         level)
        out.append('})')

    def _pprint_ordered_dict(self, object, out, indent, allowance, context, level):
        if not len(object):
            out.append(repr(object))
            return
        name = type(object).__name__
        out.append(name + '(')
        self._format(list(object.items()), out, indent + len(name) + 1, allowance + 1, context,
                     level)
        out.append(')')

    def _pprint_deque(self, object, out, indent, allowance, context, level):
        if not len(object):
            out.append(repr(object))
            return
        name = type(object).__name__
        out.append(name + '(')
        indent += len(name) + 1
        out.append('[')
        if object.maxlen is None:
            self._items(object, out, indent, allowance + 2, context, level)
            out.append('])')
        else:
            self._items(object, out, indent, 2, context, level)
            rep = self._repr(object.maxlen, context, level)
            out.append('],\n%smaxlen=%s)' % (' ' * indent, rep))

    def _safe_repr(self, object, context, maxlevels, level):
        cls = type(object)
        if cls is str or cls is float or cls is bool or cls is bytes or object is None:
            return repr(object), True, False
        if cls is int:
            if self._underscores:
                return format(object, '_d'), True, False
            return repr(object), True, False
        if _kind(cls, dict):
            if not object:
                return '{}', True, False
            key = id(object)
            if maxlevels and level >= maxlevels:
                return '{...}', False, key in context
            if key in context:
                return _recursion(object), False, True
            context[key] = 1
            readable = True
            recursive = False
            parts = []
            items = _sorted_items(object) if self._sort_dicts else object.items()
            for k, v in items:
                key_rep, key_ok, key_rec = self.format(k, context, maxlevels, level + 1)
                value_rep, value_ok, value_rec = self.format(v, context, maxlevels, level + 1)
                parts.append(key_rep + ': ' + value_rep)
                readable = readable and key_ok and value_ok
                recursive = recursive or key_rec or value_rec
            del context[key]
            return '{%s}' % ', '.join(parts), readable, recursive
        is_list = issubclass(cls, list) and cls.__repr__ is list.__repr__
        if is_list or (issubclass(cls, tuple) and cls.__repr__ is tuple.__repr__):
            if is_list:
                if not object:
                    return '[]', True, False
                template = '[%s]'
            elif len(object) == 1:
                template = '(%s,)'
            else:
                if not object:
                    return '()', True, False
                template = '(%s)'
            key = id(object)
            if maxlevels and level >= maxlevels:
                return template % '...', False, key in context
            if key in context:
                return _recursion(object), False, True
            context[key] = 1
            readable = True
            recursive = False
            parts = []
            for item in object:
                rep, ok, rec = self.format(item, context, maxlevels, level + 1)
                parts.append(rep)
                readable = readable and ok
                recursive = recursive or rec
            del context[key]
            return template % ', '.join(parts), readable, recursive
        rep = repr(object)
        return rep, bool(rep) and not rep.startswith('<'), False
