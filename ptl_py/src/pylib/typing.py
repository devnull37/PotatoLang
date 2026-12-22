"""Type hints: the runtime objects behind annotations."""

import collections
import re
import sys
from abc import ABCMeta

TYPE_CHECKING = False

_Function = type(lambda: None)
_NoneType = type(None)


def _type_repr(obj):
    if isinstance(obj, type):
        if obj is Any:
            return 'typing.Any'
        module = getattr(obj, '__module__', 'builtins')
        if module == 'builtins':
            return obj.__qualname__
        return '%s.%s' % (module, obj.__qualname__)
    if obj is ...:
        return '...'
    if isinstance(obj, _Function):
        return obj.__name__
    if isinstance(obj, list):
        return '[%s]' % ', '.join([_type_repr(a) for a in obj])
    return repr(obj)


def _convert(param):
    if param is None:
        return _NoneType
    if isinstance(param, str):
        return ForwardRef(param)
    return param


def _tuple(params):
    return params if isinstance(params, tuple) else (params,)


def _type_variables(args, found):
    for a in args:
        if isinstance(a, (TypeVar, ParamSpec, TypeVarTuple)):
            if a not in found:
                found.append(a)
        elif isinstance(a, list):
            _type_variables(a, found)
        elif isinstance(a, _Alias):
            _type_variables(a.__parameters__, found)
    return found


def _substitute(arg, mapping):
    if isinstance(arg, (TypeVar, ParamSpec, TypeVarTuple)):
        return mapping.get(arg, arg)
    if isinstance(arg, list):
        return [_substitute(a, mapping) for a in arg]
    if isinstance(arg, _Alias) and arg.__parameters__:
        return arg[tuple([mapping.get(p, p) for p in arg.__parameters__])]
    return arg


class _Base:
    def __or__(self, other):
        return Union[self, other]

    def __ror__(self, other):
        return Union[other, self]


class ForwardRef(_Base):
    def __init__(self, arg, module=None):
        self.__forward_arg__ = arg
        self.__forward_module__ = module

    def __repr__(self):
        return 'ForwardRef(%r)' % self.__forward_arg__

    def __eq__(self, other):
        if not isinstance(other, ForwardRef):
            return NotImplemented
        return self.__forward_arg__ == other.__forward_arg__

    def __hash__(self):
        return hash(self.__forward_arg__)


class _Alias(_Base):
    """A subscripted type such as List[int]."""

    def __init__(self, origin, args, name=None, inst=True):
        self.__origin__ = origin
        self.__args__ = args
        self._name = name
        self._inst = inst
        if name is not None:
            self.__name__ = name
            self.__qualname__ = name
        elif isinstance(origin, type):
            self.__name__ = origin.__name__
            self.__qualname__ = origin.__qualname__
        self.__parameters__ = tuple(_type_variables(args, []))

    def _prefix(self):
        if self._name is not None:
            return 'typing.' + self._name
        return _type_repr(self.__origin__)

    def __repr__(self):
        if not self.__args__:
            return '%s[()]' % self._prefix()
        return '%s[%s]' % (self._prefix(), ', '.join([_type_repr(a) for a in self.__args__]))

    def __eq__(self, other):
        if not isinstance(other, _Alias):
            return NotImplemented
        return self.__origin__ is other.__origin__ and self.__args__ == other.__args__

    def __hash__(self):
        return hash((self.__origin__, tuple([tuple(a) if isinstance(a, list) else a
                                             for a in self.__args__])))

    def __call__(self, *args, **kwargs):
        if not self._inst:
            raise TypeError('Type %s cannot be instantiated; use %s() instead'
                            % (self._name, self.__origin__.__name__))
        result = self.__origin__(*args, **kwargs)
        try:
            result.__orig_class__ = self
        except Exception:
            pass
        return result

    def _rebuild(self, args):
        return _Alias(self.__origin__, args, self._name, self._inst)

    def __getitem__(self, params):
        parameters = self.__parameters__
        if not parameters:
            raise TypeError('%r is not a generic class' % self)
        params = tuple([_convert(p) for p in _tuple(params)])
        if len(params) != len(parameters):
            raise TypeError('Too %s arguments for %r; actual %d, expected %d'
                            % ('many' if len(params) > len(parameters) else 'few', self,
                               len(params), len(parameters)))
        mapping = dict(zip(parameters, params))
        return self._rebuild(tuple([_substitute(a, mapping) for a in self.__args__]))

    def __mro_entries__(self, bases):
        origin = self.__origin__
        if origin is Generic:
            for base in bases:
                if base is not self:
                    if isinstance(base, _Alias) and isinstance(base.__origin__, type):
                        if issubclass(base.__origin__, Generic):
                            return ()
                    elif isinstance(base, type) and issubclass(base, Generic):
                        return ()
        return (origin,)

    def __getattr__(self, name):
        if name.startswith('__') or name.startswith('_'):
            raise AttributeError(name)
        return getattr(self.__dict__['__origin__'], name)

    def __instancecheck__(self, obj):
        raise TypeError('Subscripted generics cannot be used with class and instance checks')

    def __subclasscheck__(self, cls):
        raise TypeError('Subscripted generics cannot be used with class and instance checks')


class _CallableAlias(_Alias):
    def __repr__(self):
        args = self.__args__
        params = args[:-1]
        if len(params) == 1 and (params[0] is ... or isinstance(params[0], ParamSpec)):
            head = _type_repr(params[0])
        else:
            head = '[%s]' % ', '.join([_type_repr(a) for a in params])
        return '%s[%s, %s]' % (self._prefix(), head, _type_repr(args[-1]))

    def _rebuild(self, args):
        return _CallableAlias(self.__origin__, args, self._name, self._inst)


class _UnionAlias(_Alias):
    def __repr__(self):
        args = self.__args__
        if len(args) == 2 and _NoneType in args:
            other = args[1] if args[0] is _NoneType else args[0]
            return 'typing.Optional[%s]' % _type_repr(other)
        return 'typing.Union[%s]' % ', '.join([_type_repr(a) for a in args])

    def __eq__(self, other):
        if not isinstance(other, _UnionAlias):
            if type(other).__name__ != 'UnionType':
                return NotImplemented
        others = other.__args__
        return len(self.__args__) == len(others) and all([a in others for a in self.__args__])

    def __hash__(self):
        return hash(frozenset(self.__args__))

    def _rebuild(self, args):
        return Union[args]

    def __instancecheck__(self, obj):
        return isinstance(obj, self.__args__)

    def __subclasscheck__(self, cls):
        return issubclass(cls, self.__args__)


class _LiteralAlias(_Alias):
    def __init__(self, origin, args):
        _Alias.__init__(self, origin, args, 'Literal', False)
        self.__parameters__ = ()

    def __repr__(self):
        return 'typing.Literal[%s]' % ', '.join([repr(a) for a in self.__args__])

    def __eq__(self, other):
        if not isinstance(other, _LiteralAlias):
            return NotImplemented
        mine = [(type(a), a) for a in self.__args__]
        theirs = [(type(a), a) for a in other.__args__]
        return len(mine) == len(theirs) and all([a in theirs for a in mine])

    def __hash__(self):
        return hash(frozenset(self.__args__))


class _AnnotatedAlias(_Alias):
    def __init__(self, origin, metadata):
        _Alias.__init__(self, origin, (origin,), 'Annotated', True)
        self.__metadata__ = metadata

    def __repr__(self):
        return 'typing.Annotated[%s, %s]' % (_type_repr(self.__origin__),
                                             ', '.join([repr(m) for m in self.__metadata__]))

    def __eq__(self, other):
        if not isinstance(other, _AnnotatedAlias):
            return NotImplemented
        return self.__origin__ == other.__origin__ and self.__metadata__ == other.__metadata__

    def __hash__(self):
        return hash((self.__origin__, self.__metadata__))

    def _rebuild(self, args):
        return _AnnotatedAlias(args[0], self.__metadata__)


class _Special(_Base):
    """An unsubscripted alias such as List."""

    def __init__(self, name, origin, count=1, inst=False, check=None):
        self._name = name
        self.__name__ = name
        self.__qualname__ = name
        self.__origin__ = origin
        self._count = count
        self._inst = inst
        self._check = check

    def __repr__(self):
        return 'typing.' + self._name

    def __getitem__(self, params):
        params = _tuple(params)
        name = self._name
        if name == 'Callable':
            if len(params) != 2:
                raise TypeError('Callable must be used as Callable[[arg, ...], result].')
            head, result = params
            if isinstance(head, (list, tuple)):
                args = tuple([_convert(a) for a in head]) + (_convert(result),)
            else:
                args = (head, _convert(result))
            return _CallableAlias(self.__origin__, args, name, False)
        args = tuple([_convert(p) for p in params])
        count = self._count
        if count >= 0 and len(args) != count:
            if name == 'Generator' and 0 < len(args) < 3:
                args = args + (_NoneType,) * (3 - len(args))
            elif name == 'AsyncGenerator' and len(args) == 1:
                args = args + (_NoneType,)
            elif name.endswith('ContextManager') and len(args) == 1:
                args = args + (bool | None,)
            else:
                raise TypeError('Too %s arguments for %r; actual %d, expected %d'
                                % ('many' if len(args) > count else 'few', self, len(args), count))
        return _Alias(self.__origin__, args, name, self._inst)

    def __call__(self, *args, **kwargs):
        if not self._inst:
            if self.__origin__.__module__ == 'collections.abc':
                raise TypeError("Type %s cannot be instantiated; use %s() instead"
                                % (self._name, self.__origin__.__name__))
            raise TypeError('Type %s cannot be instantiated; use %s() instead'
                            % (self._name, self.__origin__.__name__))
        return self.__origin__(*args, **kwargs)

    def __mro_entries__(self, bases):
        if getattr(self.__origin__, '_typing_stub', False):
            return (Generic,) if not any([b is Generic for b in bases]) else ()
        return (self.__origin__,)

    def __instancecheck__(self, obj):
        if self._check is not None:
            return self._check(obj)
        return isinstance(obj, self.__origin__)

    def __subclasscheck__(self, cls):
        return issubclass(cls, self.__origin__)


class _Form(_Base):
    """Optional, Union, Literal and the other special forms."""

    def __init__(self, name, build=None):
        self._name = name
        self.__name__ = name
        self.__qualname__ = name
        self._build = build

    def __repr__(self):
        return 'typing.' + self._name

    def __getitem__(self, params):
        if self._build is None:
            raise TypeError('%r is not subscriptable' % self)
        return self._build(self, params)

    def __call__(self, *args, **kwargs):
        raise TypeError('Cannot instantiate %r' % self)


def _build_union(form, params):
    params = _tuple(params)
    if not params:
        raise TypeError('Cannot take a Union of no types.')
    found = []
    for p in params:
        p = _convert(p)
        if isinstance(p, _UnionAlias) or type(p).__name__ == 'UnionType':
            parts = p.__args__
        else:
            parts = (p,)
        for part in parts:
            if part not in found:
                found.append(part)
    if len(found) == 1:
        return found[0]
    return _UnionAlias(Union, tuple(found))


def _build_optional(form, param):
    if isinstance(param, tuple):
        raise TypeError('typing.Optional requires a single type. Got %r.' % (param,))
    return Union[param, None]


def _build_literal(form, params):
    values = []
    seen = []
    for p in _tuple(params):
        for value in (p.__args__ if isinstance(p, _LiteralAlias) else (p,)):
            key = (type(value), value)
            if key not in seen:
                seen.append(key)
                values.append(value)
    return _LiteralAlias(form, tuple(values))


def _build_single(form, param):
    if isinstance(param, tuple):
        raise TypeError('%r accepts only single type. Got %r.' % (form, param))
    return _Alias(form, (_convert(param),), form._name, False)


def _build_annotated(form, params):
    if not isinstance(params, tuple) or len(params) < 2:
        raise TypeError('Annotated[...] should be used with at least two arguments '
                        '(a type and an annotation).')
    origin = _convert(params[0])
    metadata = tuple(params[1:])
    if isinstance(origin, _AnnotatedAlias):
        metadata = origin.__metadata__ + metadata
        origin = origin.__origin__
    return _AnnotatedAlias(origin, metadata)


Union = _Form('Union', _build_union)
Optional = _Form('Optional', _build_optional)
Literal = _Form('Literal', _build_literal)
ClassVar = _Form('ClassVar', _build_single)
Final = _Form('Final', _build_single)
Required = _Form('Required', _build_single)
NotRequired = _Form('NotRequired', _build_single)
ReadOnly = _Form('ReadOnly', _build_single)
Unpack = _Form('Unpack', _build_single)
TypeGuard = _Form('TypeGuard', _build_single)
TypeIs = _Form('TypeIs', _build_single)
Concatenate = _Form('Concatenate', _build_single)
Annotated = _Form('Annotated', _build_annotated)
Self = _Form('Self')
NoReturn = _Form('NoReturn')
Never = _Form('Never')
LiteralString = _Form('LiteralString')
TypeAlias = _Form('TypeAlias')


class _AnyMeta(type):
    def __repr__(cls):
        return 'typing.Any'


class Any(metaclass=_AnyMeta):
    def __new__(cls, *args, **kwargs):
        if cls is Any:
            raise TypeError('Any cannot be instantiated')
        return object.__new__(cls)


class NoDefaultType:
    __module__ = 'builtins'

    def __new__(cls):
        return NoDefault

    def __repr__(self):
        return 'typing.NoDefault'

    def __reduce__(self):
        return 'NoDefault'


NoDefault = object.__new__(NoDefaultType)


class TypeVar(_Base):
    def __init__(self, name, *constraints, bound=None, covariant=False, contravariant=False,
                 infer_variance=False, default=NoDefault):
        if len(constraints) == 1:
            raise TypeError('A single constraint is not allowed')
        if constraints and bound is not None:
            raise TypeError('Constraints cannot be combined with bound=.')
        self.__name__ = name
        self.__constraints__ = constraints
        self.__bound__ = bound
        self.__covariant__ = covariant
        self.__contravariant__ = contravariant
        self.__infer_variance__ = infer_variance
        self.__default__ = default

    def has_default(self):
        return self.__default__ is not NoDefault

    def __repr__(self):
        if self.__infer_variance__:
            return self.__name__
        prefix = '+' if self.__covariant__ else '-' if self.__contravariant__ else '~'
        return prefix + self.__name__


class TypeAliasType(_Base):
    """The value of a `type` statement, made on first use."""

    def __init__(self, name, value, *, type_params=()):
        self.__name__ = name
        self.__type_params__ = type_params
        self._value = value
        self._thunk = None

    @property
    def __value__(self):
        if self._thunk is not None:
            self._value = self._thunk(*self.__type_params__)
            self._thunk = None
        return self._value

    def __repr__(self):
        return self.__name__

    def __getitem__(self, params):
        if not self.__type_params__:
            raise TypeError('Only generic type aliases are subscriptable')
        return _Alias(self, params if isinstance(params, tuple) else (params,))


def _alias(thunk):
    code = thunk.__code__
    params = tuple([TypeVar(n, infer_variance=True) for n in code.co_varnames[:code.co_argcount]])
    alias = TypeAliasType(thunk.__name__, None, type_params=params)
    alias._thunk = thunk
    return alias


class ParamSpecArgs:
    _part = 'args'

    def __init__(self, origin):
        self.__origin__ = origin

    def __eq__(self, other):
        return type(other) is type(self) and self.__origin__ is other.__origin__

    def __hash__(self):
        return hash((self._part, self.__origin__))

    def __repr__(self):
        return '%s.%s' % (self.__origin__.__name__, self._part)


class ParamSpecKwargs(ParamSpecArgs):
    _part = 'kwargs'


class ParamSpec(TypeVar):
    @property
    def args(self):
        return ParamSpecArgs(self)

    @property
    def kwargs(self):
        return ParamSpecKwargs(self)


class TypeVarTuple(_Base):
    def __init__(self, name):
        self.__name__ = name

    def __repr__(self):
        return self.__name__

    def __iter__(self):
        yield Unpack[self]


AnyStr = TypeVar('AnyStr', bytes, str)


class Generic:
    def __class_getitem__(cls, params):
        args = tuple([_convert(p) for p in _tuple(params)])
        if cls is Generic or cls is Protocol:
            for a in args:
                if not isinstance(a, (TypeVar, ParamSpec, TypeVarTuple, _Alias)):
                    raise TypeError('Parameters to %s[...] must all be type variables or '
                                    'parameter specification variables.' % cls.__name__)
        return _Alias(cls, args)


_IGNORED = frozenset(['__module__', '__dict__', '__doc__', '__weakref__', '__annotations__',
                      '__init__', '__new__', '__qualname__', '__firstlineno__',
                      '__static_attributes__', '__orig_bases__', '__parameters__', '__slots__',
                      '__subclasshook__', '__class_getitem__', '__abstractmethods__',
                      '__classcell__', '__hash__', '__type_params__', '_is_protocol',
                      '_is_runtime_protocol', '_abc_registry', '_abc_subclasses', '_abc_impl'])

Protocol = None


def _protocol_members(cls):
    members = []
    for base in cls.__mro__:
        if base is Protocol or base is Generic or base is object:
            continue
        names = list(base.__dict__) + list(base.__dict__.get('__annotations__', {}))
        for name in names:
            if name not in _IGNORED and name not in members:
                members.append(name)
    return members


class _ProtocolMeta(ABCMeta):
    def __new__(mcls, name, bases, ns):
        cls = super().__new__(mcls, name, bases, ns)
        cls._is_protocol = Protocol is None or Protocol in bases
        return cls

    def __call__(cls, *args, **kwargs):
        if cls._is_protocol:
            raise TypeError('Protocols cannot be instantiated')
        return super().__call__(*args, **kwargs)

    def _check_usable(cls):
        if not cls.__dict__.get('_is_runtime_protocol'):
            raise TypeError('Instance and class checks can only be used with '
                            '@runtime_checkable protocols')

    def __instancecheck__(cls, obj):
        if cls in type(obj).__mro__:
            return True
        if not cls._is_protocol:
            return False
        cls._check_usable()
        for name in _protocol_members(cls):
            if not hasattr(obj, name):
                return False
            if getattr(obj, name) is None and callable(getattr(cls, name, None)):
                return False
        return True

    def __subclasscheck__(cls, sub):
        if cls in sub.__mro__:
            return True
        if not cls._is_protocol:
            return False
        cls._check_usable()
        members = _protocol_members(cls)
        data = [repr(n) for n in members if not callable(getattr(cls, n, None))]
        if data:
            raise TypeError("Protocols with non-method members don't support issubclass()."
                            ' Non-method members: %s.' % ', '.join(data))
        return all([hasattr(sub, name) for name in members])


class Protocol(Generic, metaclass=_ProtocolMeta):
    pass


def runtime_checkable(cls):
    if not getattr(cls, '_is_protocol', False):
        raise TypeError('@runtime_checkable can be only applied to protocol classes, got %r' % cls)
    cls._is_runtime_protocol = True
    return cls


runtime = runtime_checkable


@runtime_checkable
class SupportsInt(Protocol):
    def __int__(self):
        pass


@runtime_checkable
class SupportsFloat(Protocol):
    def __float__(self):
        pass


@runtime_checkable
class SupportsComplex(Protocol):
    def __complex__(self):
        pass


@runtime_checkable
class SupportsBytes(Protocol):
    def __bytes__(self):
        pass


@runtime_checkable
class SupportsIndex(Protocol):
    def __index__(self):
        pass


@runtime_checkable
class SupportsAbs(Protocol):
    def __abs__(self):
        pass


@runtime_checkable
class SupportsRound(Protocol):
    def __round__(self, ndigits=0):
        pass


class NewType(_Base):
    def __init__(self, name, tp):
        self.__name__ = name
        self.__qualname__ = name
        self.__supertype__ = tp
        self.__module__ = '__main__'

    def __call__(self, value):
        return value

    def __repr__(self):
        return '%s.%s' % (self.__module__, self.__qualname__)


class IO:
    pass


class TextIO(IO):
    pass


class BinaryIO(IO):
    pass


def _abc_class(name):
    abc = getattr(collections, 'abc', None)
    found = getattr(abc, name, None) if abc is not None else None
    if found is not None:
        return found
    cls = type(name, (), {})
    cls.__module__ = 'collections.abc'
    cls._typing_stub = True
    return cls


def _has(name):
    return lambda obj: hasattr(type(obj), name)


def _abc(name, count=1, check=None):
    return _Special(name, _abc_class(name), count, False, check)


List = _Special('List', list)
Dict = _Special('Dict', dict, 2)
Set = _Special('Set', set)
FrozenSet = _Special('FrozenSet', frozenset)
Tuple = _Special('Tuple', tuple, -1)
Type = _Special('Type', type)
Text = str

# made on first use: they need collections.abc
_LATE = {
    'Deque': lambda: _Special('Deque', collections.deque, 1, True),
    'DefaultDict': lambda: _Special('DefaultDict', collections.defaultdict, 2, True),
    'OrderedDict': lambda: _Special('OrderedDict', getattr(collections, 'OrderedDict', dict), 2, True),
    'Counter': lambda: _Special('Counter', collections.Counter, 1, True),
    'ChainMap': lambda: _Special('ChainMap', getattr(collections, 'ChainMap', dict), 2, True),
    'Callable': lambda: _abc('Callable', -1, callable),
    'Hashable': lambda: _abc('Hashable', 0, lambda obj: type(obj).__hash__ is not None),
    'Sized': lambda: _abc('Sized', 0, _has('__len__')),
    'Iterable': lambda: _abc('Iterable', 1, _has('__iter__')),
    'Iterator': lambda: _abc('Iterator', 1, _has('__next__')),
    'Reversible': lambda: _abc('Reversible', 1, _has('__reversed__')),
    'Container': lambda: _abc('Container', 1, _has('__contains__')),
    'Collection': lambda: _abc('Collection', 1, lambda o: all([hasattr(type(o), n) for n in
                                                  ('__len__', '__iter__', '__contains__')])),
    'Sequence': lambda: _abc('Sequence', 1, lambda o: isinstance(o, (list, tuple, str, range, bytes,
                                                        bytearray))),
    'MutableSequence': lambda: _abc('MutableSequence', 1, lambda o: isinstance(o, (list, bytearray))),
    'AbstractSet': lambda: _Special('AbstractSet', _abc_class('Set'), 1, False,
                       lambda o: isinstance(o, (set, frozenset))),
    'MutableSet': lambda: _abc('MutableSet', 1, lambda o: isinstance(o, set)),
    'Mapping': lambda: _abc('Mapping', 2, lambda o: isinstance(o, dict) or hasattr(o, 'keys')),
    'MutableMapping': lambda: _abc('MutableMapping', 2, lambda o: isinstance(o, dict)),
    'MappingView': lambda: _abc('MappingView'),
    'KeysView': lambda: _abc('KeysView'),
    'ItemsView': lambda: _abc('ItemsView', 2),
    'ValuesView': lambda: _abc('ValuesView'),
    'Generator': lambda: _abc('Generator', 3, _has('send')),
    'Awaitable': lambda: _abc('Awaitable', 1, _has('__await__')),
    'Coroutine': lambda: _abc('Coroutine', 3, lambda o: hasattr(o, 'send') and hasattr(o, '__await__')),
    'AsyncIterable': lambda: _abc('AsyncIterable', 1, _has('__aiter__')),
    'AsyncIterator': lambda: _abc('AsyncIterator', 1, _has('__anext__')),
    'AsyncGenerator': lambda: _abc('AsyncGenerator', 2, _has('asend')),
    'ContextManager': lambda: _abc('ContextManager', 2, _has('__enter__')),
    'AsyncContextManager': lambda: _abc('AsyncContextManager', 2, _has('__aenter__')),
    'Pattern': lambda: _Special('Pattern', getattr(re, 'Pattern', str)),
    'Match': lambda: _Special('Match', getattr(re, 'Match', str)),
}


def __getattr__(name):
    make = _LATE.get(name)
    if make is None:
        raise AttributeError(f"module 'typing' has no attribute {name!r}")
    value = globals()[name] = make()
    return value


__all__ = '''
    Annotated Any Callable ClassVar Concatenate Final ForwardRef Generic Literal Optional
    ParamSpec Protocol Tuple Type TypeVar TypeVarTuple Union AbstractSet Container
    ContextManager Hashable ItemsView Iterable Iterator KeysView Mapping MappingView
    MutableMapping MutableSequence MutableSet Sequence Sized ValuesView Awaitable
    AsyncIterator AsyncIterable Coroutine Collection AsyncGenerator AsyncContextManager
    Reversible SupportsAbs SupportsBytes SupportsComplex SupportsFloat SupportsIndex
    SupportsInt SupportsRound ChainMap Counter Deque Dict DefaultDict List OrderedDict Set
    FrozenSet NamedTuple TypedDict Generator BinaryIO IO Match Pattern TextIO AnyStr
    assert_type assert_never cast clear_overloads dataclass_transform final get_args
    get_origin get_overloads get_protocol_members get_type_hints is_protocol is_typeddict
    LiteralString Never NewType no_type_check no_type_check_decorator NoDefault NoReturn
    NotRequired overload override ParamSpecArgs ParamSpecKwargs ReadOnly Required
    reveal_type runtime_checkable Self Text TYPE_CHECKING TypeAlias TypeGuard TypeIs
    TypeAliasType Unpack
'''.split()


def __dir__():
    return sorted({*globals(), *_LATE})


_NAMEDTUPLE_FORBIDDEN = frozenset(['__new__', '__init__', '__slots__', '__getnewargs__', '_fields',
                                   '_field_defaults', '_make', '_replace', '_asdict', '_source'])
_NAMEDTUPLE_SKIPPED = frozenset(['__module__', '__name__', '__annotations__', '__qualname__',
                                 '__firstlineno__', '__static_attributes__', '__classcell__',
                                 '__orig_bases__'])


def _namedtuple(name, annotations, defaults, module):
    cls = collections.namedtuple(name, list(annotations), defaults=defaults, module=module)
    cls.__annotations__ = annotations
    return cls


class _NamedTupleMeta(type):
    def __new__(mcls, name, bases, ns):
        if '_typing_root' in ns:
            return super().__new__(mcls, name, bases, ns)
        annotations = {}
        defaults = []
        defaulted = []
        for field, tp in ns.get('__annotations__', {}).items():
            annotations[field] = _NoneType if tp is None else tp
            if field in ns:
                defaults.append(ns[field])
                defaulted.append(field)
            elif defaulted:
                raise TypeError('Non-default namedtuple field %s cannot follow default field%s %s'
                                % (field, 's' if len(defaulted) > 1 else '', ', '.join(defaulted)))
        cls = _namedtuple(name, annotations, defaults, ns.get('__module__', '__main__'))
        if '__qualname__' in ns:
            cls.__qualname__ = ns['__qualname__']
        for key, value in ns.items():
            if key in _NAMEDTUPLE_FORBIDDEN:
                raise AttributeError('Cannot overwrite NamedTuple attribute ' + key)
            if key not in _NAMEDTUPLE_SKIPPED and key not in annotations:
                setattr(cls, key, value)
        if Generic in bases:
            cls.__class_getitem__ = classmethod(lambda c, p: _Alias(c, _tuple(p)))
        return cls


class _NamedTupleRoot(metaclass=_NamedTupleMeta):
    _typing_root = True


class _NamedTupleForm:
    def __call__(self, typename, fields=None, **kwargs):
        if fields is None:
            fields = list(kwargs.items())
        elif kwargs:
            raise TypeError('Either list of fields or keywords can be provided to NamedTuple, '
                            'not both')
        annotations = {}
        for name, tp in fields:
            annotations[name] = _NoneType if tp is None else tp
        return _namedtuple(typename, annotations, (), '__main__')

    def __mro_entries__(self, bases):
        return (_NamedTupleRoot,)

    def __repr__(self):
        return 'typing.NamedTuple'


NamedTuple = _NamedTupleForm()


class _TypedDictMeta(type):
    def __new__(mcls, name, bases, ns, total=True):
        if '_typing_root' in ns:
            return super().__new__(mcls, name, bases, ns)
        annotations = {}
        required = set()
        optional = set()
        for base in bases:
            if isinstance(base, _TypedDictMeta) and '__required_keys__' in base.__dict__:
                annotations.update(base.__annotations__)
                required.update(base.__required_keys__)
                optional.update(base.__optional_keys__)
        for key, tp in ns.get('__annotations__', {}).items():
            text = tp if isinstance(tp, str) else repr(tp) if isinstance(tp, _Alias) else ''
            if text.startswith('typing.'):
                text = text[7:]
            is_required = total
            if text.startswith('Required['):
                is_required = True
            elif text.startswith('NotRequired['):
                is_required = False
            annotations[key] = _NoneType if tp is None else tp
            if is_required:
                required.add(key)
                optional.discard(key)
            else:
                optional.add(key)
                required.discard(key)
        cls = super().__new__(mcls, name, (dict,), ns)
        cls.__annotations__ = annotations
        cls.__required_keys__ = frozenset(required)
        cls.__optional_keys__ = frozenset(optional)
        cls.__total__ = total
        return cls

    def __call__(cls, *args, **kwargs):
        return dict(*args, **kwargs)

    def __instancecheck__(cls, obj):
        raise TypeError('TypedDict does not support instance and class checks')

    def __subclasscheck__(cls, other):
        raise TypeError('TypedDict does not support instance and class checks')


class _TypedDictRoot(metaclass=_TypedDictMeta):
    _typing_root = True


class _TypedDictForm:
    def __call__(self, typename, fields=None, *, total=True):
        ns = {'__annotations__': dict(fields or {}), '__module__': '__main__'}
        return _TypedDictMeta(typename, (), ns, total=total)

    def __mro_entries__(self, bases):
        return (_TypedDictRoot,)

    def __repr__(self):
        return 'typing.TypedDict'


TypedDict = _TypedDictForm()


def cast(typ, val):
    return val


def assert_type(val, typ):
    return val


def assert_never(arg):
    text = repr(arg)
    if len(text) > 100:
        text = text[:100] + '...'
    raise AssertionError('Expected code to be unreachable, but got: %s' % text)


def reveal_type(obj):
    print('Runtime type is %r' % type(obj).__name__, file=sys.stderr)
    return obj


def _overload_stub(*args, **kwds):
    raise NotImplementedError(
        'You should not call an overloaded function. A series of @overload-decorated functions '
        'outside a stub module should always be followed by an implementation that is not '
        '@overload-ed.')


_overloads = {}


def _overload_key(func):
    func = getattr(func, '__func__', func)
    return getattr(func, '__module__', None), getattr(func, '__qualname__', None)


def overload(func):
    _overloads.setdefault(_overload_key(func), []).append(func)
    return _overload_stub


def get_overloads(func):
    return list(_overloads.get(_overload_key(func), ()))


def clear_overloads():
    _overloads.clear()


def _mark(obj, name):
    try:
        setattr(obj, name, True)
    except (AttributeError, TypeError):
        pass
    return obj


def final(obj):
    return _mark(obj, '__final__')


def override(method):
    return _mark(method, '__override__')


def no_type_check(obj):
    return _mark(obj, '__no_type_check__')


def no_type_check_decorator(decorator):
    return lambda *args, **kwargs: no_type_check(decorator(*args, **kwargs))


def is_protocol(tp):
    return (isinstance(tp, type) and getattr(tp, '_is_protocol', False) and tp is not Protocol)


def get_protocol_members(tp):
    if not is_protocol(tp):
        raise TypeError('%r is not a Protocol' % (tp,))
    return frozenset(_protocol_members(tp))


def dataclass_transform(**kwargs):
    return lambda obj: obj


def _resolve(value, namespace):
    if value is None:
        return _NoneType
    if isinstance(value, ForwardRef):
        value = value.__forward_arg__
    if not isinstance(value, str):
        return value
    if value == 'None':
        return _NoneType
    if namespace is not None and value in namespace:
        return namespace[value]
    builtin = {'int': int, 'str': str, 'float': float, 'bool': bool, 'bytes': bytes,
               'list': list, 'dict': dict, 'set': set, 'tuple': tuple, 'object': object,
               'complex': complex, 'frozenset': frozenset, 'type': type}
    if value in builtin:
        return builtin[value]
    if value.isidentifier():
        found = getattr(sys.modules.get('__main__'), value, None)
        if found is not None:
            return found
    return value


def _strip_annotated(tp):
    if isinstance(tp, _AnnotatedAlias):
        return _strip_annotated(tp.__origin__)
    if isinstance(tp, _Alias) and not isinstance(tp, _LiteralAlias):
        args = tuple([_strip_annotated(a) for a in tp.__args__])
        return tp if args == tp.__args__ else tp._rebuild(args)
    return tp


def get_type_hints(obj, globalns=None, localns=None, include_extras=False):
    namespace = dict(globalns or {})
    namespace.update(localns or {})
    hints = {}
    if isinstance(obj, type):
        for base in obj.__mro__[::-1]:
            for name, value in base.__dict__.get('__annotations__', {}).items():
                hints[name] = _resolve(value, namespace)
    else:
        annotations = getattr(obj, '__annotations__', None)
        if annotations is None:
            if not callable(obj):
                raise TypeError('%r is not a module, class, method, or function.' % (obj,))
            annotations = {}
        for name, value in annotations.items():
            hints[name] = _resolve(value, namespace)
    if include_extras:
        return hints
    return {name: _strip_annotated(tp) for name, tp in hints.items()}


def get_origin(tp):
    if isinstance(tp, _AnnotatedAlias):
        return Annotated
    if isinstance(tp, (_Alias, _Special, ParamSpecArgs)):
        return tp.__origin__
    if tp is Generic:
        return Generic
    if type(tp).__name__ == 'UnionType':
        return type(tp)
    return getattr(tp, '__origin__', None)


def get_args(tp):
    if isinstance(tp, _AnnotatedAlias):
        return (tp.__origin__,) + tp.__metadata__
    if isinstance(tp, _CallableAlias):
        args = tp.__args__
        if len(args) == 2 and (args[0] is ... or isinstance(args[0], ParamSpec)):
            return args
        return (list(args[:-1]), args[-1])
    if isinstance(tp, _Special):
        return ()
    return getattr(tp, '__args__', ())


def is_typeddict(tp):
    return isinstance(tp, _TypedDictMeta)
