"""What code uses, without a run of it: the definitions that a test reaches (for proofs). The names
decide: code that finds names while it runs counts as "all"."""
import ast
import re

_DEFS = (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)
_FUNCS = (ast.FunctionDef, ast.AsyncFunctionDef)
_IMPORTS = (ast.Import, ast.ImportFrom)

# Calls that only make something of what they get: they do not look into it.
_MAKERS = {'builtins': 'staticmethod classmethod property object',
           'functools': 'total_ordering cache lru_cache wraps cached_property',
           'dataclasses': 'dataclass field', 'enum': 'unique auto', 'abc': 'abstractmethod', 'contextlib': 'contextmanager',
           'typing': 'TypeVar NewType NamedTuple TypedDict final override runtime_checkable',
           'ptl_verify': 'requires ensures needs Between Len Where From'}
# These can look into their arguments, so they are quiet only with constants.
_LOOKS = {'builtins': 'list dict set tuple frozenset int str float bool bytes range len min max sum abs sorted',
          'collections': 'namedtuple deque OrderedDict defaultdict Counter', 'math': 'isqrt gcd'}
_CALM = {}
for _table, _any in (_MAKERS, True), (_LOOKS, False):
    for _from, _list in _table.items():
        _CALM.update({(_from, _name): _any for _name in _list.split()})
_CALM_NAMES = {_name for _, _name in _CALM}
_TYPES = frozenset('int str float bool bytes complex list dict set tuple frozenset object type bytearray range'.split())
_STANDARD = frozenset('functools dataclasses enum abc typing ptl_verify collections collections.abc math contextlib numbers __future__'.split())
# These change what they get, so they are quiet only as a decorator.
_MARKS = frozenset('dataclass total_ordering unique final override runtime_checkable abstractmethod'.split())
# With these a class can do something when another class, a type or an attribute is made or read.
_ODD = frozenset('__init_subclass__ __set_name__ __class_getitem__ __prepare__ __mro_entries__ _generate_next_value_ __or__ __ror__ __get__ __del__'.split())


def names(node):
    return [x.id for x in ast.walk(node) if isinstance(x, ast.Name)]


def imported(node):
    """The modules in the import statements inside a node: (module, name there or None, name here)."""
    for x in ast.walk(node):
        if isinstance(x, ast.Import):
            for a in x.names:
                yield a.name, None, a.asname or a.name.split('.')[0]
        elif isinstance(x, ast.ImportFrom):
            for a in x.names:
                yield '.' * x.level + (x.module or ''), a.name, a.asname or a.name


def is_main(node):
    """`if __name__ == '__main__':` without an `else`: it does not run when the file is imported."""
    if not isinstance(node, ast.If) or node.orelse or not isinstance(node.test, ast.Compare) or len(node.test.ops) != 1:
        return False
    a, b = node.test.left, node.test.comparators[0]
    return (isinstance(node.test.ops[0], ast.Eq) and isinstance(a, ast.Name) and a.id == '__name__'
            and isinstance(b, ast.Constant) and b.value == '__main__')


class File:
    """A file of the project: which statements bind which names, and which ones always count. A statement
    that does not always count only makes a function, a class or a value, and nothing sees that it ran."""
    words = re.compile(r'[^\W\d]\w*')

    def __init__(self, name, text):
        self.name = name
        self.body = ast.parse(text).body
        self.binds, self.always, self.keep = {}, [], set()
        self.loads = []                 # modules that the file imports when it starts
        self.late = self.odd = False
        plain = []
        for at, node in enumerate(self.body):
            if isinstance(node, _DEFS):
                bound = [node.name]
                self.odd = self.odd or self.is_odd(node)
                if isinstance(node, ast.ClassDef):
                    self.loads += [module for module, _, _ in imported(node)]
            elif isinstance(node, ast.Assign) and all([isinstance(t, (ast.Name, ast.Tuple)) for t in node.targets]):
                bound = [name for t in node.targets for name in names(t)]
            elif isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name):
                bound = [node.target.id]
            elif isinstance(node, _IMPORTS):
                self.loads += [module for module, _, _ in imported(node)]
                bound = [here for _, _, here in imported(node)]
                self.late = self.late or isinstance(node, ast.ImportFrom) and node.module == '__future__' and 'annotations' in bound
                if '*' in bound or isinstance(node, ast.ImportFrom) and node.module == '__future__':
                    self.always.append(at)
            elif type(node).__name__ == 'TypeAlias':
                bound = [node.name.id]
            elif is_main(node):
                continue
            else:
                self.always.append(at)
                bound = [x.id for x in ast.walk(node) if isinstance(x, ast.Name) and isinstance(x.ctx, ast.Store)]
                bound += [here for _, _, here in imported(node)] + [x.name for x in ast.walk(node) if isinstance(x, _DEFS)]
                self.loads += [module for module, _, _ in imported(node)]
            if not isinstance(node, _DEFS) and ('__getattr__' in bound or '__dir__' in bound):
                self.odd = True
            for name in bound:
                self.binds.setdefault(name, []).append(at)
                for i in range(1, len(name) - 2) if name[0] == '_' and name[-2:] != '__' else ():
                    if name[i:i + 2] == '__' and name[i - 1] != '_':
                        self.binds.setdefault(name[i:], []).append(at)      # its name inside a class
            if isinstance(node, (*_DEFS, ast.Assign, ast.AnnAssign)):
                plain.append(at)
            self.odd = self.odd or any([(x.id if isinstance(x, ast.Name) else x.attr if isinstance(x, ast.Attribute) else x.name if isinstance(x, _FUNCS)
                                         else x.value if isinstance(x, ast.Constant) and isinstance(x.value, str) else '') in _ODD for x in ast.walk(node)])
        self.always += [at for at in plain if self.acts(self.body[at])]
        self.always.sort()

    # ---- whether a statement can do more than bind its name

    def origin(self, node):
        """What a name stands for: (module, name) for one of the standard library, None for another one."""
        parts = []
        while isinstance(node, ast.Attribute):
            parts.append(node.attr)
            node = node.value
        if not isinstance(node, ast.Name):
            return None
        parts.append(node.id)
        parts.reverse()
        if '*' in self.binds and any([module not in _STANDARD for at in self.binds['*'] for module, there, _ in imported(self.body[at]) if there == '*']):
            return None
        if parts[0] not in self.binds:
            if '*' in self.binds:
                for (module, name), _ in _CALM.items():
                    if name == parts[0] and module != 'builtins' and len(parts) == 1:
                        return module, name
            return ('builtins', parts[0]) if len(parts) == 1 else None
        found = None
        for at in self.binds[parts[0]]:
            node = self.body[at]
            if not isinstance(node, _IMPORTS):
                return None
            for module, there, here in imported(node):
                if here == parts[0]:
                    if module not in _STANDARD:
                        return None
                    # `import collections.abc` binds `collections`
                    full = [module if there is not None or node.names[0].asname else module.split('.')[0]] + ([there] if there is not None else []) + parts[1:]
                    if found not in (None, full):
                        return None
                    found = full
        return ('.'.join(found[:-1]), found[-1]) if found and len(found) > 1 else None

    def is_odd(self, node):
        if isinstance(node, _FUNCS):
            return node.name in ('__getattr__', '__dir__')
        for x in ast.walk(node):
            if isinstance(x, ast.ClassDef):
                if any([isinstance(base, ast.Name) and base.id in ('type', 'ABCMeta', 'EnumMeta', 'EnumType') or isinstance(base, ast.Attribute)
                        and base.attr in ('ABCMeta', 'EnumMeta', 'EnumType') for base in x.bases]):
                    return True
                if any([k.arg is None or k.arg == 'metaclass' and ast.unparse(k.value) not in ('ABCMeta', 'abc.ABCMeta') for k in x.keywords]):
                    return True
        return False

    def fixed(self, node):
        """A value made of constants only."""
        if isinstance(node, ast.Constant):
            return True
        if isinstance(node, (ast.Tuple, ast.List, ast.Set)):
            return all([self.fixed(x) for x in node.elts])
        if isinstance(node, ast.Dict):
            return all([x is not None and self.fixed(x) for x in node.keys + node.values])
        if isinstance(node, ast.UnaryOp):
            return self.fixed(node.operand)
        if isinstance(node, ast.BinOp):
            return self.fixed(node.left) and self.fixed(node.right)
        if isinstance(node, ast.Call):
            if isinstance(node.func, ast.Attribute) and isinstance(node.func.value, ast.Constant):
                return all([self.fixed(x) for x in node.args]) and not node.keywords       # 'a b'.split()
            return self.origin(node.func) in _CALM and all([self.quiet_part(x) for x in node.args]) and all([k.arg is not None and self.quiet_part(k.value) for k in node.keywords])
        return False

    def quiet_part(self, node):
        return self.fixed(node) or isinstance(node, ast.Name) and node.id in _TYPES and node.id not in self.binds

    def kind(self, node):
        """An annotation, or a type as a value."""
        if node is None or isinstance(node, (ast.Constant, ast.Name)):
            return True
        if isinstance(node, ast.Attribute):
            while isinstance(node, ast.Attribute):
                node = node.value
            return isinstance(node, ast.Name) and all([isinstance(self.body[at], _IMPORTS) for at in self.binds.get(node.id, (0,))]) and node.id in self.binds
        if isinstance(node, (ast.Tuple, ast.List)):
            return all([self.kind(x) for x in node.elts])
        if isinstance(node, ast.Subscript):
            return self.kind(node.value) and self.kind(node.slice)
        if isinstance(node, ast.BinOp):
            return isinstance(node.op, ast.BitOr) and self.kind(node.left) and self.kind(node.right)
        if isinstance(node, ast.Lambda):
            return self.quiet(node)
        return isinstance(node, ast.Call) and self.quiet(node)

    def is_type(self, node):
        """Surely a type: `list[int]`, `int | None`, `Annotated[int, ...]`."""
        if isinstance(node, ast.Constant):
            return node.value is None
        if isinstance(node, ast.BinOp):
            return self.kind(node) and (self.is_type(node.left) or self.is_type(node.right))
        if isinstance(node, ast.Subscript):
            return self.is_type(node.value) and self.kind(node.slice)
        found = self.origin(node)
        return found is not None and (found[0] in ('typing', 'collections.abc') or found[0] == 'builtins' and found[1] in _TYPES)

    def quiet(self, node):
        """Whether nothing sees that this value was made."""
        if node is None or isinstance(node, (ast.Constant, ast.Name)) or self.fixed(node):
            return True
        if isinstance(node, ast.Lambda):
            return all([self.quiet(x) for x in node.args.defaults + node.args.kw_defaults])
        if isinstance(node, (ast.Tuple, ast.List)):
            return all([self.quiet(x) for x in node.elts])
        if isinstance(node, ast.Dict):
            return all([x is not None and self.fixed(x) for x in node.keys]) and all([self.quiet(x) for x in node.values])
        if isinstance(node, ast.Call):
            made = _CALM.get(self.origin(node.func))
            return made is True and not (node.args and self.origin(node.func)[1] in _MARKS) and all([self.kind(x) for x in node.args]) and all([k.arg is not None and self.quiet(k.value) for k in node.keywords])
        if isinstance(node, ast.Attribute):
            return self.origin(node) is not None
        return self.is_type(node)

    def acts(self, node, methods=()):
        if isinstance(node, (ast.Assign, ast.AnnAssign)):
            targets = node.targets if isinstance(node, ast.Assign) else [node.target]
            if isinstance(node, ast.AnnAssign) and not (self.late or self.kind(node.annotation)):
                return True
            if not all([isinstance(t, ast.Name) for t in targets]):
                return not (all([isinstance(t, ast.Name) or isinstance(t, ast.Tuple) and all([isinstance(x, ast.Name) for x in t.elts]) for t in targets])
                            and (isinstance(node.value, ast.Tuple) and self.quiet(node.value) or self.fixed(node.value)))
            return not self.quiet(node.value)
        for x in node.decorator_list:
            if isinstance(x, ast.Attribute) and x.attr in ('setter', 'getter', 'deleter') and isinstance(x.value, ast.Name) and x.value.id in methods:
                continue
            if not (_CALM.get(self.origin(x)) is True or isinstance(x, ast.Call) and self.quiet(x)):
                return True
        if isinstance(node, _FUNCS):
            args = node.args
            every = [*args.posonlyargs, *args.args, *args.kwonlyargs, *[x for x in (args.vararg, args.kwarg) if x]]
            return not (all([self.quiet(x) for x in args.defaults + args.kw_defaults])
                        and (self.late or self.kind(node.returns) and all([self.kind(x.annotation) for x in every])))
        own = False                         # a base class that is not of the standard library
        for base in node.bases:
            if not self.kind(base) or isinstance(base, ast.Call) and not self.fixed(base):
                return True
            found = self.origin(base.value if isinstance(base, ast.Subscript) else base)
            own = own or found is None
        if not all([self.quiet(k.value) for k in node.keywords]):
            return True
        members = makes = False
        enum = any([(self.origin(base) or ('',))[0] == 'enum' for base in node.bases])
        data = any([(self.origin(x.func if isinstance(x, ast.Call) else x) or ('', ''))[1] == 'dataclass' for x in node.decorator_list])
        properties = set()
        mine = {name for x in node.body for name in ([x.name] if isinstance(x, _DEFS) else [y.id for y in ast.walk(x) if isinstance(y, ast.Name) and isinstance(y.ctx, ast.Store)])} & _CALM_NAMES
        for x in node.body:
            if mine and mine & set(names(ast.Module(x.decorator_list, []) if isinstance(x, _DEFS) else x)):
                return True                 # `cache` can be a name of the class itself
            if isinstance(x, _DEFS):
                if self.acts(x, properties):
                    return True
                makes = makes or x.name in ('__init__', '__new__')
                if x.decorator_list:
                    properties.add(x.name)
            elif isinstance(x, (ast.Assign, ast.AnnAssign)):
                if enum and not self.fixed(x.value) and x.value is not None:
                    return True             # it compares the values of its members
                makes = makes or any([name in ('__init__', '__new__') for name in names(x)])
                members = members or isinstance(x, ast.Assign) or x.value is not None and not data
                if self.acts(x):
                    return True
            elif not (isinstance(x, ast.Pass) or isinstance(x, ast.Expr) and isinstance(x.value, ast.Constant)):
                return True
        return members and (own or makes and bool(node.bases))      # the members of an Enum run its `__init__`

    def used(self, at):
        """The names in a statement, also those in annotations that are text."""
        prose = {id(x.value) for x in ast.walk(self.body[at]) if isinstance(x, ast.Expr)}
        for x in ast.walk(self.body[at]):
            if isinstance(x, ast.Name):
                yield x.id
            elif isinstance(x, ast.Constant) and isinstance(x.value, str) and (len(x.value) < 200 or id(x) not in prose):
                yield from self.words.findall(x.value)


class Reach:
    """All statements that some names of the project need. `read(module)` gives the source of a file
    of the project, or None for other modules."""

    def __init__(self, read):
        self.read, self.files = read, {}

    def file(self, name):
        if name not in self.files:
            text = self.read(name)
            self.files[name] = None if text is None else File(name, text)
        return self.files[name]

    def reach(self, first):
        todo, started, everything = list(first), set(), False
        while todo:
            where, name = todo.pop()
            file = self.file(where)
            if file is None:
                self.missing(where)
                continue
            if file.odd and not everything:     # any statement can matter: start again with all of them
                everything, todo, started = True, list(first), set()
                for other in self.files.values():
                    if other is not None:
                        other.keep.clear()
                continue
            more = range(len(file.body)) if name == '*' else list(file.binds.get(name, ()))
            if where not in started:
                started.add(where)
                more = [*more, *([at for at, node in enumerate(file.body) if not is_main(node)] if everything else file.always)]
                todo += [(module, None) for module in file.loads if self.file(module) is not None]
            for at in more:
                node = file.body[at]
                if at in file.keep or is_main(node):
                    continue
                file.keep.add(at)
                for module, there, _ in imported(node):
                    self.uses(module, there, todo)
                if isinstance(node, _IMPORTS):
                    continue
                self.look(file, node)
                todo += [(where, used) for used in file.used(at) if used in file.binds]

    def uses(self, module, name, todo):
        if self.file(module) is not None:
            todo.append((module, '*' if name is None else name))

    def missing(self, module):
        pass

    def look(self, file, node):
        pass
