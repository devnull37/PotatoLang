"""A safe pickle with its own format: loading only rebuilds classes of already loaded modules."""
import builtins
import copyreg
import json
import sys

HIGHEST_PROTOCOL = 5
DEFAULT_PROTOCOL = 4
_MAGIC = b'PTLP1'


class PickleError(Exception):
    pass


class PicklingError(PickleError):
    pass


class UnpicklingError(PickleError):
    pass


_CONTAINERS = (list, tuple, dict, set, frozenset, str, bytes, bytearray, int, float)
_BUILTIN_VALUES = _CONTAINERS + (bool, complex, object, range, slice)
# library modules whose classes hold plain values only
_VALUE_MODULES = ('datetime', 'decimal', 'fractions', 'collections', 'uuid', 'pathlib', 'array', 'enum', 'types',
                  'ipaddress', 'argparse', 'statistics', 'random', 'dataclasses', 'configparser', 'string',
                  'zoneinfo', 'xml.etree.ElementTree')
_OPAQUE = ('generator', 'coroutine', 'async_generator', 'module', 'code', 'frame', 'memoryview', 'mappingproxy',
           'list_iterator', 'tuple_iterator', 'dict_keys', 'dict_values', 'dict_items', 'dict_keyiterator', 'map',
           'filter', 'zip', 'enumerate', 'str_iterator', 'iterator', 'range_iterator', 'set_iterator')


def _qualname(obj):
    return getattr(obj, '__qualname__', None) or obj.__name__


def _find(modules, module, qualname):
    """The object `qualname` of an already loaded module, or None."""
    found = builtins if module == 'builtins' else modules.get(module)
    for part in qualname.split('.'):
        if found is None or part.startswith('__'):
            return None
        found = getattr(found, part, None)
    return found


def _locate(modules, obj, name=None):
    qualname = name or _qualname(obj)
    if '<locals>' in qualname:
        raise AttributeError(f"Can't get local object '{qualname}'")
    module = getattr(obj, '__module__', None)
    for candidate in [module, '__main__', 'builtins'] + list(modules):
        if isinstance(candidate, str) and _find(modules, candidate, qualname) is obj:
            return [candidate, qualname]
    raise PicklingError(f"Can't pickle {obj!r}: it's not found as {module or '__main__'}.{qualname}")


def _defines(cls, name):
    """Whether a class other than a builtin one provides `name`."""
    for klass in cls.__mro__:
        if klass is object or klass.__module__ == 'builtins':
            continue
        if name in klass.__dict__:
            return True
    return False


def _slot_names(cls):
    names = []
    for klass in cls.__mro__:
        slots = klass.__dict__.get('__slots__', ())
        for name in (slots,) if isinstance(slots, str) else slots:
            if name in ('__dict__', '__weakref__'):
                continue
            if name.startswith('__') and not name.endswith('__'):
                name = f'_{klass.__name__.lstrip("_")}{name}'
            names.append(name)
    return names


def _state(obj):
    cls = type(obj)
    if _defines(cls, '__getstate__'):
        return obj.__getstate__()
    attrs = dict(obj.__dict__) if hasattr(obj, '__dict__') else {}
    slots = {name: getattr(obj, name) for name in _slot_names(cls) if hasattr(obj, name)}
    if slots:
        return (attrs or None, slots)
    return attrs or None


def _set_state(obj, state):
    if state is None:
        return
    if _defines(type(obj), '__setstate__'):
        obj.__setstate__(state)
        return
    slots = None
    if isinstance(state, tuple) and len(state) == 2:
        state, slots = state
    if state:
        if hasattr(obj, '__dict__'):
            obj.__dict__.update(state)
        else:
            for key, value in state.items():
                object.__setattr__(obj, key, value)
    if slots:
        for key, value in slots.items():
            object.__setattr__(obj, key, value)


class _Encoder:
    def __init__(self):
        self.memo = {}
        self.keep = []
        self.modules = sys.modules

    def remember(self, obj):
        self.memo[id(obj)] = len(self.memo)
        self.keep.append(obj)

    def all(self, items):
        return [self.encode(x) for x in items]

    def pairs(self, items):
        return [[self.encode(k), self.encode(v)] for k, v in items]

    def ref(self, obj, name=None):
        return _locate(self.modules, obj, name)

    def encode(self, obj):
        if obj is None or obj is True or obj is False:
            return obj
        cls = type(obj)
        if cls is int:
            return obj if -0x8000000000000000 <= obj <= 0x7fffffffffffffff else ['i', hex(obj)]
        if cls is float or cls is str:
            return obj
        n = self.memo.get(id(obj))
        if n is not None:
            return ['r', n]
        if cls is list:
            self.remember(obj)
            return ['l', self.all(obj)]
        if cls is dict:
            self.remember(obj)
            return ['d', self.pairs(obj.items())]
        if cls is set:
            self.remember(obj)
            return ['s', self.all(obj)]
        if cls is tuple or cls is frozenset:
            out = ['t' if cls is tuple else 'f', self.all(obj)]
            self.remember(obj)
            return out
        if cls is bytes or cls is bytearray:
            self.remember(obj)
            return ['b' if cls is bytes else 'a', obj.hex()]
        if cls is complex:
            return ['c', obj.real, obj.imag]
        if cls is range or cls is slice:
            return ['R' if cls is range else 'S', self.encode(obj.start), self.encode(obj.stop), self.encode(obj.step)]
        if obj is Ellipsis:
            return ['E']
        if obj is NotImplemented:
            return ['N']
        if isinstance(obj, type):
            if obj is type(None):
                return ['T', 'NoneType']
            return ['g'] + self.ref(obj)
        kind = cls.__name__
        if kind == 'function' or kind == 'builtin_function_or_method':
            return ['g'] + self.ref(obj)
        if kind in _OPAQUE:
            raise TypeError(f"cannot pickle '{kind}' object")
        module = cls.__module__
        if module == 'threading' or module == '_thread':
            raise TypeError(f"cannot pickle '_thread.{kind}' object")
        if kind == 'TextIOWrapper' or kind == '_io.TextIOWrapper':
            raise TypeError("cannot pickle 'TextIOWrapper' instances")
        return self.instance(obj, cls)

    def instance(self, obj, cls):
        kind = cls.__name__
        if cls.__module__ == 'collections' and kind in ('deque', 'defaultdict'):
            self.remember(obj)
            if kind == 'deque':
                return ['q', self.all(obj), obj.maxlen]
            slot = len(self.memo) - 1
            factory = obj.default_factory
            return ['D', self.encode(factory), self.pairs(obj.items()), slot]
        enum = sys.modules.get('enum')
        if enum is not None and isinstance(obj, enum.Enum):
            out = ['e', self.ref(cls), self.encode(obj.value), obj.name]
            self.remember(obj)
            return out
        np = sys.modules.get('numpy')
        if np is not None:
            if cls is np.ndarray:
                slot = len(self.memo)
                self.remember(obj)
                items = obj.ravel().tolist()
                self.keep.append(items)
                return ['A', obj.dtype.str, list(obj.shape), self.encode(items), slot]
            if isinstance(obj, np.generic):
                return ['M', obj.dtype.str, self.encode(obj.item())]
        reducer = copyreg.dispatch_table.get(cls)
        if reducer is None:
            if _defines(cls, '__reduce_ex__'):
                return self.reduced(obj, obj.__reduce_ex__(DEFAULT_PROTOCOL))
            if _defines(cls, '__reduce__'):
                return self.reduced(obj, obj.__reduce__())
        else:
            return self.reduced(obj, reducer(obj))
        ref = self.ref(cls)
        if isinstance(obj, BaseException):
            self.remember(obj)
            return ['x', ref, self.all(obj.args), self.encode(_state(obj))]
        base = None
        for candidate in (int, float, str, bytes, bytearray, tuple, list, dict, set, frozenset):
            if isinstance(obj, candidate):
                base = candidate
                break
        if base is None and ref[0] == 'builtins':
            raise TypeError(f"cannot pickle '{kind}' object")
        value = None
        new_args = None
        if _defines(cls, '__getnewargs_ex__'):
            new_args = obj.__getnewargs_ex__()
        elif _defines(cls, '__getnewargs__'):
            new_args = (obj.__getnewargs__(), {})
        if new_args is not None:
            new_args = self.encode(new_args)
        self.remember(obj)
        if base is int:
            value = self.encode(int.__add__(obj, 0))
        elif base is float:
            value = float.__add__(obj, 0.0)
        elif base is str:
            value = str.__str__(obj)
        elif base is bytes or base is bytearray:
            value = bytes(obj).hex()
        elif base is tuple or base is list or base is set or base is frozenset:
            value = self.all(obj)
        elif base is dict:
            value = self.pairs(obj.items())
        name = base.__name__ if base is not None else None
        return ['o', ref, name, value, self.encode(_state(obj)), new_args]

    def reduced(self, obj, value):
        if isinstance(value, str):
            return ['g'] + self.ref(obj, value)
        if not isinstance(value, tuple) or not 2 <= len(value) <= 6:
            raise PicklingError('__reduce__ must return a string or a tuple')
        value = value + (None,) * (6 - len(value))
        function, args, state, items, pairs = value[:5]
        special = None
        if function is copyreg.__newobj__:
            special, function, args = 'new', args[0], args[1:]
        elif function is copyreg._reconstructor:
            special, function, args = 'new', args[0], ()
        if not isinstance(function, type):
            raise PicklingError(f"Can't pickle {obj!r}: only classes can rebuild objects in the sandbox")
        ref = self.ref(function)
        encoded = self.all(args)
        slot = len(self.memo)
        self.remember(obj)
        return ['C', ref, encoded, special, self.encode(state), None if items is None else self.all(items),
                None if pairs is None else self.pairs(pairs), slot]


class _Decoder:
    def __init__(self):
        self.memo = []
        self.modules = sys.modules

    def lookup(self, ref):
        module, qualname = ref
        found = _find(self.modules, module, qualname)
        if found is None:
            raise AttributeError(f"Can't get attribute '{qualname}' on <module '{module}'>")
        return found

    def cls(self, ref):
        """A class that loading may instantiate."""
        found = self.lookup(ref)
        if isinstance(found, type):
            if found in _BUILTIN_VALUES or issubclass(found, BaseException):
                return found
            module = found.__module__
            if module == '__main__' or module in _VALUE_MODULES:
                return found
            if module != 'builtins' and getattr(self.modules.get(module), '__file__', None) is not None:
                return found
        raise UnpicklingError(f"global '{ref[0]}.{ref[1]}' is forbidden")

    def all(self, items):
        return [self.decode(x) for x in items]

    def slot(self, value=None):
        self.memo.append(value)
        return len(self.memo) - 1

    def decode(self, node):
        if not isinstance(node, list):
            return node
        tag = node[0]
        if tag == 'r':
            return self.memo[node[1]]
        if tag == 'i':
            return int(node[1], 16)
        if tag == 'l':
            out = []
            self.slot(out)
            for x in node[1]:
                out.append(self.decode(x))
            return out
        if tag == 'd':
            out = {}
            self.slot(out)
            for k, v in node[1]:
                key = self.decode(k)
                out[key] = self.decode(v)
            return out
        if tag == 's':
            out = set()
            self.slot(out)
            for x in node[1]:
                out.add(self.decode(x))
            return out
        if tag == 't' or tag == 'f':
            out = (tuple if tag == 't' else frozenset)(self.all(node[1]))
            self.slot(out)
            return out
        if tag == 'b' or tag == 'a':
            out = (bytes if tag == 'b' else bytearray).fromhex(node[1])
            self.slot(out)
            return out
        if tag == 'c':
            return complex(node[1], node[2])
        if tag == 'R' or tag == 'S':
            return (range if tag == 'R' else slice)(*self.all(node[1:]))
        if tag == 'E':
            return Ellipsis
        if tag == 'N':
            return NotImplemented
        if tag == 'T':
            return type(None)
        if tag == 'g':
            return self.lookup(node[1:])
        if tag == 'q':
            from collections import deque
            out = deque(maxlen=node[2])
            self.slot(out)
            for x in node[1]:
                out.append(self.decode(x))
            return out
        if tag == 'D':
            from collections import defaultdict
            out = defaultdict()
            self.slot(out)
            out.default_factory = self.decode(node[1])
            for k, v in node[2]:
                key = self.decode(k)
                out[key] = self.decode(v)
            return out
        if tag == 'e':
            cls = self.cls(node[1])
            value = self.decode(node[2])
            name = node[3]
            out = cls[name] if name is not None and name in cls.__members__ else cls(value)
            self.slot(out)
            return out
        if tag == 'x':
            cls = self.cls(node[1])
            at = self.slot()
            out = cls(*self.all(node[2]))
            self.memo[at] = out
            _set_state(out, self.decode(node[3]))
            return out
        if tag == 'o':
            return self.instance(node)
        if tag == 'A' or tag == 'M':
            import numpy as np
            if tag == 'M':
                return np.dtype(node[1]).type(self.decode(node[2]))
            at = self.slot()
            items = self.decode(node[3])
            if node[1] == '|O':
                out = np.empty(len(items), dtype=object)
                for i, item in enumerate(items):
                    out[i] = item
            else:
                out = np.array(items, dtype=node[1])
            out = self.memo[at] = out.reshape(node[2])
            return out
        if tag == 'C':
            return self.rebuilt(node)
        raise UnpicklingError(f'invalid load key, {tag!r}.')

    def instance(self, node):
        cls = self.cls(node[1])
        base, value, state = node[2], node[3], node[4]
        new_args = None if node[5] is None else self.decode(node[5])
        at = self.slot()
        base = None if base is None else getattr(builtins, base)
        if new_args is not None:
            obj = cls.__new__(cls, *new_args[0], **new_args[1])
        elif base is None:
            obj = object.__new__(cls)
        elif base is int:
            obj = int.__new__(cls, self.decode(value))
        elif base is float or base is str:
            obj = base.__new__(cls, value)
        elif base is bytes or base is bytearray:
            obj = base.__new__(cls, bytes.fromhex(value))
        elif base is tuple or base is frozenset:
            obj = base.__new__(cls, self.all(value))
        else:
            obj = base.__new__(cls)
        self.memo[at] = obj
        if base is list:
            for x in value:
                obj.append(self.decode(x))
        elif base is set:
            for x in value:
                obj.add(self.decode(x))
        elif base is dict:
            for k, v in value:
                key = self.decode(k)
                obj[key] = self.decode(v)
        _set_state(obj, self.decode(state))
        return obj

    def rebuilt(self, node):
        cls = self.cls(node[1])
        at = node[7]
        args = self.all(node[2])
        while len(self.memo) <= at:
            self.memo.append(None)
        obj = cls.__new__(cls, *args) if node[3] == 'new' else cls(*args)
        self.memo[at] = obj
        state = self.decode(node[4])
        if node[5] is not None:
            for x in node[5]:
                obj.append(self.decode(x))
        if node[6] is not None:
            for k, v in node[6]:
                key = self.decode(k)
                obj[key] = self.decode(v)
        _set_state(obj, state)
        return obj


def dumps(obj, protocol=None, *, fix_imports=True, buffer_callback=None):
    if protocol is not None and protocol > HIGHEST_PROTOCOL:
        raise ValueError(f'pickle protocol must be <= {HIGHEST_PROTOCOL}')
    text = json.dumps(_Encoder().encode(obj), separators=(',', ':'))
    body = text.encode('utf-8')
    return _MAGIC + len(body).to_bytes(8, 'big') + body


def _decode(body):
    try:
        node = json.loads(body.decode('utf-8'))
    except ValueError:
        raise UnpicklingError('pickle data was truncated')
    try:
        return _Decoder().decode(node)
    except (IndexError, KeyError, TypeError) as e:
        raise UnpicklingError(f'invalid pickle data: {e}')


def _length(head):
    if not head:
        raise EOFError('Ran out of input')
    if head[:5] != _MAGIC[:len(head)]:
        raise UnpicklingError(f'invalid load key, {chr(head[0])!r}.')
    if len(head) < 13:
        raise UnpicklingError('pickle data was truncated')
    return int.from_bytes(head[5:13], 'big')


def loads(data, *, fix_imports=True, encoding='ASCII', errors='strict', buffers=None):
    data = bytes(memoryview(data))
    size = _length(data[:13])
    if len(data) < 13 + size:
        raise UnpicklingError('pickle data was truncated')
    return _decode(data[13:13 + size])


def dump(obj, file, protocol=None, *, fix_imports=True, buffer_callback=None):
    file.write(dumps(obj, protocol))


def load(file, *, fix_imports=True, encoding='ASCII', errors='strict', buffers=None):
    size = _length(file.read(13))
    body = file.read(size)
    if len(body) < size:
        raise UnpicklingError('pickle data was truncated')
    return _decode(body)


class Pickler:
    def __init__(self, file, protocol=None, *, fix_imports=True, buffer_callback=None):
        self._file = file
        self._protocol = protocol

    def dump(self, obj):
        dump(obj, self._file, self._protocol)


class Unpickler:
    def __init__(self, file, *, fix_imports=True, encoding='ASCII', errors='strict', buffers=None):
        self._file = file

    def load(self):
        return load(self._file)
