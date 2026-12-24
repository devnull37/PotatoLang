"""The `ast` module: node classes over the engine's parser."""
from _ast import literal_eval, parse_tree

PyCF_ONLY_AST = 1024

# Base class, then each node class with its fields. A trailing `?` marks a field that
# may be absent (None), a trailing `*` a list.
_GROUPS = '''
mod: Module(body* type_ignores*) Expression(body) Interactive(body*)
stmt: FunctionDef(name args body* decorator_list* returns? type_comment? type_params*) AsyncFunctionDef(name args body* decorator_list* returns? type_comment? type_params*) ClassDef(name bases* keywords* body* decorator_list* type_params*) Return(value?) Delete(targets*) Assign(targets* value type_comment?) TypeAlias(name type_params* value) AugAssign(target op value) AnnAssign(target annotation value? simple) For(target iter body* orelse* type_comment?) AsyncFor(target iter body* orelse* type_comment?) While(test body* orelse*) If(test body* orelse*) With(items* body* type_comment?) AsyncWith(items* body* type_comment?) Match(subject cases*) Raise(exc? cause?) Try(body* handlers* orelse* finalbody*) TryStar(body* handlers* orelse* finalbody*) Assert(test msg?) Import(names*) ImportFrom(module? names* level?) Global(names*) Nonlocal(names*) Expr(value) Pass() Break() Continue()
expr: BoolOp(op values*) NamedExpr(target value) BinOp(left op right) UnaryOp(op operand) Lambda(args body) IfExp(test body orelse) Dict(keys* values*) Set(elts*) ListComp(elt generators*) SetComp(elt generators*) DictComp(key value generators*) GeneratorExp(elt generators*) Await(value) Yield(value?) YieldFrom(value) Compare(left ops* comparators*) Call(func args* keywords*) FormattedValue(value conversion format_spec?) JoinedStr(values*) Constant(value kind?) Attribute(value attr ctx) Subscript(value slice ctx) Starred(value ctx) Name(id ctx) List(elts* ctx) Tuple(elts* ctx) Slice(lower? upper? step?)
expr_context: Load() Store() Del()
boolop: And() Or()
operator: Add() Sub() Mult() MatMult() Div() Mod() Pow() LShift() RShift() BitOr() BitXor() BitAnd() FloorDiv()
unaryop: Invert() Not() UAdd() USub()
cmpop: Eq() NotEq() Lt() LtE() Gt() GtE() Is() IsNot() In() NotIn()
comprehension: comprehension(target iter ifs* is_async)
excepthandler: ExceptHandler(type? name? body*)
arguments: arguments(posonlyargs* args* vararg? kwonlyargs* kw_defaults* kwarg? defaults*)
arg: arg(arg annotation? type_comment?)
keyword: keyword(arg? value)
alias: alias(name asname?)
withitem: withitem(context_expr optional_vars?)
match_case: match_case(pattern guard? body*)
pattern: MatchValue(value) MatchSingleton(value) MatchSequence(patterns*) MatchMapping(keys* patterns* rest?) MatchClass(cls patterns* kwd_attrs* kwd_patterns*) MatchStar(name?) MatchAs(pattern? name?) MatchOr(patterns*)
type_param: TypeVar(name bound? default_value?) ParamSpec(name default_value?) TypeVarTuple(name default_value?)
'''
_LOCATED = ('type_param', 'stmt', 'expr', 'excepthandler', 'arg', 'keyword', 'alias', 'pattern')
_ATTRS = ('lineno', 'col_offset', 'end_lineno', 'end_col_offset')


class AST:
    _fields = ()
    _attributes = ()
    _optional = frozenset()
    _lists = frozenset()

    def __init__(self, *args, **kwargs):
        cls = type(self)
        if len(args) > len(cls._fields):
            n = len(cls._fields)
            raise TypeError(f'{cls.__name__} constructor takes at most {n} positional argument{"" if n == 1 else "s"}')
        for name, value in zip(cls._fields, args):
            setattr(self, name, value)
        for name in cls._fields[len(args):]:
            if name in kwargs:
                continue
            if name in cls._lists:
                setattr(self, name, [])
            elif name == 'ctx':
                self.ctx = Load()
            elif name not in cls._optional:
                pass
        for name, value in kwargs.items():
            setattr(self, name, value)

    def __repr__(self):
        return f'<ast.{type(self).__name__} object>'


def _define():
    space = globals()
    for line in _GROUPS.strip().split('\n'):
        group, rest = line.split(': ', 1)
        located = group in _LOCATED
        base = space.get(group)
        if base is None:
            base = type(group, (AST,), {'__module__': 'ast', '_attributes': _ATTRS if located else ()})
            space[group] = base
        for spec in rest.split(')')[:-1]:
            name, fields = spec.strip().split('(')
            names, optional, lists = [], [], []
            for field in fields.split():
                word = field.rstrip('?*')
                names.append(word)
                if field.endswith('?'):
                    optional.append(word)
                elif field.endswith('*'):
                    lists.append(word)
            body = {'__module__': 'ast', '_fields': tuple(names), '__match_args__': tuple(names),
                    '_optional': frozenset(optional), '_lists': frozenset(lists)}
            body.update(dict.fromkeys(optional))
            if name == group:
                for key, value in body.items():
                    setattr(base, key, value)
            else:
                space[name] = type(name, (base,), body)


_define()

_PLAIN = frozenset(('Constant', 'MatchSingleton'))
_LEAF = frozenset(('op',))


def _build(item):
    if type(item) is list:
        return [_build(x) for x in item]
    if type(item) is not tuple:
        return item
    kind, line, col = item[0], item[1], item[2]
    cls = globals()[kind]
    node = cls.__new__(cls)
    end = line
    for name, value in zip(cls._fields, item[3:]):
        if name == 'op':
            value = globals()[value]()
        elif name == 'ops':
            value = [globals()[x]() for x in value]
        elif name == 'value' and kind in _PLAIN:
            pass
        else:
            value = _build(value)
            for child in value if type(value) is list else (value,):
                if isinstance(child, AST):
                    last = getattr(child, 'end_lineno', line)
                    if last > end:
                        end = last
        setattr(node, name, value)
    for name in cls._fields[len(item) - 3:]:
        if name == 'ctx':
            node.ctx = Load()
        elif name in cls._lists:
            setattr(node, name, [])
        else:
            setattr(node, name, None)
    if cls._attributes:
        node.lineno, node.col_offset, node.end_lineno, node.end_col_offset = line, col, end, col
    if kind in ('Assign', 'Delete'):
        context = Store if kind == 'Assign' else Del
        for target in node.targets:
            _context(target, context)
    elif kind in ('AugAssign', 'AnnAssign', 'For', 'AsyncFor', 'comprehension', 'NamedExpr'):
        _context(node.target, Store)
    elif kind == 'withitem' and node.optional_vars is not None:
        _context(node.optional_vars, Store)
    elif kind == 'TypeAlias':
        node.name = Name(id=node.name, ctx=Store())
    return node


def _context(node, context):
    if isinstance(node, (Name, Attribute, Subscript, Starred, List, Tuple)):
        node.ctx = context()
        if isinstance(node, (List, Tuple)):
            for x in node.elts:
                _context(x, context)
        elif isinstance(node, Starred):
            _context(node.value, context)


def parse(source, filename='<unknown>', mode='exec', *, type_comments=False, feature_version=None, optimize=-1):
    if isinstance(source, AST):
        return source
    if isinstance(source, (bytes, bytearray)):
        source = bytes(source).decode()
    if mode == 'eval':
        return Expression(body=_build(parse_tree(source.strip(' \t\n'), 'eval')))
    if mode not in ('exec', 'single'):
        raise ValueError("compile() mode must be 'exec', 'eval' or 'single'")
    body = _build(parse_tree(source, 'exec'))
    return Module(body=body, type_ignores=[]) if mode == 'exec' else Interactive(body=body)


def iter_fields(node):
    for name in node._fields:
        try:
            yield name, getattr(node, name)
        except AttributeError:
            pass


def iter_child_nodes(node):
    for _, value in iter_fields(node):
        if isinstance(value, AST):
            yield value
        elif isinstance(value, list):
            for item in value:
                if isinstance(item, AST):
                    yield item


def walk(node):
    queue = [node]
    at = 0
    while at < len(queue):
        node = queue[at]
        at += 1
        queue.extend(iter_child_nodes(node))
        yield node


class NodeVisitor:
    def visit(self, node):
        return getattr(self, 'visit_' + type(node).__name__, self.generic_visit)(node)

    def generic_visit(self, node):
        for child in iter_child_nodes(node):
            self.visit(child)

    def visit_Constant(self, node):
        value = node.value
        kind = {int: 'Num', float: 'Num', complex: 'Num', str: 'Str', bytes: 'Bytes',
                bool: 'NameConstant', type(None): 'NameConstant', type(...): 'Ellipsis'}.get(type(value))
        old = getattr(self, f'visit_{kind}', None)
        return old(node) if old else self.generic_visit(node)


class NodeTransformer(NodeVisitor):
    def generic_visit(self, node):
        for name, value in iter_fields(node):
            if isinstance(value, list):
                out = []
                for item in value:
                    if isinstance(item, AST):
                        item = self.visit(item)
                        if item is None:
                            continue
                        if not isinstance(item, AST):
                            out.extend(item)
                            continue
                    out.append(item)
                value[:] = out
            elif isinstance(value, AST):
                new = self.visit(value)
                if new is None:
                    delattr(node, name)
                else:
                    setattr(node, name, new)
        return node


def dump(node, annotate_fields=True, include_attributes=False, *, indent=None, show_empty=False):
    if not isinstance(node, AST):
        raise TypeError(f'expected AST, got {type(node).__name__!r}')
    if isinstance(indent, int):
        indent = ' ' * indent

    def show(item, level):
        lead, between = '', ', '
        if indent is not None:
            level += 1
            lead = '\n' + indent * level
            between = ',\n' + indent * level
        if isinstance(item, list):
            if not item:
                return '[]', True
            return f'[{lead}{between.join(show(x, level)[0] for x in item)}]', False
        if not isinstance(item, AST):
            return repr(item), True
        cls = type(item)
        parts, small, named = [], True, annotate_fields
        for name in cls._fields:
            value = getattr(item, name, _NOTHING)
            if value is _NOTHING or (value is None and name in cls._optional) or (not show_empty and value == [] and name in cls._lists):
                named = True
                continue
            text, simple = show(value, level)
            small = small and simple
            parts.append(f'{name}={text}' if named else text)
        if include_attributes:
            for name in cls._attributes:
                value = getattr(item, name, _NOTHING)
                if value is not _NOTHING:
                    text, simple = show(value, level)
                    small = small and simple
                    parts.append(f'{name}={text}')
        if small and len(parts) <= 3:
            return f'{cls.__name__}({", ".join(parts)})', not parts
        return f'{cls.__name__}({lead}{between.join(parts)})', False

    return show(node, 0)[0]


_NOTHING = object()


def get_docstring(node, clean=True):
    if not isinstance(node, (AsyncFunctionDef, FunctionDef, ClassDef, Module)):
        raise TypeError(f"{type(node).__name__!r} can't have docstrings")
    if not node.body or not isinstance(node.body[0], Expr):
        return None
    value = node.body[0].value
    if not isinstance(value, Constant) or not isinstance(value.value, str):
        return None
    if clean:
        import inspect
        return inspect.cleandoc(value.value)
    return value.value


def copy_location(new_node, old_node):
    for name in _ATTRS:
        if name in old_node._attributes and name in new_node._attributes and hasattr(old_node, name):
            setattr(new_node, name, getattr(old_node, name))
    return new_node


def fix_missing_locations(node):
    def fix(node, at):
        here = []
        for name, value in zip(_ATTRS, at):
            if name in node._attributes:
                if getattr(node, name, None) is None:
                    setattr(node, name, value)
                here.append(getattr(node, name))
            else:
                here.append(value)
        for child in iter_child_nodes(node):
            fix(child, here)

    fix(node, (1, 0, 1, 0))
    return node


def increment_lineno(node, n=1):
    for child in walk(node):
        for name in ('lineno', 'end_lineno'):
            if name in child._attributes and getattr(child, name, None) is not None:
                setattr(child, name, getattr(child, name) + n)
    return node


# Source text from a tree.

_BIN = {'Add': ('+', 11), 'Sub': ('-', 11), 'Mult': ('*', 12), 'MatMult': ('@', 12), 'Div': ('/', 12),
        'Mod': ('%', 12), 'FloorDiv': ('//', 12), 'LShift': ('<<', 10), 'RShift': ('>>', 10),
        'BitOr': ('|', 7), 'BitXor': ('^', 8), 'BitAnd': ('&', 9), 'Pow': ('**', 14)}
_UNARY = {'Invert': ('~', 13), 'Not': ('not ', 5), 'UAdd': ('+', 13), 'USub': ('-', 13)}
_COMPARE = {'Eq': '==', 'NotEq': '!=', 'Lt': '<', 'LtE': '<=', 'Gt': '>', 'GtE': '>=', 'Is': 'is',
            'IsNot': 'is not', 'In': 'in', 'NotIn': 'not in'}
# Levels: 0 tuple/yield, 1 named, 2 lambda/if-else, 3 or, 4 and, 5 not, 6 compare, 7.. bit and
# arithmetic operators, 13 unary, 14 power, 15 await, 16 atom.


def _wrap(text, level, need):
    return f'({text})' if level < need else text


def _join(items, need=2):
    return ', '.join(_expr(x, need) for x in items)


def _text(value):
    if value is ...:
        return '...'
    if type(value) is float and value in (float('inf'), float('-inf')):
        return '1e309' if value > 0 else '-1e309'
    return repr(value)


def _fpart(part, spec=False):
    if isinstance(part, Constant):
        text = part.value.replace('{', '{{').replace('}', '}}')
        if spec:
            for a, b in (('\\', '\\\\'), ("'", "\\'"), ('"', '\\"'), ('\n', '\\n')):
                text = text.replace(a, b)
        return text
    if isinstance(part, JoinedStr):
        return ''.join(_fpart(p, spec) for p in part.values)
    inner = _expr(part.value, 3)
    if inner.startswith('{'):
        inner = ' ' + inner
    if part.conversion != -1:
        inner += '!' + chr(part.conversion)
    if part.format_spec is not None:
        inner += ':' + _fpart(part.format_spec, True)
    return '{' + inner + '}'


def _escape(c):
    return c.encode('unicode_escape').decode('ascii') if c == '\\' or not c.isprintable() else c


def _fstring(parts):
    """The text of an f-string, with quotes that fit every part."""
    quotes = ["'", '"', '"""', "'''"]
    texts = [(_fpart(p), isinstance(p, Constant)) for p in parts]
    out = []
    for text, plain in texts:
        if plain:
            text = ''.join(map(_escape, text))
            fit = [q for q in quotes if q not in text]
            if not fit:
                break
            if text:
                fit.sort(key=lambda q: q[0] == text[-1])
                if fit[0][0] == text[-1]:
                    text = text[:-1] + '\\' + text[-1]
            quotes = fit
        else:
            if '\n' in text:
                quotes = [q for q in quotes if len(q) == 3]
            quotes = [q for q in quotes if q not in text] or quotes
        out.append(text)
    else:
        return f'f{quotes[0]}{"".join(out)}{quotes[0]}'
    return "f'''" + ''.join(repr('"' + text)[2:-1] if plain else text for text, plain in texts) + "'''"


def _comprehensions(generators):
    out = []
    for g in generators:
        word = 'async for' if g.is_async else 'for'
        out.append(f' {word} {_target(g.target)} in {_expr(g.iter, 3)}')
        out.extend(f' if {_expr(x, 3)}' for x in g.ifs)
    return ''.join(out)


def _target(node):
    if isinstance(node, Tuple) and node.elts:
        return _join(node.elts) + (',' if len(node.elts) == 1 else '')
    return _expr(node, 0)


def _params(a):
    out = []
    positional = a.posonlyargs + a.args
    missing = len(positional) - len(a.defaults)

    def one(p, default=None, star=''):
        text = star + p.arg
        if p.annotation is not None:
            text += f': {_expr(p.annotation, 2)}'
        if default is not None:
            text += '=' + _expr(default, 2)
        return text

    for i, p in enumerate(positional):
        out.append(one(p, a.defaults[i - missing] if i >= missing else None))
        if i + 1 == len(a.posonlyargs):
            out.append('/')
    if a.vararg is not None:
        out.append(one(a.vararg, star='*'))
    elif a.kwonlyargs:
        out.append('*')
    out.extend(one(p, d) for p, d in zip(a.kwonlyargs, a.kw_defaults))
    if a.kwarg is not None:
        out.append(one(a.kwarg, star='**'))
    return ', '.join(out)


def _arguments(args, keywords):
    out = [_expr(x, 2) for x in args]
    out.extend(f'**{_expr(k.value, 2)}' if k.arg is None else f'{k.arg}={_expr(k.value, 2)}' for k in keywords)
    return ', '.join(out)


def _expr(node, need=0):
    kind = type(node).__name__
    if kind == 'Constant':
        text = _text(node.value)
        return _wrap(text, 13, need) if text.startswith('-') else text
    if kind == 'Name':
        return node.id
    if kind == 'BinOp':
        symbol, level = _BIN[type(node.op).__name__]
        left = level + (symbol == '**')
        right = level + (symbol != '**')
        return _wrap(f'{_expr(node.left, left)} {symbol} {_expr(node.right, right)}', level, need)
    if kind == 'UnaryOp':
        symbol, level = _UNARY[type(node.op).__name__]
        return _wrap(symbol + _expr(node.operand, level), level, need)
    if kind == 'BoolOp':
        word, level = ('and', 4) if isinstance(node.op, And) else ('or', 3)
        parts = []
        for value in node.values:
            level += 1
            parts.append(_expr(value, level))
        return _wrap(f' {word} '.join(parts), 4 if word == 'and' else 3, need)
    if kind == 'Compare':
        text = _expr(node.left, 7)
        for op, right in zip(node.ops, node.comparators):
            text += f' {_COMPARE[type(op).__name__]} {_expr(right, 7)}'
        return _wrap(text, 6, need)
    if kind == 'Call':
        return f'{_expr(node.func, 16)}({_arguments(node.args, node.keywords)})'
    if kind == 'Attribute':
        value = _expr(node.value, 16)
        if isinstance(node.value, Constant) and type(node.value.value) is int:
            value += ' '
        return f'{value}.{node.attr}'
    if kind == 'Subscript':
        index = node.slice
        inner = _target(index) if isinstance(index, Tuple) and index.elts else _expr(index, 0)
        return f'{_expr(node.value, 16)}[{inner}]'
    if kind == 'Slice':
        text = (_expr(node.lower, 2) if node.lower else '') + ':' + (_expr(node.upper, 2) if node.upper else '')
        return text + (f':{_expr(node.step, 2)}' if node.step else '')
    if kind == 'List':
        return f'[{_join(node.elts)}]'
    if kind == 'Tuple':
        if not node.elts:
            return '()'
        return f'({_join(node.elts)}{"," if len(node.elts) == 1 else ""})'
    if kind == 'Set':
        return f'{{{_join(node.elts)}}}' if node.elts else '{*()}'
    if kind == 'Dict':
        items = (f'**{_expr(v, 7)}' if k is None else f'{_expr(k, 2)}: {_expr(v, 2)}' for k, v in zip(node.keys, node.values))
        return f'{{{", ".join(items)}}}'
    if kind == 'Starred':
        return f'*{_expr(node.value, 7)}'
    if kind == 'IfExp':
        return _wrap(f'{_expr(node.body, 3)} if {_expr(node.test, 3)} else {_expr(node.orelse, 2)}', 2, need)
    if kind == 'Lambda':
        params = _params(node.args)
        return _wrap(f'lambda{" " if params else ""}{params}: {_expr(node.body, 2)}', 2, need)
    if kind == 'NamedExpr':
        return f'({_expr(node.target, 16)} := {_expr(node.value, 16)})'
    if kind in ('ListComp', 'SetComp', 'GeneratorExp'):
        left, right = {'ListComp': '[]', 'SetComp': '{}', 'GeneratorExp': '()'}[kind]
        return f'{left}{_expr(node.elt, 2)}{_comprehensions(node.generators)}{right}'
    if kind == 'DictComp':
        return f'{{{_expr(node.key, 2)}: {_expr(node.value, 2)}{_comprehensions(node.generators)}}}'
    if kind == 'Await':
        return _wrap(f'await {_expr(node.value, 16)}', 15, need)
    if kind == 'Yield':
        return _wrap('yield' if node.value is None else f'yield {_expr(node.value, 16)}', 0, need)
    if kind == 'YieldFrom':
        return _wrap(f'yield from {_expr(node.value, 16)}', 0, need)
    if kind == 'JoinedStr':
        return _fstring(node.values)
    if kind == 'FormattedValue':
        return _fstring([node])
    raise ValueError(f'cannot unparse {kind}')


def _pattern(p, need=0):
    kind = type(p).__name__
    if kind == 'MatchValue':
        return _expr(p.value, 7)
    if kind == 'MatchSingleton':
        return repr(p.value)
    if kind == 'MatchSequence':
        return f'[{", ".join(_pattern(x) for x in p.patterns)}]'
    if kind == 'MatchStar':
        return f'*{p.name or "_"}'
    if kind == 'MatchMapping':
        items = [f'{_expr(k, 7)}: {_pattern(v)}' for k, v in zip(p.keys, p.patterns)]
        if p.rest is not None:
            items.append(f'**{p.rest}')
        return f'{{{", ".join(items)}}}'
    if kind == 'MatchClass':
        items = [_pattern(x) for x in p.patterns]
        items.extend(f'{k}={_pattern(v)}' for k, v in zip(p.kwd_attrs, p.kwd_patterns))
        return f'{_expr(p.cls, 15)}({", ".join(items)})'
    if kind == 'MatchOr':
        text = ' | '.join(_pattern(x, 1) for x in p.patterns)
        return f'({text})' if need else text
    if p.pattern is None:
        return p.name or '_'
    text = f'{_pattern(p.pattern, 1)} as {p.name}'
    return f'({text})' if need else text


def _docstring(body, pad, out):
    first = body[0] if body else None
    if isinstance(first, Expr) and isinstance(first.value, Constant) and isinstance(first.value.value, str):
        text = first.value.value.replace('\\', '\\\\').replace('"""', '\\"\\"\\"')
        if text.endswith('"'):
            text = text[:-1] + '\\"'
        out.append(f'{pad}"""{text}"""')
        return body[1:]
    return body


def _block(body, depth, out):
    for node in body:
        _statement(node, depth, out)


def _statement(node, depth, out):
    kind = type(node).__name__
    pad = '    ' * depth

    def line(text):
        out.append(pad + text)

    def suite(head, body):
        line(head + ':')
        _block(body, depth + 1, out)

    def types(params):
        texts = []
        for p in params:
            text = {'TypeVarTuple': '*', 'ParamSpec': '**'}.get(type(p).__name__, '') + p.name
            if getattr(p, 'bound', None) is not None:
                text += f': {_expr(p.bound, 2)}'
            if p.default_value is not None:
                text += f' = {_expr(p.default_value, 2)}'
            texts.append(text)
        return f'[{", ".join(texts)}]' if texts else ''

    if kind == 'Expr':
        line(_expr(node.value, 0))
    elif kind == 'Assign':
        line(''.join(f'{_target(t)} = ' for t in node.targets) + _expr(node.value, 1))
    elif kind == 'AugAssign':
        line(f'{_target(node.target)} {_BIN[type(node.op).__name__][0]}= {_expr(node.value, 1)}')
    elif kind == 'AnnAssign':
        value = '' if node.value is None else f' = {_expr(node.value, 1)}'
        name = _expr(node.target, 16)
        if not node.simple and isinstance(node.target, Name):
            name = f'({name})'
        line(f'{name}: {_expr(node.annotation, 2)}{value}')
    elif kind == 'Return':
        line('return' if node.value is None else f'return {_expr(node.value, 1)}')
    elif kind in ('Pass', 'Break', 'Continue'):
        line(kind.lower())
    elif kind == 'Delete':
        line('del ' + _join(node.targets))
    elif kind == 'Assert':
        line(f'assert {_expr(node.test, 2)}' + ('' if node.msg is None else f', {_expr(node.msg, 2)}'))
    elif kind in ('Global', 'Nonlocal'):
        line(f'{kind.lower()} {", ".join(node.names)}')
    elif kind == 'Raise':
        text = 'raise'
        if node.exc is not None:
            text += f' {_expr(node.exc, 2)}'
            if node.cause is not None:
                text += f' from {_expr(node.cause, 2)}'
        line(text)
    elif kind in ('Import', 'ImportFrom'):
        names = ', '.join(a.name + (f' as {a.asname}' if a.asname else '') for a in node.names)
        line(f'import {names}' if kind == 'Import' else f'from {"." * (node.level or 0)}{node.module or ""} import {names}')
    elif kind == 'TypeAlias':
        line(f'type {_expr(node.name, 16)}{types(node.type_params)} = {_expr(node.value, 2)}')
    elif kind in ('FunctionDef', 'AsyncFunctionDef', 'ClassDef'):
        if out:
            out.append('')
        for d in node.decorator_list:
            line(f'@{_expr(d, 2)}')
        if kind == 'ClassDef':
            args = _arguments(node.bases, node.keywords)
            line(f'class {node.name}{types(node.type_params)}{f"({args})" if args else ""}:')
        else:
            word = 'async def' if kind == 'AsyncFunctionDef' else 'def'
            returns = '' if node.returns is None else f' -> {_expr(node.returns, 2)}'
            line(f'{word} {node.name}{types(node.type_params)}({_params(node.args)}){returns}:')
        _block(_docstring(node.body, pad + '    ', out), depth + 1, out)
    elif kind in ('For', 'AsyncFor'):
        word = 'async for' if kind == 'AsyncFor' else 'for'
        suite(f'{word} {_target(node.target)} in {_expr(node.iter, 1)}', node.body)
        if node.orelse:
            suite('else', node.orelse)
    elif kind == 'While':
        suite(f'while {_expr(node.test, 1)}', node.body)
        if node.orelse:
            suite('else', node.orelse)
    elif kind == 'If':
        suite(f'if {_expr(node.test, 1)}', node.body)
        rest = node.orelse
        while len(rest) == 1 and isinstance(rest[0], If):
            suite(f'elif {_expr(rest[0].test, 1)}', rest[0].body)
            rest = rest[0].orelse
        if rest:
            suite('else', rest)
    elif kind in ('With', 'AsyncWith'):
        items = ', '.join(_expr(i.context_expr, 2) + ('' if i.optional_vars is None else f' as {_expr(i.optional_vars, 2)}') for i in node.items)
        suite(f'{"async with" if kind == "AsyncWith" else "with"} {items}', node.body)
    elif kind in ('Try', 'TryStar'):
        suite('try', node.body)
        star = '*' if kind == 'TryStar' else ''
        for h in node.handlers:
            head = 'except' + star
            if h.type is not None:
                head += f' {_expr(h.type, 2)}'
            if h.name is not None:
                head += f' as {h.name}'
            suite(head, h.body)
        if node.orelse:
            suite('else', node.orelse)
        if node.finalbody:
            suite('finally', node.finalbody)
    elif kind == 'Match':
        line(f'match {_target(node.subject)}:')
        for case in node.cases:
            guard = '' if case.guard is None else f' if {_expr(case.guard, 1)}'
            out.append(f'{pad}    case {_pattern(case.pattern)}{guard}:')
            _block(case.body, depth + 2, out)
    else:
        raise ValueError(f'cannot unparse {kind}')


def unparse(node):
    out = []
    if isinstance(node, (Module, Interactive)):
        _block(_docstring(node.body, '', out), 0, out)
    elif isinstance(node, Expression):
        return _expr(node.body, 0)
    elif isinstance(node, stmt):
        _statement(node, 0, out)
    elif isinstance(node, expr):
        return _expr(node, 0)
    else:
        raise ValueError(f'cannot unparse {type(node).__name__}')
    return '\n'.join(out)
