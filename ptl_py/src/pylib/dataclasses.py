"""Data classes."""

__all__ = ['dataclass', 'field', 'Field', 'FrozenInstanceError', 'InitVar', 'KW_ONLY', 'MISSING',
           'fields', 'asdict', 'astuple', 'replace', 'is_dataclass', 'make_dataclass']


class FrozenInstanceError(AttributeError):
    pass


class _MISSING_TYPE:
    pass


MISSING = _MISSING_TYPE()


class _KW_ONLY_TYPE:
    pass


KW_ONLY = _KW_ONLY_TYPE()


class _Kind:
    def __init__(self, name):
        self.name = name

    def __repr__(self):
        return self.name


_FIELD = _Kind('_FIELD')
_FIELD_CLASSVAR = _Kind('_FIELD_CLASSVAR')
_FIELD_INITVAR = _Kind('_FIELD_INITVAR')


class InitVar:
    def __init__(self, type):
        self.type = type

    def __repr__(self):
        t = self.type
        name = t.__name__ if isinstance(t, type(InitVar)) else repr(t)
        return 'dataclasses.InitVar[%s]' % name

    def __class_getitem__(cls, item):
        return InitVar(item)


class mappingproxy(dict):
    def __repr__(self):
        return 'mappingproxy(%s)' % dict.__repr__(self)

    def __setitem__(self, key, value):
        raise TypeError("'mappingproxy' object does not support item assignment")


_EMPTY_METADATA = mappingproxy()


class Field:
    def __init__(self, default, default_factory, init, repr, hash, compare, metadata, kw_only):
        self.name = None
        self.type = None
        self.default = default
        self.default_factory = default_factory
        self.init = init
        self.repr = repr
        self.hash = hash
        self.compare = compare
        self.metadata = _EMPTY_METADATA if metadata is None else mappingproxy(metadata)
        self.kw_only = kw_only
        self._field_type = None

    def __repr__(self):
        return ('Field(name=%r,type=%r,default=%r,default_factory=%r,init=%r,repr=%r,hash=%r,'
                'compare=%r,metadata=%r,kw_only=%r,_field_type=%r)'
                % (self.name, self.type, self.default, self.default_factory, self.init, self.repr,
                   self.hash, self.compare, self.metadata, self.kw_only, self._field_type))


def field(*, default=MISSING, default_factory=MISSING, init=True, repr=True, hash=None,
          compare=True, metadata=None, kw_only=MISSING):
    if default is not MISSING and default_factory is not MISSING:
        raise ValueError('cannot specify both default and default_factory')
    return Field(default, default_factory, init, repr, hash, compare, metadata, kw_only)


class _Params:
    def __init__(self, init, repr, eq, order, unsafe_hash, frozen, match_args, kw_only, slots):
        self.init = init
        self.repr = repr
        self.eq = eq
        self.order = order
        self.unsafe_hash = unsafe_hash
        self.frozen = frozen
        self.match_args = match_args
        self.kw_only = kw_only
        self.slots = slots


def _annotation_is(annotation, names):
    if isinstance(annotation, str):
        head = annotation.split('[', 1)[0].strip()
    elif isinstance(annotation, type):
        return False
    else:
        head = repr(annotation).split('[', 1)[0]
    return head in names


def _name_list(names):
    quoted = [repr(n) for n in names]
    if len(quoted) == 1:
        return quoted[0]
    if len(quoted) == 2:
        return quoted[0] + ' and ' + quoted[1]
    return ', '.join(quoted[:-1]) + ', and ' + quoted[-1]


def _missing_error(function, names, kind):
    return TypeError('%s() missing %d required %s argument%s: %s'
                     % (function, len(names), kind, '' if len(names) == 1 else 's', _name_list(names)))


def _make_init(cls, all_fields, std, kwonly, frozen):
    function = cls.__qualname__ + '.__init__'
    positional = tuple([f.name for f in std])
    npos = len(positional)
    valid = set(positional)
    valid.update([f.name for f in kwonly])
    required = tuple([f.name for f in std
                      if f.default is MISSING and f.default_factory is MISSING])
    required_kw = tuple([f.name for f in kwonly
                         if f.default is MISSING and f.default_factory is MISSING])
    plan = []
    initvars = []
    for f in all_fields:
        if f._field_type is _FIELD_INITVAR:
            initvars.append((f.name, f.default))
        elif f._field_type is _FIELD:
            if f.init:
                if f.default_factory is MISSING:
                    plan.append((f.name, 0, f.default))
                else:
                    plan.append((f.name, 1, f.default_factory))
            elif f.default_factory is not MISSING:
                plan.append((f.name, 2, f.default_factory))
    initvars = tuple(initvars)
    post = hasattr(cls, '__post_init__')
    setter = object.__setattr__ if frozen else setattr
    simple = (not initvars and not kwonly and len(plan) == npos
              and positional == tuple([p[0] for p in plan]))

    def __init__(*args, **kwargs):
        if simple and not kwargs and len(args) == npos + 1:
            obj = args[0]
            i = 1
            for name in positional:
                setter(obj, name, args[i])
                i += 1
            if post:
                obj.__post_init__()
            return
        if not args:
            raise _missing_error(function, ['self'], 'positional')
        obj = args[0]
        given = len(args) - 1
        values = dict(zip(positional, args[1:]))
        if kwargs:
            for name in kwargs:
                if name not in valid:
                    raise TypeError('%s() got an unexpected keyword argument %r' % (function, name))
                if name in values:
                    raise TypeError('%s() got multiple values for argument %r' % (function, name))
                values[name] = kwargs[name]
        if given > npos:
            low = len(required) + 1
            high = npos + 1
            takes = str(high) if low == high else 'from %d to %d' % (low, high)
            plural = '' if low == high == 1 else 's'
            extra = len([f for f in kwonly if f.name in kwargs])
            if extra:
                got = '%d positional arguments (and %d keyword-only argument%s) were' % (
                    given + 1, extra, '' if extra == 1 else 's')
            else:
                got = '%d were' % (given + 1)
            raise TypeError('%s() takes %s positional argument%s but %s given'
                            % (function, takes, plural, got))
        for name in required:
            if name not in values:
                raise _missing_error(function, [n for n in required if n not in values],
                                     'positional')
        for name in required_kw:
            if name not in values:
                raise _missing_error(function, [n for n in required_kw if n not in values],
                                     'keyword-only')
        for name, kind, default in plan:
            if kind == 0:
                value = values[name] if name in values else default
            elif kind == 1:
                value = values[name] if name in values else default()
            else:
                value = default()
            setter(obj, name, value)
        if post:
            obj.__post_init__(*[values[n] if n in values else d for n, d in initvars])

    return __init__


def _make_repr(names):
    running = set()

    def __repr__(self):
        key = id(self)
        if key in running:
            return '...'
        running.add(key)
        try:
            body = ', '.join([name + '=' + repr(getattr(self, name)) for name in names])
            return self.__class__.__qualname__ + '(' + body + ')'
        finally:
            running.discard(key)

    __repr__._generated = True
    return __repr__


def _make_eq(names):
    def __eq__(self, other):
        if self is other:
            return True
        if other.__class__ is self.__class__:
            result = True
            for name in names:
                result = getattr(self, name) == getattr(other, name)
                if not result:
                    break
            return result
        return NotImplemented

    return __eq__


def _make_order(names):
    def values(obj):
        return tuple([getattr(obj, n) for n in names])

    def __lt__(self, other):
        if other.__class__ is self.__class__:
            return values(self) < values(other)
        return NotImplemented

    def __le__(self, other):
        if other.__class__ is self.__class__:
            return values(self) <= values(other)
        return NotImplemented

    def __gt__(self, other):
        if other.__class__ is self.__class__:
            return values(self) > values(other)
        return NotImplemented

    def __ge__(self, other):
        if other.__class__ is self.__class__:
            return values(self) >= values(other)
        return NotImplemented

    return (('__lt__', __lt__), ('__le__', __le__), ('__gt__', __gt__), ('__ge__', __ge__))


def _make_hash(names):
    def __hash__(self):
        return hash(tuple([getattr(self, n) for n in names]))

    return __hash__


def _make_frozen(cls, names):
    def __setattr__(self, name, value):
        if type(self) is cls or name in names:
            raise FrozenInstanceError('cannot assign to field %r' % name)
        object.__setattr__(self, name, value)

    def __delattr__(self, name):
        if type(self) is cls or name in names:
            raise FrozenInstanceError('cannot delete field %r' % name)
        object.__delattr__(self, name)

    return (('__setattr__', __setattr__), ('__delattr__', __delattr__))


def _install(cls, name, function):
    """Set a generated method unless the class body has its own."""
    if name in cls.__dict__:
        return True
    function.__name__ = name
    function.__qualname__ = cls.__qualname__ + '.' + name
    setattr(cls, name, function)
    return False


def _get_field(cls, name, annotation, default_kw_only):
    default = getattr(cls, name, MISSING)
    if isinstance(default, Field):
        f = default
    else:
        f = field(default=default)
    f.name = name
    f.type = annotation
    f._field_type = _FIELD
    if _annotation_is(annotation, ('ClassVar', 'typing.ClassVar')):
        f._field_type = _FIELD_CLASSVAR
    elif (annotation is InitVar or isinstance(annotation, InitVar)
          or (isinstance(annotation, str)
              and _annotation_is(annotation, ('InitVar', 'dataclasses.InitVar')))):
        f._field_type = _FIELD_INITVAR
    if f._field_type is not _FIELD:
        if f.default_factory is not MISSING:
            raise TypeError('field %s cannot have a default factory' % name)
    if f._field_type is _FIELD_CLASSVAR:
        if f.kw_only is not MISSING:
            raise TypeError('field %s specifies kw_only' % name)
    elif f.kw_only is MISSING:
        f.kw_only = default_kw_only
    if f._field_type is _FIELD and f.default is not MISSING and type(f.default).__hash__ is None:
        raise ValueError('mutable default %s for field %s is not allowed: use default_factory'
                         % (type(f.default), f.name))
    return f


def _process(cls, params):
    collected = {}
    frozen_base = None
    for base in cls.__mro__[-1:0:-1]:
        base_fields = base.__dict__.get('__dataclass_fields__')
        if base_fields is not None:
            collected.update(base_fields)
            frozen_base = bool(frozen_base) or base.__dataclass_params__.frozen
    annotations = cls.__dict__.get('__annotations__', {})
    default_kw_only = params.kw_only
    seen_marker = False
    own = []
    for name, annotation in list(annotations.items()):
        if annotation is KW_ONLY or (isinstance(annotation, str)
                                     and annotation in ('KW_ONLY', 'dataclasses.KW_ONLY')):
            if seen_marker:
                raise TypeError('%r is KW_ONLY, but KW_ONLY has already been specified' % name)
            seen_marker = True
            default_kw_only = True
            continue
        f = _get_field(cls, name, annotation, default_kw_only)
        collected[name] = f
        own.append(f)
    for name, value in list(cls.__dict__.items()):
        if isinstance(value, Field) and name not in annotations:
            raise TypeError('%r is a field but has no type annotation' % name)
    for f in own:
        if isinstance(cls.__dict__.get(f.name), Field):
            if f.default is MISSING:
                delattr(cls, f.name)
            else:
                setattr(cls, f.name, f.default)
    if frozen_base is not None:
        if frozen_base and not params.frozen:
            raise TypeError('cannot inherit non-frozen dataclass from a frozen one')
        if not frozen_base and params.frozen:
            raise TypeError('cannot inherit frozen dataclass from a non-frozen one')
    cls.__dataclass_fields__ = collected
    cls.__dataclass_params__ = params
    all_fields = [f for f in collected.values() if f._field_type is not _FIELD_CLASSVAR]
    real = [f for f in all_fields if f._field_type is _FIELD]
    std = [f for f in all_fields if f.init and not f.kw_only]
    kwonly = [f for f in all_fields if f.init and f.kw_only]
    class_hash = cls.__dict__.get('__hash__', MISSING)
    explicit_hash = not (class_hash is MISSING or (class_hash is None and '__eq__' in cls.__dict__))
    if params.order and not params.eq:
        raise ValueError('eq must be true if order is true')
    if params.init:
        with_default = None
        for f in std:
            if f.default is not MISSING or f.default_factory is not MISSING:
                with_default = f
            elif with_default is not None:
                raise TypeError('non-default argument %r follows default argument %r'
                                % (f.name, with_default.name))
        _install(cls, '__init__', _make_init(cls, all_fields, std, kwonly, params.frozen))
    if params.repr:
        _install(cls, '__repr__', _make_repr(tuple([f.name for f in real if f.repr])))
    compared = tuple([f.name for f in real if f.compare])
    if params.eq:
        _install(cls, '__eq__', _make_eq(compared))
    if params.order:
        for name, function in _make_order(compared):
            if _install(cls, name, function):
                raise TypeError('Cannot overwrite attribute %s in class %s Consider using '
                                'functools.total_ordering' % (name, cls.__name__))
    if params.frozen:
        names = frozenset([f.name for f in real])
        for name, function in _make_frozen(cls, names):
            if _install(cls, name, function):
                raise TypeError('Cannot overwrite attribute %s in class %s' % (name, cls.__name__))
    hashed = tuple([f.name for f in real if (f.compare if f.hash is None else f.hash)])
    if params.unsafe_hash:
        if explicit_hash:
            raise TypeError('Cannot overwrite attribute __hash__ in class %s' % cls.__name__)
        cls.__hash__ = _make_hash(hashed)
    elif params.eq and not explicit_hash:
        cls.__hash__ = _make_hash(hashed) if params.frozen else None
    if params.match_args and '__match_args__' not in cls.__dict__:
        cls.__match_args__ = tuple([f.name for f in std])
    if '__replace__' not in cls.__dict__:
        cls.__replace__ = _replace
    if params.slots:
        if '__slots__' in cls.__dict__:
            raise TypeError('%s already specifies __slots__' % cls.__name__)
        cls.__slots__ = tuple([f.name for f in real])
    return cls


def dataclass(cls=None, /, *, init=True, repr=True, eq=True, order=False, unsafe_hash=False,
              frozen=False, match_args=True, kw_only=False, slots=False, weakref_slot=False):
    params = _Params(init, repr, eq, order, unsafe_hash, frozen, match_args, kw_only, slots)

    def wrap(cls):
        return _process(cls, params)

    if cls is None:
        return wrap
    return wrap(cls)


def is_dataclass(obj):
    cls = obj if isinstance(obj, type) else type(obj)
    return hasattr(cls, '__dataclass_fields__')


def _is_instance(obj):
    return hasattr(type(obj), '__dataclass_fields__')


def fields(class_or_instance):
    try:
        collected = class_or_instance.__dataclass_fields__
    except AttributeError:
        raise TypeError('must be called with a dataclass type or instance') from None
    return tuple([f for f in collected.values() if f._field_type is _FIELD])


_ATOMIC = (type(None), bool, int, float, str, bytes, complex)


def _deepcopy(obj, memo):
    cls = type(obj)
    if cls in _ATOMIC or isinstance(obj, type):
        return obj
    key = id(obj)
    if key in memo:
        return memo[key]
    hook = getattr(obj, '__deepcopy__', None)
    if hook is not None:
        return hook(memo)
    if cls is list:
        result = memo[key] = []
        for item in obj:
            result.append(_deepcopy(item, memo))
        return result
    if cls is dict:
        result = memo[key] = {}
        for k, v in obj.items():
            result[_deepcopy(k, memo)] = _deepcopy(v, memo)
        return result
    if cls is tuple or cls is set or cls is frozenset:
        result = memo[key] = cls([_deepcopy(item, memo) for item in obj])
        return result
    attributes = getattr(obj, '__dict__', None)
    if attributes is None or callable(obj):
        return obj
    try:
        result = object.__new__(cls)
    except TypeError:
        return obj
    memo[key] = result
    for k, v in attributes.items():
        object.__setattr__(result, k, _deepcopy(v, memo))
    return result


def _convert(obj, dict_factory, tuple_factory, memo):
    cls = type(obj)
    if cls in _ATOMIC:
        return obj
    if hasattr(cls, '__dataclass_fields__'):
        if tuple_factory is not None:
            return tuple_factory([_convert(getattr(obj, f.name), dict_factory, tuple_factory, memo)
                                  for f in fields(obj)])
        pairs = [(f.name, _convert(getattr(obj, f.name), dict_factory, tuple_factory, memo))
                 for f in fields(obj)]
        return dict_factory(pairs)
    if isinstance(obj, tuple) and hasattr(obj, '_fields'):
        return cls(*[_convert(v, dict_factory, tuple_factory, memo) for v in obj])
    if isinstance(obj, (list, tuple)):
        return cls([_convert(v, dict_factory, tuple_factory, memo) for v in obj])
    if isinstance(obj, dict):
        if hasattr(cls, 'default_factory'):
            result = cls(getattr(obj, 'default_factory'))
            for k, v in obj.items():
                key = _convert(k, dict_factory, tuple_factory, memo)
                result[key] = _convert(v, dict_factory, tuple_factory, memo)
            return result
        return cls([(_convert(k, dict_factory, tuple_factory, memo),
                     _convert(v, dict_factory, tuple_factory, memo)) for k, v in obj.items()])
    return _deepcopy(obj, memo)


def asdict(obj, *, dict_factory=dict):
    if not _is_instance(obj):
        raise TypeError('asdict() should be called on dataclass instances')
    return _convert(obj, dict_factory, None, {})


def astuple(obj, *, tuple_factory=tuple):
    if not _is_instance(obj):
        raise TypeError('astuple() should be called on dataclass instances')
    return _convert(obj, dict, tuple_factory, {})


def _replace(self, /, **changes):
    for f in self.__dataclass_fields__.values():
        if f._field_type is _FIELD_CLASSVAR:
            continue
        if not f.init:
            if f.name in changes:
                raise TypeError('field %s is declared with init=False, it cannot be specified '
                                'with replace()' % f.name)
            continue
        if f.name not in changes:
            if f._field_type is _FIELD_INITVAR and f.default is MISSING:
                raise TypeError('InitVar %r must be specified with replace()' % f.name)
            changes[f.name] = getattr(self, f.name)
    return self.__class__(**changes)


def replace(obj, /, **changes):
    if not _is_instance(obj):
        raise TypeError('replace() should be called on dataclass instances')
    return _replace(obj, **changes)


_KEYWORDS = frozenset(('False None True and as assert async await break class continue def del '
                       'elif else except finally for from global if import in is lambda nonlocal '
                       'not or pass raise return try while with yield').split())


def make_dataclass(cls_name, fields, *, bases=(), namespace=None, init=True, repr=True, eq=True,
                   order=False, unsafe_hash=False, frozen=False, match_args=True, kw_only=False,
                   slots=False, weakref_slot=False, module=None):
    ns = {} if namespace is None else dict(namespace)
    seen = set()
    annotations = {}
    defaults = {}
    for item in fields:
        if isinstance(item, str):
            name = item
            annotation = 'typing.Any'
        elif len(item) == 2:
            name, annotation = item
        elif len(item) == 3:
            name, annotation, value = item
            defaults[name] = value
        else:
            raise TypeError('Invalid field: %r' % (item,))
        if not isinstance(name, str) or not name.isidentifier():
            raise TypeError('Field names must be valid identifiers: %r' % (name,))
        if name in _KEYWORDS:
            raise TypeError('Field names must not be keywords: %r' % (name,))
        if name in seen:
            raise TypeError('Field name duplicated: %r' % (name,))
        seen.add(name)
        annotations[name] = annotation
    ns.update(defaults)
    ns['__annotations__'] = annotations
    ns['__module__'] = module or '__main__'
    cls = type(cls_name, bases, ns)
    return dataclass(cls, init=init, repr=repr, eq=eq, order=order, unsafe_hash=unsafe_hash,
                     frozen=frozen, match_args=match_args, kw_only=kw_only, slots=slots)
