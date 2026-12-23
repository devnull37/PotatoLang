"""Introspection: signatures, members and type checks."""
import enum
import functools
import sys

CO_VARARGS = 4
CO_VARKEYWORDS = 8
CO_GENERATOR = 32
CO_COROUTINE = 128
CO_ASYNC_GENERATOR = 512


def _kind(obj):
    return type(obj).__name__


def ismodule(obj):
    return _kind(obj) == 'module'


def isclass(obj):
    return isinstance(obj, type)


def ismethod(obj):
    return _kind(obj) == 'method'


def isfunction(obj):
    return _kind(obj) == 'function'


def isbuiltin(obj):
    return _kind(obj) == 'builtin_function_or_method'


def ismethoddescriptor(obj):
    return _kind(obj) in ('method_descriptor', 'wrapper_descriptor')


def isdatadescriptor(obj):
    if isclass(obj) or ismethod(obj) or isfunction(obj):
        return False
    return hasattr(type(obj), '__set__') or hasattr(type(obj), '__delete__')


def isroutine(obj):
    return isbuiltin(obj) or isfunction(obj) or ismethod(obj) or ismethoddescriptor(obj)


def isabstract(obj):
    return isclass(obj) and bool(getattr(obj, '__abstractmethods__', False))


def _flags(obj):
    while ismethod(obj):
        obj = obj.__func__
    while isinstance(obj, functools.partial):
        obj = obj.func
    code = getattr(obj, '__code__', None) if isfunction(obj) else None
    return 0 if code is None else code.co_flags


def isgeneratorfunction(obj):
    f = _flags(obj)
    return bool(f & CO_GENERATOR) and not f & (CO_COROUTINE | CO_ASYNC_GENERATOR)


def iscoroutinefunction(obj):
    f = _flags(obj)
    if getattr(obj, '_is_coroutine_marker', False):
        return True
    return bool(f & CO_COROUTINE) and not f & (CO_GENERATOR | CO_ASYNC_GENERATOR)


def isasyncgenfunction(obj):
    f = _flags(obj)
    return bool(f & CO_ASYNC_GENERATOR) or f & (CO_GENERATOR | CO_COROUTINE) == CO_GENERATOR | CO_COROUTINE


def isgenerator(obj):
    return _kind(obj) == 'generator'


def iscoroutine(obj):
    return _kind(obj) == 'coroutine'


def isasyncgen(obj):
    return _kind(obj) in ('async_generator', 'async_generator_object')


def isawaitable(obj):
    return iscoroutine(obj) or hasattr(type(obj), '__await__')


GEN_CREATED, GEN_RUNNING, GEN_SUSPENDED, GEN_CLOSED = 'GEN_CREATED', 'GEN_RUNNING', 'GEN_SUSPENDED', 'GEN_CLOSED'
CORO_CREATED, CORO_RUNNING, CORO_SUSPENDED, CORO_CLOSED = 'CORO_CREATED', 'CORO_RUNNING', 'CORO_SUSPENDED', 'CORO_CLOSED'


def getgeneratorstate(generator):
    if generator.gi_running:
        return GEN_RUNNING
    if generator.gi_suspended:
        return GEN_SUSPENDED
    return GEN_CLOSED if generator.gi_frame is None else GEN_CREATED


def getcoroutinestate(coroutine):
    if coroutine.cr_running:
        return CORO_RUNNING
    if coroutine.cr_suspended:
        return CORO_SUSPENDED
    return CORO_CLOSED if coroutine.cr_frame is None else CORO_CREATED


def iscode(obj):
    return _kind(obj) == 'code'


def isframe(obj):
    return _kind(obj) == 'frame'


def istraceback(obj):
    return _kind(obj) == 'traceback'


def getmembers(obj, predicate=None):
    out = []
    for name in sorted(set(dir(obj))):
        try:
            value = getattr(obj, name)
        except AttributeError:
            continue
        if predicate is None or predicate(value):
            out.append((name, value))
    return out


def getmro(cls):
    return cls.__mro__


def unwrap(func, *, stop=None):
    seen = [func]
    while hasattr(func, '__wrapped__'):
        if stop is not None and stop(func):
            break
        func = func.__wrapped__
        if any(func is x for x in seen):
            raise ValueError(f'wrapper loop when unwrapping {seen[0]!r}')
        seen.append(func)
    return func


def cleandoc(doc):
    lines = doc.expandtabs().split('\n')
    margin = None
    for line in lines[1:]:
        content = len(line.lstrip(' '))
        if content:
            indent = len(line) - content
            if margin is None or indent < margin:
                margin = indent
    lines[0] = lines[0].lstrip(' ')
    if margin is not None:
        lines[1:] = [line[margin:] for line in lines[1:]]
    while lines and not lines[-1]:
        lines.pop()
    while lines and not lines[0]:
        lines.pop(0)
    return '\n'.join(lines)


def getdoc(obj):
    doc = getattr(obj, '__doc__', None)
    if doc is None:
        if isclass(obj):
            for base in obj.__mro__:
                if base is not object and base.__dict__.get('__doc__') is not None:
                    doc = base.__dict__['__doc__']
                    break
        else:
            name = getattr(obj, '__name__', None)
            owner = None
            if ismethod(obj):
                owner = obj.__self__ if isclass(obj.__self__) else type(obj.__self__)
            elif isfunction(obj):
                path = obj.__qualname__.split('.')[:-1]
                if path and '<locals>' not in path:
                    owner = sys.modules.get(obj.__module__)
                    for part in path:
                        owner = getattr(owner, part, None)
            if isclass(owner):
                for base in owner.__mro__[1:]:
                    found = getattr(base.__dict__.get(name), '__doc__', None)
                    if base is not object and found is not None:
                        doc = found
                        break
    if not isinstance(doc, str):
        return None
    return cleandoc(doc)


def getcomments(obj):
    return None


def getsource(obj):
    raise OSError('could not get source code')


getsourcelines = getsource


def getfile(obj):
    raise TypeError(f'{obj!r} is a built-in {_kind(obj)}')


def getsourcefile(obj):
    return None


def getmodule(obj, _filename=None):
    if ismodule(obj):
        return obj
    module = getattr(obj, '__module__', None)
    return sys.modules.get(module) if module else None


def currentframe():
    return None


def stack(context=1):
    return []


trace = stack


def get_annotations(obj, *, globals=None, locals=None, eval_str=False):
    if isclass(obj):
        notes = obj.__dict__.get('__annotations__')
        space, near = getattr(sys.modules.get(obj.__module__), '__dict__', None), dict(vars(obj))
    elif ismodule(obj):
        notes, space, near = getattr(obj, '__annotations__', None), obj.__dict__, None
    elif callable(obj):
        notes, near = getattr(obj, '__annotations__', None), None
        inner = obj
        while True:
            if hasattr(inner, '__wrapped__'):
                inner = inner.__wrapped__
            elif isinstance(inner, functools.partial):
                inner = inner.func
            else:
                break
        space = getattr(inner, '__globals__', None)
    else:
        raise TypeError(f'{obj!r} is not a module, class, or callable.')
    if notes is None:
        return {}
    if not isinstance(notes, dict):
        raise ValueError(f'{obj!r}.__annotations__ is neither a dict nor None')
    if not eval_str:
        return dict(notes)
    if globals is None:
        globals = space
    if locals is None:
        locals = near
    params = getattr(obj, '__type_params__', ())
    if params:
        locals = {**{p.__name__: p for p in params}, **(locals or {})}
    return {name: eval(note, {} if globals is None else globals, locals) if isinstance(note, str) else note
            for name, note in notes.items()}


def formatannotation(annotation, base_module=None):
    if getattr(annotation, '__module__', None) == 'typing':
        return repr(annotation).replace('typing.', '')
    if _kind(annotation) in ('GenericAlias', '_GenericAlias'):
        return str(annotation)
    if isinstance(annotation, type):
        if annotation.__module__ in ('builtins', base_module):
            return annotation.__qualname__
        return annotation.__module__ + '.' + annotation.__qualname__
    return repr(annotation)


class _empty:
    pass


_void = object()


class _ParameterKind(enum.IntEnum):
    POSITIONAL_ONLY = 0
    POSITIONAL_OR_KEYWORD = 1
    VAR_POSITIONAL = 2
    KEYWORD_ONLY = 3
    VAR_KEYWORD = 4

    @property
    def description(self):
        return ('positional-only', 'positional or keyword', 'variadic positional', 'keyword-only',
                'variadic keyword')[self.value]

    def __str__(self):
        return self.name


class Parameter:
    POSITIONAL_ONLY = _ParameterKind.POSITIONAL_ONLY
    POSITIONAL_OR_KEYWORD = _ParameterKind.POSITIONAL_OR_KEYWORD
    VAR_POSITIONAL = _ParameterKind.VAR_POSITIONAL
    KEYWORD_ONLY = _ParameterKind.KEYWORD_ONLY
    VAR_KEYWORD = _ParameterKind.VAR_KEYWORD
    empty = _empty

    def __init__(self, name, kind, *, default=_empty, annotation=_empty):
        kind = _ParameterKind(kind)
        if default is not _empty and kind in (2, 4):
            raise ValueError(f'{kind.description} parameters cannot have default values')
        if not name.isidentifier():
            raise ValueError(f'{name!r} is not a valid parameter name')
        self._name = name
        self._kind = kind
        self._default = default
        self._annotation = annotation

    name = property(lambda self: self._name)
    kind = property(lambda self: self._kind)
    default = property(lambda self: self._default)
    annotation = property(lambda self: self._annotation)

    def replace(self, **changes):
        values = dict(name=self._name, kind=self._kind, default=self._default, annotation=self._annotation)
        values.update(changes)
        return type(self)(values.pop('name'), values.pop('kind'), **values)

    def __str__(self):
        text = self._name
        if self._annotation is not _empty:
            text = f'{text}: {formatannotation(self._annotation)}'
            if self._default is not _empty:
                text = f'{text} = {self._default!r}'
        elif self._default is not _empty:
            text = f'{text}={self._default!r}'
        if self._kind == 2:
            return '*' + text
        if self._kind == 4:
            return '**' + text
        return text

    def __repr__(self):
        return f'<{type(self).__name__} "{self}">'

    def __eq__(self, other):
        if self is other:
            return True
        if not isinstance(other, Parameter):
            return NotImplemented
        return (self._name, self._kind, self._default, self._annotation) == (
            other._name, other._kind, other._default, other._annotation)

    def __hash__(self):
        return hash((self._name, self._kind))


class _Parameters(dict):
    def __str__(self):
        inner = ', '.join([f'{k!r}: {v!r}' for k, v in self.items()])
        return 'OrderedDict({%s})' % inner

    def __repr__(self):
        return f'mappingproxy({self})'


class BoundArguments:
    def __init__(self, signature, arguments):
        self.arguments = arguments
        self._signature = signature

    signature = property(lambda self: self._signature)

    @property
    def args(self):
        args = []
        for name, p in self._signature.parameters.items():
            if p.kind in (3, 4) or name not in self.arguments:
                break
            if p.kind == 2:
                args.extend(self.arguments[name])
            else:
                args.append(self.arguments[name])
        return tuple(args)

    @property
    def kwargs(self):
        kwargs = {}
        started = False
        for name, p in self._signature.parameters.items():
            if not started:
                if p.kind in (3, 4):
                    started = True
                elif name not in self.arguments:
                    started = True
                    continue
            if not started or name not in self.arguments:
                continue
            if p.kind == 4:
                kwargs.update(self.arguments[name])
            else:
                kwargs[name] = self.arguments[name]
        return kwargs

    def apply_defaults(self):
        values = {}
        for name, p in self._signature.parameters.items():
            if name in self.arguments:
                values[name] = self.arguments[name]
            elif p.default is not _empty:
                values[name] = p.default
            elif p.kind == 2:
                values[name] = ()
            elif p.kind == 4:
                values[name] = {}
        self.arguments = values

    def __eq__(self, other):
        if not isinstance(other, BoundArguments):
            return NotImplemented
        return self.signature == other.signature and self.arguments == other.arguments

    def __repr__(self):
        inner = ', '.join([f'{name}={value!r}' for name, value in self.arguments.items()])
        return f'<{type(self).__name__} ({inner})>'


class Signature:
    empty = _empty

    def __init__(self, parameters=None, *, return_annotation=_empty):
        self._parameters = _Parameters()
        last, seen_default = 0, False
        for p in parameters or ():
            if p.kind < last:
                raise ValueError(f'wrong parameter order: {_ParameterKind(last).description} parameter before '
                                 f'{p.kind.description} parameter')
            if p.kind in (0, 1):
                if p.default is not _empty:
                    seen_default = True
                elif seen_default:
                    raise ValueError('non-default argument follows default argument')
            if p.name in self._parameters:
                raise ValueError(f'duplicate parameter name: {p.name!r}')
            last = p.kind
            self._parameters[p.name] = p
        self._return_annotation = return_annotation

    parameters = property(lambda self: self._parameters)
    return_annotation = property(lambda self: self._return_annotation)

    @classmethod
    def from_callable(cls, obj, *, follow_wrapped=True, globals=None, locals=None, eval_str=False):
        return signature(obj, follow_wrapped=follow_wrapped, globals=globals, locals=locals, eval_str=eval_str)

    def replace(self, *, parameters=_void, return_annotation=_void):
        if parameters is _void:
            parameters = self._parameters.values()
        if return_annotation is _void:
            return_annotation = self._return_annotation
        return type(self)(parameters, return_annotation=return_annotation)

    def __eq__(self, other):
        if not isinstance(other, Signature):
            return NotImplemented
        return (list(self._parameters.values()), self._return_annotation) == (
            list(other._parameters.values()), other._return_annotation)

    def __hash__(self):
        return hash((tuple(self._parameters.values()), self._return_annotation))

    def __str__(self):
        out = []
        slash, star = False, True
        for p in self._parameters.values():
            if p.kind == 0:
                slash = True
            elif slash:
                out.append('/')
                slash = False
            if p.kind == 2:
                star = False
            elif p.kind == 3 and star:
                out.append('*')
                star = False
            out.append(str(p))
        if slash:
            out.append('/')
        text = f"({', '.join(out)})"
        if self._return_annotation is not _empty:
            text += f' -> {formatannotation(self._return_annotation)}'
        return text

    def __repr__(self):
        return f'<{type(self).__name__} {self}>'

    def bind(self, *args, **kwargs):
        return self._bind(args, kwargs, False)

    def bind_partial(self, *args, **kwargs):
        return self._bind(args, kwargs, True)

    def _bind(self, args, kwargs, partial):
        values = {}
        params = list(self._parameters.values())
        args = list(args)
        i = 0
        used = 0
        while used < len(args):
            if i >= len(params) or params[i].kind in (3, 4):
                raise TypeError('too many positional arguments')
            p = params[i]
            if p.kind == 2:
                values[p.name] = tuple(args[used:])
                used = len(args)
            else:
                if p.name in kwargs and p.kind != 0:
                    raise TypeError(f'multiple values for argument {p.name!r}')
                values[p.name] = args[used]
                used += 1
            i += 1
        extra = None
        if i < len(params) and not partial:
            p = params[i]
            if p.kind in (0, 1, 3) and p.default is _empty and p.name not in kwargs:
                word = 'keyword-only ' if p.kind == 3 else ''
                raise TypeError(f'missing a required {word}argument: {p.name!r}')
        for p in params[i:]:
            if p.kind == 4:
                extra = p
                continue
            if p.kind == 2:
                continue
            if p.name in kwargs and p.kind != 0:
                values[p.name] = kwargs.pop(p.name)
            elif not partial and p.default is _empty:
                if p.kind == 0 and p.name in kwargs:
                    raise TypeError(f'{p.name!r} parameter is positional only, but was passed as a keyword')
                raise TypeError(f'missing a required argument: {p.name!r}')
        if kwargs:
            if extra is None:
                raise TypeError(f'got an unexpected keyword argument {next(iter(kwargs))!r}')
            values[extra.name] = kwargs
        return BoundArguments(self, values)


def _from_function(func, globals=None, locals=None, eval_str=False):
    code = func.__code__
    names = code.co_varnames
    npos, nonly, nkw = code.co_argcount, code.co_posonlyargcount, code.co_kwonlyargcount
    defaults = func.__defaults__ or ()
    kwdefaults = func.__kwdefaults__ or {}
    notes = get_annotations(func, globals=globals, locals=locals, eval_str=eval_str)
    first = npos - len(defaults)
    params = []

    def add(name, kind, default=_empty):
        params.append(Parameter(name, kind, default=default, annotation=notes.get(name, _empty)))

    for i in range(npos):
        add(names[i], 0 if i < nonly else 1, defaults[i - first] if i >= first else _empty)
    extra = npos + nkw
    if code.co_flags & CO_VARARGS:
        add(names[extra], 2)
        extra += 1
    for name in names[npos:npos + nkw]:
        add(name, 3, kwdefaults.get(name, _empty))
    if code.co_flags & CO_VARKEYWORDS:
        add(names[extra], 4)
    return Signature(params, return_annotation=notes.get('return', _empty))


def _skip_first(sig):
    params = list(sig.parameters.values())
    if not params or params[0].kind in (3, 4):
        raise ValueError('invalid method signature')
    if params[0].kind != 2:
        params = params[1:]
    return sig.replace(parameters=params)


def _from_partial(obj, how):
    sig = signature(obj.func, **how)
    try:
        bound = sig.bind_partial(*obj.args, **(obj.keywords or {})).arguments
    except TypeError as e:
        raise ValueError(f'partial object {obj!r} has incorrect arguments') from e
    params = []
    used = len(obj.args)
    keyword_only = False
    for name, p in sig.parameters.items():
        if p.kind in (0, 1) and used > 0:
            used -= 1
            continue
        if obj.keywords and name in obj.keywords:
            keyword_only = True
            p = p.replace(kind=3, default=obj.keywords[name])
        elif keyword_only and p.kind == 1:
            p = p.replace(kind=3)
        elif p.kind == 2 and keyword_only:
            continue
        params.append(p)
    params.sort(key=lambda p: p.kind)
    return sig.replace(parameters=params)


def _from_class(cls, how):
    meta = type(cls)
    if meta is not type:
        for klass in meta.__mro__:
            if klass is type:
                break
            if '__call__' in klass.__dict__:
                return _skip_first(signature(klass.__dict__['__call__'], **how))
    for klass in cls.__mro__:
        if klass is object or klass.__module__ == 'builtins':
            break
        new = klass.__dict__.get('__new__')
        init = klass.__dict__.get('__init__')
        if new is not None:
            return _skip_first(signature(getattr(new, '__func__', new), **how))
        if init is not None:
            return _skip_first(signature(init, **how))
    if cls.__mro__[-2].__module__ == 'builtins' and len(cls.__mro__) > 1 and cls.__mro__[-2] is not object:
        base = [k for k in cls.__mro__ if k.__module__ == 'builtins']
        if base[0] is not object:
            raise ValueError(f'no signature found for builtin type {cls!r}')
    return Signature()


def signature(obj, *, follow_wrapped=True, globals=None, locals=None, eval_str=False):
    how = dict(follow_wrapped=follow_wrapped, globals=globals, locals=locals, eval_str=eval_str)
    if not callable(obj):
        raise TypeError(f'{obj!r} is not a callable object')
    if ismethod(obj):
        return _skip_first(signature(obj.__func__, **how))
    if follow_wrapped:
        obj = unwrap(obj, stop=lambda f: hasattr(f, '__signature__'))
    given = getattr(obj, '__signature__', None)
    if given is not None:
        if not isinstance(given, Signature):
            raise TypeError(f'unexpected object {given!r} in __signature__ attribute')
        return given
    if isfunction(obj):
        return _from_function(obj, globals, locals, eval_str)
    if isinstance(obj, functools.partial):
        return _from_partial(obj, how)
    if isclass(obj):
        return _from_class(obj, how)
    if not isbuiltin(obj) and not ismethoddescriptor(obj):
        call = None
        for klass in type(obj).__mro__:
            call = klass.__dict__.get('__call__')
            if call is not None:
                break
        if call is not None and isfunction(call):
            return _skip_first(signature(call, **how))
    raise ValueError(f'no signature found for builtin {obj!r}')


FullArgSpec = None


class _FullArgSpec(tuple):
    _fields = ('args', 'varargs', 'varkw', 'defaults', 'kwonlyargs', 'kwonlydefaults', 'annotations')

    def __new__(cls, *values):
        self = tuple.__new__(cls, values)
        for name, value in zip(cls._fields, values):
            setattr(self, name, value)
        return self

    def __repr__(self):
        inner = ', '.join([f'{n}={v!r}' for n, v in zip(self._fields, self)])
        return f'FullArgSpec({inner})'


FullArgSpec = _FullArgSpec


def getfullargspec(func):
    if ismethod(func):
        func = func.__func__
    if not isfunction(func):
        try:
            sig = signature(func, follow_wrapped=False)
        except (TypeError, ValueError) as e:
            raise TypeError('unsupported callable') from e
    else:
        sig = _from_function(func)
    args, kwonly, defaults = [], [], []
    varargs = varkw = None
    kwdefaults, notes = {}, {}
    if sig.return_annotation is not _empty:
        notes['return'] = sig.return_annotation
    for name, p in sig.parameters.items():
        if p.kind in (0, 1):
            args.append(name)
            if p.default is not _empty:
                defaults.append(p.default)
        elif p.kind == 2:
            varargs = name
        elif p.kind == 3:
            kwonly.append(name)
            if p.default is not _empty:
                kwdefaults[name] = p.default
        else:
            varkw = name
        if p.annotation is not _empty:
            notes[name] = p.annotation
    return FullArgSpec(args, varargs, varkw, tuple(defaults) or None, kwonly, kwdefaults or None, notes)
