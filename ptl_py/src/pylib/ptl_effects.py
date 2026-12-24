"""What each function can touch, without a run of it: files, the network, the environment and so on
(for `potato effects`). A function gets what the functions, classes and open things that it names
can touch. The code shows what a name is where it can: an import, an annotation, the value that it
gets. For an object that nobody knows, the name of the method decides."""
import ast
import builtins

_FUNCS = (ast.FunctionDef, ast.AsyncFunctionDef)
_DEFS = (*_FUNCS, ast.ClassDef)
EFFECTS = ('read', 'write', 'network', 'environment', 'processes', 'clock', 'random', 'input', 'unknown', 'anything')
_GROUPS = {'files': ('read', 'write')}
_BOTH = 'read write'

# ---- the libraries. The longest name counts: `os.path.join` is under `os.path`.
_TOUCH = {
    'os': 'unknown', 'os.environ': 'environment', 'os.environb': 'environment', 'os.path': '', 'os.name': '', 'os.PathLike': '', 'os.open': _BOTH,
    'os.fdopen': _BOTH, 'os.urandom': 'random', 'shutil': _BOTH, 'shutil.which': 'environment read', 'shutil.rmtree': 'write',
    'shutil.get_terminal_size': 'environment', 'pathlib': '', 'sys': '', 'sys.argv': 'input', 'sys.stdin': 'input', 'time': '', 'datetime': '',
    'uuid': '', 'uuid.uuid1': 'random clock', 'uuid.uuid4': 'random', 'uuid.getnode': 'environment', 'asyncio': '', 'asyncio.sleep': 'clock',
    'concurrent': '', 'concurrent.futures.ProcessPoolExecutor': 'processes', 'signal': 'processes', 'urllib': '', 'urllib.request': 'network',
    'urllib.request.urlretrieve': 'network write', 'urllib.request.Request': '',
    'http': '', 'http.client': 'network', 'http.server': 'network', 'http.cookiejar': 'network', 'http.client.responses': '',
    'pickle': 'anything', 'pickle.dumps': '', 'pickle.dump': '', 'pickle.Pickler': '',
    'logging': '', 'logging.FileHandler': 'write', 'logging.handlers': 'write network', 'logging.handlers.QueueHandler': '',
    'logging.handlers.MemoryHandler': '', 'logging.config': 'anything', 'xml': '', 'zipfile': _BOTH, 'json': '', 'locale': 'environment',
    'multiprocessing': 'processes', 'multiprocessing.cpu_count': 'environment', 'ptl_verify': '', 'threading': '', 'unittest': '', 'gc': '',
    'atexit': '', 'importlib.metadata': 'read', 'importlib.resources': 'read', 'codecs': '', 'codecs.open': _BOTH, 'io': '', 'io.open': _BOTH,
    'io.FileIO': _BOTH, 'tomllib': '', 'configparser': '', 'argparse': 'input', 'getopt': '', 'optparse': 'input', 'platform': 'environment',
    'getpass': 'input environment', 'random': 'random', 'random.Random': '', 'random.Random.seed': '', 'numpy': '', 'numpy.random': 'random',
    'numpy.random.Generator': '', 'inspect': '', 'pandas': '', 'yaml': '', 'yaml.load': 'anything', 'yaml.unsafe_load': 'anything', 'torch': '',
    'torch.save': 'write', 'torch.load': 'read anything', 'PIL': '', 'PIL.Image.open': 'read', 'matplotlib': '', 'scipy': '', 'sklearn': '',
    'sqlite3.Row': '', 'socket.gethostname': 'environment', 'builtins': '', 'builtins.open': _BOTH, 'builtins.input': 'input',
    'requests.exceptions': '', 'urllib3.exceptions': '', 'httpx.codes': '', 'requests.codes': '', 'dotenv': 'read environment',
}
for _effect, _list in {
        'os.path environment': 'expanduser expandvars abspath relpath',
        'os.path read': 'exists isfile isdir islink getsize getmtime getctime getatime realpath samefile lexists ismount',
        'os environment': 'getenv putenv unsetenv getlogin uname getpid getppid getuid geteuid getgid cpu_count getcwd chdir getloadavg',
        'os write': 'remove unlink rename renames replace mkdir makedirs rmdir removedirs write truncate ftruncate chmod chown link symlink utime mkfifo '
                    'sync fsync lchmod lchown',
        'os read': 'listdir scandir walk fwalk stat lstat fstat read access readlink statvfs listxattr getxattr',
        'os processes': 'system popen execv execve execvp execvpe execl execle execlp execlpe spawnl spawnle spawnlp spawnv spawnve spawnvp fork forkpty '
                        'kill killpg abort posix_spawn posix_spawnp startfile wait waitpid nice setsid',
        'timeit clock': 'timeit repeat default_timer Timer',
        'tarfile.open read,write': 'extract extractall', 'tarfile.TarFile read,write': 'extract extractall', 'tarfile.TarFile.open read,write': 'extract extractall',
        'zipfile.ZipFile read,write': 'extract extractall', 'shutil read,write': 'unpack_archive make_archive',
        'requests -': 'Response models.Response Request PreparedRequest', 'httpx -': 'Response Request URL Headers Timeout Limits',
        'subprocess -': 'CompletedProcess PIPE STDOUT DEVNULL', 'anthropic -': 'types', 'openai -': 'types', 'redis -': 'exceptions',
        'sqlalchemy -': 'Column Integer BigInteger SmallInteger String Text Boolean DateTime Date Time Float Numeric JSON LargeBinary Enum ForeignKey '
                        'Index UniqueConstraint CheckConstraint MetaData Table select insert update delete func and_ or_ not_ text desc asc types sql exc '
                        'orm.relationship orm.declarative_base orm.DeclarativeBase orm.Mapped orm.mapped_column ext.declarative',
        'os -': 'close closerange dup dup2 lseek isatty pipe WIFEXITED WEXITSTATUS WIFSIGNALED sep linesep pathsep curdir pardir devnull fspath fsencode fsdecode error extsep altsep strerror',
        'time clock': 'time time_ns monotonic monotonic_ns perf_counter perf_counter_ns process_time process_time_ns thread_time sleep localtime gmtime '
                      'ctime asctime',
        'datetime clock': 'datetime.now datetime.today datetime.utcnow date.today',
        'sys anything': 'path modules settrace setprofile _getframe _current_frames meta_path path_hooks',
        'asyncio network': 'open_connection start_server open_unix_connection start_unix_server',
        'asyncio processes': 'create_subprocess_exec create_subprocess_shell',
        'pathlib.Path environment': 'home cwd expanduser absolute',
        'pathlib.Path read': 'read_text read_bytes iterdir rglob glob exists is_file is_dir is_symlink is_mount is_socket is_fifo is_block_device '
                             'is_char_device is_junction stat lstat readlink resolve samefile owner group walk',
        'pathlib.Path write': 'write_text write_bytes unlink symlink_to hardlink_to mkdir touch rmdir rename replace chmod lchmod',
        'configparser.ConfigParser read': 'read', 'configparser.RawConfigParser read': 'read',
        'xml.etree.ElementTree read': 'parse iterparse ElementTree.parse', 'xml.etree.ElementTree write': 'ElementTree.write',
        'xml.dom.minidom read': 'parse', 'xml.sax read': 'parse',
        'numpy read': 'load loadtxt genfromtxt fromfile DataSource', 'numpy write': 'save savez savez_compressed savetxt', 'numpy read,write': 'memmap',
        'pandas read': 'read_csv read_json read_excel read_parquet read_pickle read_table read_hdf read_feather read_xml read_html read_fwf HDFStore',
        'pandas network': 'read_sql read_gbq', 'pandas write': 'ExcelWriter',
        'gzip -': 'compress decompress', 'bz2 -': 'compress decompress BZ2Compressor BZ2Decompressor',
        'lzma -': 'compress decompress LZMACompressor LZMADecompressor', 'zipfile -': 'ZipInfo', 'tarfile -': 'TarInfo',
        'tempfile environment': 'gettempdir gettempprefix'}.items():
    _module, _effect = _effect.split()
    _TOUCH.update({'%s.%s' % (_module, _name): _effect.replace(',', ' ').strip('-') for _name in _list.split()})
_TOUCH.update(dict.fromkeys('subprocess pty webbrowser'.split(), 'processes'))
_TOUCH.update(dict.fromkeys(('socket ssl requests httpx aiohttp urllib3 ftplib smtplib imaplib poplib telnetlib xmlrpc websockets select selectors '
                             'socketserver paramiko boto3 openai anthropic redis psycopg psycopg2 pymongo sqlalchemy').split(), 'network'))
_TOUCH.update(dict.fromkeys('tempfile glob filecmp fileinput tarfile sqlite3 dbm shelve mmap gzip bz2 lzma linecache'.split(), _BOTH))
_TOUCH['secrets'] = 'random'
_TOUCH.update(dict.fromkeys('importlib runpy marshal ctypes cffi code codeop pkgutil imp dill joblib cloudpickle'.split(), 'anything'))
_TOUCH.update(dict.fromkeys('builtins.exec builtins.eval builtins.compile builtins.__import__ builtins.breakpoint builtins.globals'.split(), 'anything'))
_TOUCH.update(dict.fromkeys((
    'typing dataclasses functools operator itertools collections enum math cmath heapq bisect copy abc contextlib types string re textwrap statistics '
    'decimal fractions numbers calendar zoneinfo hashlib hmac base64 binascii zlib struct array csv html unicodedata difflib pprint reprlib queue sched '
    'graphlib contextvars weakref warnings traceback timeit colorsys keyword token tokenize ast dis copyreg gettext stat fnmatch shlex ipaddress email '
    'mimetypes quopri uu doctest __future__ tracemalloc cProfile profile pstats typing_extensions attr attrs symtable cmd plistlib errno posixpath '
    'ntpath pydantic pytest hypothesis click rich tqdm').split(), ''))

# Functions with a mode: where it is, and what it is when nobody gives one.
_MODES = {'builtins.open': (1, 'r'), 'io.open': (1, 'r'), 'gzip.open': (1, 'r'), 'bz2.open': (1, 'r'), 'lzma.open': (1, 'r'), 'codecs.open': (1, 'r'),
          'os.fdopen': (1, 'r'), 'tarfile.open': (1, 'r'), 'zipfile.ZipFile': (1, 'r'), 'pathlib.Path.open': (0, 'r'), 'io.FileIO': (1, 'r'),
          'gzip.GzipFile': (1, 'r'), 'bz2.BZ2File': (1, 'r'), 'lzma.LZMAFile': (1, 'r'), 'tarfile.TarFile': (1, 'r')}
# What these give is data: it does not reach the library again. (Other results of a library do.)
_DATA = frozenset(('subprocess.run subprocess.call subprocess.check_call subprocess.check_output subprocess.getoutput subprocess.getstatusoutput '
                   'tempfile.mkdtemp tempfile.mkstemp tempfile.mktemp requests.get requests.post requests.put requests.patch requests.delete requests.head '
                   'requests.request httpx.get httpx.post httpx.put httpx.patch httpx.delete httpx.head httpx.request dbm.whichdb socket.gethostbyname '
                   'socket.getaddrinfo').split())
_DATA_FROM = ('os', 'shutil', 'glob', 'filecmp', 'linecache', 'time', 'importlib.metadata', 'secrets', 'platform', 'locale', 'getpass', 'argparse',
              'signal', 'webbrowser', 'select')
# These give a thing that still uses the open thing that they get.
_WRAPPERS = frozenset('csv.reader csv.writer csv.DictReader csv.DictWriter io.TextIOWrapper io.BufferedReader io.BufferedWriter contextlib.closing'.split())
# Attributes and results of an open thing that are data.
_VALUES = frozenset(('text content json read readline readlines fetchall fetchone fetchmany status_code stdout stderr returncode headers name getvalue '
                     'communicate namelist decode recv pid rowcount lastrowid description url reason ok encoding mode closed poll wait write writelines tell seek '
                     'fileno status').split())
_PATH_PARTS = frozenset('parent joinpath with_name with_suffix with_stem relative_to resolve absolute expanduser home cwd readlink rename replace'.split())
_PATH_LISTS = frozenset('iterdir glob rglob parents'.split())
# A method with this name does this when nobody knows its object; the second list needs an import of `pathlib`.
_ANY = {'read_text': 'read', 'read_bytes': 'read', 'iterdir': 'read', 'rglob': 'read', 'write_text': 'write', 'write_bytes': 'write', 'unlink': 'write',
        'symlink_to': 'write', 'hardlink_to': 'write', 'tofile': 'write', 'to_csv': 'write', 'to_parquet': 'write', 'to_excel': 'write',
        'to_pickle': 'write', 'to_sql': 'network', 'savefig': 'write'}
_PATHS = frozenset(('exists is_file is_dir is_symlink is_mount glob stat lstat readlink open mkdir touch rmdir rename chmod lchmod resolve samefile owner '
                    'expanduser').split())
# The same for the tables of pandas and polars, when the call says where to write.
_FRAMES = frozenset('to_csv to_excel to_json to_feather to_hdf to_html to_xml to_latex to_markdown to_stata to_orc write_csv write_json write_parquet'.split())
_PUTS = {'append': -1, 'add': -1, 'appendleft': -1, 'insert': 1, 'setdefault': 1, 'extend': 0, 'update': 0}       # which argument goes into a list or a table
_HIDDEN = frozenset('__subclasses__ __globals__ __code__ __closure__ __builtins__ f_globals f_locals f_back'.split())
# Python calls these itself.
_MAKES = ('__init__', '__new__', '__post_init__', '__init_subclass__', '__set_name__')
_LOOP = '__iter__ __next__ __aiter__ __anext__ __getitem__'.split()
_WITH = '__enter__ __exit__ __aenter__ __aexit__'.split()
_ITEMS = '__getitem__ __setitem__ __delitem__ __missing__'.split()
_SHOWS = '__str__ __repr__ __format__'.split()
_ASKS = {**dict.fromkeys('list tuple set frozenset sorted sum min max any all dict enumerate zip map filter iter next aiter anext'.split(), _LOOP),
         **dict.fromkeys('str repr print format ascii'.split(), _SHOWS), 'len': ['__len__'], 'bool': ['__bool__', '__len__'], 'int': ['__int__', '__index__'],
         'float': ['__float__', '__index__'], 'hash': ['__hash__'], 'bytes': ['__bytes__'], 'abs': ['__abs__'], 'reversed': ['__reversed__', *_LOOP],
         'round': ['__round__'], 'divmod': ['__divmod__', '__rdivmod__']}
_OPS = {'Add': 'add', 'Sub': 'sub', 'Mult': 'mul', 'Div': 'truediv', 'FloorDiv': 'floordiv', 'Mod': 'mod', 'Pow': 'pow', 'LShift': 'lshift', 'RShift': 'rshift',
        'BitOr': 'or', 'BitAnd': 'and', 'BitXor': 'xor', 'MatMult': 'matmul'}
_COMPARES = '__eq__ __ne__ __lt__ __le__ __gt__ __ge__ __contains__'.split() + _LOOP
# A library calls the methods of a class with one of its classes as a base (`run` of a thread), but these do not.
_QUIET_BASES = frozenset(('builtins typing typing_extensions abc enum collections dataclasses attr attrs pydantic types numbers contextlib sqlalchemy').split())
_COMMON = frozenset([name for kind in (dict, list, str, bytes, set, tuple, int, float) for name in dir(kind) if name[0] != '_']
                    + 'read readline readlines write writelines close flush seek tell fileno send throw acquire release put set'.split())
_BUILTINS = frozenset(dir(builtins)) | {'__import__', '__builtins__', 'open', 'input', 'exec', 'eval', 'compile', 'breakpoint',
                                         '__file__', '__name__', '__doc__', '__spec__', '__package__', '__path__', '__annotations__'}
_SAME_ITEMS = frozenset('list tuple set frozenset sorted reversed iter filter'.split())
_PLAIN_TYPES = frozenset('int str float bool bytes complex bytearray range None object type slice memoryview'.split())
_HOLDERS = frozenset(('list tuple set frozenset dict List Tuple Set FrozenSet Dict Sequence MutableSequence Iterable Iterator Collection Mapping '
                      'MutableMapping Generator AsyncIterator AsyncIterable deque Deque defaultdict DefaultDict OrderedDict AbstractSet').split())


def _runs(name):
    """Python calls such a method itself."""
    return name[:2] == '__' and name[-2:] == '__' and name not in _MAKES


def touches(name, called=False):
    """What a dotted name touches, by its longest known start; None for a module that is not known."""
    parts = name.lstrip('.').split('.')
    last = parts[-1]
    if last and len(parts) > 1 and (last.isupper() and not called or last[0].isupper() and last.endswith(('Error', 'Exception', 'Expired', 'Warning', 'Timeout')) or last == 'timeout'):
        return []                       # a constant or an exception
    for n in range(len(parts), 0, -1):
        found = _TOUCH.get('.'.join(parts[:n]))
        if found is not None:
            return found.split()
    return None


def _lasts(name):
    """What the result of a call of a library touches when somebody uses it."""
    if name in _DATA or any([name == start or name.startswith(start + '.') for start in _DATA_FROM]) and name != 'os.fdopen':
        return ()
    if name.startswith('numpy.random.') and name.split('.')[2] in ('default_rng', 'RandomState') or name == 'random.SystemRandom':
        return ('random',)
    found = touches(name, True)
    return ('unknown',) if found is None else tuple([e for e in found if e in ('read', 'write', 'network', 'processes', 'unknown', 'anything')])


def expand(words):
    out = []
    for word in words:
        if word not in EFFECTS and word not in _GROUPS:
            raise ValueError('`%s` is not a thing that code can need; the words are: files, %s' % (word, ', '.join(EFFECTS)))
        out += _GROUPS.get(word, (word,))
    return out


# ---- what the code has

class _Part:
    """One function, method, class or value, or the code outside of them, with what it does itself."""

    def __init__(self, file, name, line):
        self.file, self.name, self.line = file, name, line
        self.own, self.uses, self.perhaps, self.needs = {}, [], [], None
        self.all = {}                   # effect: (the text of the reason, line, part that does it)

    def add(self, effects, why, line):
        for effect in effects:
            self.own.setdefault(effect, (why, line))


class _Function(_Part):
    def __init__(self, file, name, node, scopes, owner=None):
        super().__init__(file.name, name, node.lineno)
        self.node, self.owner, self.home = node, owner, file
        self.outer = scopes             # for decorators and default values; the body does not see the names of its class
        self.scopes = (_bound(node, owner, self), *scopes[owner is not None:])


class _Class(_Part):
    """`made`: what happens when somebody makes one. The class itself: what an object of it does without a call by name."""

    def __init__(self, file, name, node, scopes):
        super().__init__(file.name, name, node.lineno)
        self.node, self.home, self.scopes = node, file, scopes
        self.made = _Part(file.name, name, node.lineno)
        self.members, self.bases, self.below, self.libraries = {}, [], [], []

    def family(self, up=True):
        """This class, its bases and (`up` false) the classes that have it as a base."""
        out = [self]
        for c in out:
            out += [b for b in (c.bases if up else c.below) if b not in out]
        return out

    def find(self, name, bases_only=False):
        """All that `name` can be on an object: its own, else the one of a base; also those of the classes below."""
        out = []
        for c in self.family()[bases_only:]:
            if name in c.members:
                out += c.members[name]
                break
        if not bases_only:
            for c in self.family(False)[1:]:
                out += c.members.get(name, ())
        return out


class _File:
    def __init__(self, name, text):
        self.name, self.tree, self.names, self.stars = name, ast.parse(text), {}, []
        self.scopes = (self.names,)
        self.paths = self.frames = False        # it imports `pathlib`, `pandas`


def _bound(node, owner, function):
    """The names that a function binds, with those of the functions inside it: name -> where the values come from."""
    names = {}

    def put(name, *source):
        names.setdefault(name, []).append(source)

    def params(f, first=None):
        a = f.args
        some = [*a.posonlyargs, *a.args]
        for i, x in enumerate([*some, *a.kwonlyargs]):
            if i == 0 and first is not None and some:
                put(x.arg, *first)
                continue
            put(x.arg, *(('kind', x.annotation) if x.annotation is not None else ('open',)))
        for x, value in [*zip(some[len(some) - len(a.defaults):], a.defaults), *zip(a.kwonlyargs, a.kw_defaults)]:
            if value is not None and not (isinstance(value, ast.Constant) and value.value is None):
                put(x.arg, 'value', value)
        for x in (a.vararg, a.kwarg):
            if x is not None:
                put(x.arg, *(('many', x.annotation) if x.annotation is not None else ('open',)))
    if not isinstance(node, ast.Lambda):
        marks = [ast.unparse(d) for d in node.decorator_list]
        first = None if owner is None or 'staticmethod' in marks else (('class', owner) if 'classmethod' in marks or node.name in ('__new__', '__init_subclass__')
                                                                      else ('object', owner))
        params(node, first)
    else:
        params(node)
    other, inside = set(), list(_inside(node))
    for x in inside:
        if isinstance(x, (ast.Global, ast.Nonlocal)):
            other.update(x.names)
        elif isinstance(x, (*_FUNCS, ast.Lambda)):
            params(x)
            if isinstance(x, _FUNCS):
                put(x.name, 'inner', x, function)
        elif isinstance(x, ast.ClassDef):
            put(x.name, 'counted')      # the function has what the code in it does
    for x in inside:
        _binds(x, put)
    function.globals = {name: names.pop(name) for name in other if name in names}
    return names


def _inside(node):
    todo = list(node.body) if isinstance(node.body, list) else [node.body]
    while todo:
        x = todo.pop()
        yield x
        todo += ast.iter_child_nodes(x)


def _binds(x, put):
    """The names that one node binds, but not those of a `def` or a `class`."""
    kind = type(x).__name__
    if kind == 'Import':
        for a in x.names:
            put(a.asname or a.name.split('.')[0], 'import', a.name if a.asname else a.name.split('.')[0], None)
    elif kind == 'ImportFrom':
        for a in x.names:
            if a.name != '*':
                put(a.asname or a.name, 'import', '.' * x.level + (x.module or ''), a.name)
    elif kind == 'Assign':
        for target in x.targets:
            _target(target, x.value, 'value', put)
    elif kind == 'AnnAssign':
        if isinstance(x.target, ast.Name):
            put(x.target.id, 'kind', x.annotation)
            if x.value is not None:
                put(x.target.id, 'value', x.value)
    elif kind == 'AugAssign' and isinstance(x.target, ast.Name):
        put(x.target.id, 'value', x.value)
    elif kind == 'NamedExpr':
        put(x.target.id, 'value', x.value)
    elif kind in ('For', 'AsyncFor', 'comprehension'):
        _target(x.target, x.iter, 'item', put)
    elif kind == 'withitem' and x.optional_vars is not None:
        _target(x.optional_vars, x.context_expr, 'value', put)
    elif kind == 'ExceptHandler' and x.name:
        put(x.name, 'plain')
    elif kind in ('MatchAs', 'MatchStar') and x.name:
        put(x.name, 'open')
    elif kind == 'MatchMapping' and x.rest:
        put(x.rest, 'open')


def _target(target, value, how, put):
    if isinstance(target, ast.Name):
        put(target.id, how, value)
    elif isinstance(target, (ast.Tuple, ast.List)):
        if how == 'value' and isinstance(value, (ast.Tuple, ast.List)) and len(value.elts) == len(target.elts):
            for t, v in zip(target.elts, value.elts):
                _target(t, v, 'value', put)
        else:
            for t in target.elts:
                _target(t, value, 'item' if how == 'value' else 'deep', put)
    elif isinstance(target, ast.Starred):
        _target(target.value, value, 'deep', put)


def _short(node):
    text = ast.unparse(node)
    return text if len(text) <= 60 else text[:57] + '...'


OPEN = ('open',)                        # nobody knows what it is
COUNTED = ('counted',)
PLAIN = ('plain',)


class _Project:
    """Things that an expression can be: ('library', name), ('result', name, effects) of a library, ('module', file),
    ('function', part), ('inner', node, part), ('class', part), ('object', part), ('super', part), ('many', things), PLAIN and OPEN."""

    def __init__(self, texts):
        self.files = {name: _File(name, text) for name, text in texts.items()}
        self.found, self.methods, self.values, self.memo, self.round, self.last, self.busy, self.cuts = [], {}, {}, {}, {}, {}, set(), 0
        self.classes, self.calls, self.marked, self.puts = [], {}, {}, []
        tops = []
        for file in self.files.values():
            top = _Part(file.name, '(the file itself)', 0)
            tops.append(top)
            self.collect(file, file.tree.body, '', None, file.scopes, top)
            file.top = top
        for c in self.classes:
            for base in c.node.bases:
                for t in self.what(base, c.scopes, c.home):
                    if t[0] == 'class' and t[1] is not c:
                        c.bases.append(t[1])
                        t[1].below.append(c)
                    elif t[0] == 'library':
                        c.libraries.append(t[1])
        for p in self.classes:          # a class with all methods of a `Protocol` counts as one of its classes
            shape = {name for c in p.family() for name, sources in c.members.items() if any([s[0] == 'function' for s in sources])}
            if shape and any([base.endswith('.Protocol') for base in p.libraries]):
                p.below += [c for c in self.classes if c not in p.family(False) and c not in p.family()
                            and shape <= {name for some in c.family() for name in some.members}]
        for one in self.puts:
            self.store(*one)
        self.memo.clear()
        for part in [*self.found]:
            self.deep(part, self.function, part)
        for c in self.classes:
            self.deep(c, self.class_part, c)
        for file in self.files.values():
            self.deep(file.top, self.top, file)
        self.found += tops

    def deep(self, part, work, x):
        try:
            work(x)
        except RecursionError:
            self.busy, self.round, self.last = set(), {}, {}
            part.add(['unknown'], 'the code is too deep to follow', part.line)

    # -- what goes into tables and lists after they were made
    def stores(self, x, scopes, file, f):
        """`TABLE[key] = value`, `LIST.append(value)` and `thing.name = value`, for `store`."""
        if isinstance(x, ast.Call):
            self.calls.setdefault(_last(x.func), []).append((x, scopes, file))
            if isinstance(x.func, ast.Attribute) and x.func.attr in _PUTS and (x.args or x.keywords):
                root, depth = _root(x.func.value)
                whole = x.func.attr in ('extend', 'update')
                if len(x.args) > max(_PUTS[x.func.attr], 0):
                    self.puts.append((root, depth - whole, x.args[_PUTS[x.func.attr]], scopes, file, f))
                if x.func.attr == 'update':
                    self.puts += [(root, depth, k.value, scopes, file, f) for k in x.keywords if k.arg]
        elif isinstance(x, ast.Assign):
            for t in x.targets:
                if isinstance(t, ast.Subscript):
                    self.puts.append((*_root(t.value), x.value, scopes, file, f))
                elif isinstance(t, ast.Attribute) and not (f is not None and f.owner is not None and isinstance(t.value, ast.Name) and t.value.id == _first(f.node)):
                    self.puts.append((t, 0, x.value, scopes, file, f))
        elif isinstance(x, ast.AugAssign) and isinstance(x.target, ast.Attribute):
            self.puts.append((x.target, 0, x.value, scopes, file, f))

    def store(self, root, depth, value, scopes, file, f):
        sources = [('from', ('value', value), scopes, file)]
        if f is not None and isinstance(value, ast.Name):       # an argument: what the calls and the `@` lines give
            sources += [('from', ('value', a), its, there) for a, its, there in self.given(f, value.id)]
            if value.id in _all_params(f.node):
                sources += self.marked.get(f.node.name, ())
        put = ('put', tuple(sources), depth) if depth else None
        homes = []
        if isinstance(root, ast.Name):
            for names in scopes:
                if root.id in names:
                    for s in names[root.id]:
                        home = self.home(s[1]) if s[0] == 'import' else None
                        homes.append((names, root.id) if home is None or s[2] is None else (home.names, s[2]))
                    break
        elif isinstance(root, ast.Attribute):
            for t in self.what(root.value, scopes, file):
                if t[0] == 'module':
                    homes.append((t[1].names, root.attr))
                elif t[0] in ('object', 'class'):
                    some = [c for c in t[1].family() if root.attr in c.members]
                    homes.append(((some or [t[1]])[0].members, root.attr))
        for names, name in homes:
            new = [put] if put else sources
            known = names.setdefault(name, [])
            known += [s for s in new if s not in known]

    def given(self, f, name):
        """The arguments that calls of `f` (by its name) give for the parameter `name`."""
        a = f.node.args
        names = [x.arg for x in [*a.posonlyargs, *a.args]][f.owner is not None and not any([_last(d) == 'staticmethod' for d in f.node.decorator_list]):]
        for call, scopes, file in self.calls.get(f.node.name, ()):
            some = [k.value for k in call.keywords if k.arg == name]
            if name in names and len(call.args) > names.index(name):
                some.append(call.args[names.index(name)])
            for x in some:
                yield x, scopes, file

    # -- the definitions
    def collect(self, file, body, prefix, owner, scopes, top):
        names = file.names if owner is None else owner.members

        def put(name, *source):
            names.setdefault(name, []).append(source)
        for x in body:
            if isinstance(x, _FUNCS):
                f = _Function(file, prefix + x.name, x, scopes, owner)
                put(x.name, 'function', f)
                self.found.append(f)
                for d in x.decorator_list:
                    self.marked.setdefault(_last(d), []).append(('function', f))
                    self.stores(d, scopes, file, None)
                for y in _inside(x):
                    self.stores(y, f.scopes, file, f)
                    if isinstance(y, _FUNCS):
                        for d in y.decorator_list:
                            self.marked.setdefault(_last(d), []).append(('inner', y, f))
                if owner is not None:
                    self.methods.setdefault(x.name, []).append(f)
                    for y in _inside(x):
                        self.attributes(y, x, owner, f)
                for name, sources in f.globals.items():
                    file.names.setdefault(name, []).extend([('from', source, f.scopes, file) if source[0] in ('value', 'item', 'deep', 'kind') else source for source in sources])
            elif isinstance(x, ast.ClassDef):
                c = _Class(file, prefix + x.name, x, scopes)
                put(x.name, 'class', c)
                self.classes.append(c)
                for d in x.decorator_list:
                    self.marked.setdefault(_last(d), []).append(('class', c))
                self.collect(file, x.body, c.name + '.', c, (c.members, *scopes), top)
            else:
                _binds(x, put)
                self.stores(x, scopes, file, None)
                if isinstance(x, ast.ImportFrom) and any([a.name == '*' for a in x.names]):
                    file.stars.append('.' * x.level + (x.module or ''))
                if isinstance(x, (ast.Import, ast.ImportFrom)):
                    file.frames |= any([a.name in ('pandas', 'polars') or getattr(x, 'module', None) in ('pandas', 'polars') for a in x.names])
                    file.paths |= any(['pathlib' in (a.name, getattr(x, 'module', None)) for a in x.names])
                for inner in ast.iter_child_nodes(x):
                    self.collect(file, [inner], prefix, owner, scopes, top)

    def attributes(self, x, method, owner, f):
        """`self.name = value` in a method."""
        some = [*method.args.posonlyargs, *method.args.args]
        if not some:
            return

        def mine(t):
            return isinstance(t, ast.Attribute) and isinstance(t.value, ast.Name) and t.value.id == some[0].arg

        def put(target, how, value):
            if mine(target):
                owner.members.setdefault(target.attr, []).append(('from', (how, value), f.scopes, f.home))
            elif isinstance(target, (ast.Tuple, ast.List)):
                for t in target.elts:
                    put(t, 'item', value)
        if isinstance(x, ast.Assign):
            for target in x.targets:
                put(target, 'value', x.value)
        elif isinstance(x, ast.AnnAssign):
            put(x.target, 'kind', x.annotation)
            if x.value is not None:
                put(x.target, 'value', x.value)
        elif isinstance(x, ast.withitem) and x.optional_vars is not None:
            put(x.optional_vars, 'value', x.context_expr)

    def home(self, module):
        """The file of the project that a module name means."""
        name = module.lstrip('.')
        if name in self.files:
            return self.files[name]
        last = name.rpartition('.')[2]
        return self.files.get(last) if last and (module[0] == '.' or name.split('.')[0] not in _TOUCH) else None

    def lookup(self, name, scopes, file):
        """Where a name comes from; the file goes along, because an import can lead to another one."""
        for names in scopes:
            if name in names:
                return names[name]
        for star in file.stars:
            home = self.home(star)
            if name in home.names if home is not None and home is not file else name not in _BUILTINS and star + '.' + name in _TOUCH:
                return [('import', star, name)]
        if name in _BUILTINS:
            return [('import', 'builtins', name)]
        for star in file.stars:         # nobody knows if the library has the name
            if self.home(star) is None and touches(star) != []:
                return [('import', star, name)]
        return []

    # -- what an expression is
    def what(self, x, scopes, file):
        """The things that `x` can be. In a circle (`x = x.next`) the first answer has too little: then all of the
        circle is done again with the answers of the round before."""
        key = (id(x), id(scopes[0]))
        if type(x) is ast.Name:         # all places of a name share one answer
            at = next(iter([i for i, names in enumerate(scopes) if x.id in names]), None)
            scopes = scopes if at is None else scopes[at:]
            key = (0, x.id, id(file) if at is None else id(scopes[0]))
        for table in self.memo, self.round:
            if key in table:
                return table[key]
        if key in self.busy:
            self.cuts += 1
            return self.last.get(key, set())
        first, cuts = not any([type(k[0]) is int for k in self.busy]), self.cuts
        for _ in range(4):
            self.busy.add(key)
            try:
                found = self.kinds(x, scopes, file)
            finally:
                self.busy.discard(key)
            if cuts == self.cuts:
                self.memo[key] = found
                return found
            self.round[key] = found
            if not first:
                return found
            same = all([self.last.get(k) == v for k, v in self.round.items()])
            self.last.update(self.round)
            self.round = {}
            if same:
                break
        self.memo.update(self.last)
        self.last = {}
        return found

    def source(self, source, scopes, file):
        how = source[0]
        if how == 'from':
            return self.source(source[1], source[2], source[3])
        if how == 'value':
            return self.what(source[1], scopes, file)
        if how in ('item', 'deep'):
            found = self.items(self.what(source[1], scopes, file))
            return self.items(found) | {t for t in found if t[0] in ('function', 'inner', 'class', 'object')} if how == 'deep' else found
        if how == 'put':
            out = set()
            for s in source[1]:
                out |= self.source(s, scopes, file)
            for _ in range(source[2]):
                out = {('many', frozenset(out))}
            return out
        if how == 'kind':
            return self.annotation(source[1], scopes, file)
        if how == 'many':
            return {('many', frozenset(self.annotation(source[1], scopes, file)))}
        if how == 'import':
            return self.imported(source[1], source[2])
        return {source}

    def imported(self, module, there):
        home = self.home(module)
        if home is None:
            inner = self.home(module + '.' + there) if there and module.strip('.') == '' or there and self.home('.' + there) and touches(module) is None else None
            return {('module', inner)} if inner else {('library', module.lstrip('.') if there is None else module.lstrip('.') + '.' + there)}
        if there is None:
            return {('module', home)}
        key = (home.name, there)
        if key in self.busy:
            return {OPEN}
        self.busy.add(key)
        try:
            return self.member(('module', home), there)
        finally:
            self.busy.discard(key)

    def items(self, things):
        out = set()
        for t in things:
            if t[0] == 'many':
                out |= t[1]
            elif t[0] == 'result':
                out.add(t)
            elif t != PLAIN:
                out.add(OPEN)
        return out or {PLAIN if PLAIN in things else OPEN}

    def member(self, t, name):
        """What `name` of a thing is."""
        how = t[0]
        if how == 'library':
            return {('library', t[1] + '.' + name)}
        if how == 'module':
            home = t[1]
            sources = self.lookup(name, home.scopes, home)
            if sources and sources[0][:2] == ('import', 'builtins') and name not in home.names:
                sources = []
            out = set()
            for s in sources:
                out |= self.source(s, home.scopes, home)
            return out or {OPEN}
        if how in ('class', 'object', 'super'):
            c, out = t[1], set()
            for s in c.find(name, how == 'super'):
                out |= self.source(s, (c.members, *c.scopes), c.home)
            if not out:
                out = {('library', base + '.' + name) for some in c.family() for base in some.libraries} or {OPEN}
            return out
        if how == 'result':
            full, effects = t[1] + '.' + name, t[2]
            if t[1] == 'pathlib.Path':
                return {('library', full)} if full in _TOUCH or name in ('open', 'joinpath') or name[:5] == 'with_' or name == 'relative_to' else (
                    {('result', 'pathlib.Path', ())} if name == 'parent' else {('many', frozenset([('result', 'pathlib.Path', ())]))} if name == 'parents' else {PLAIN})
            return {('of', full, effects)}
        return {PLAIN} if how in ('plain', 'many') else {t if t == COUNTED else OPEN}

    def kinds(self, x, scopes, file):
        kind = type(x).__name__
        if kind == 'Name':
            out = set()
            for s in self.lookup(x.id, scopes, file):
                out |= self.source(s, scopes, file)
            return out or {OPEN}
        if kind == 'Attribute':
            out = set()
            for t in self.what(x.value, scopes, file):
                if x.attr == '__class__' and t[0] == 'object':
                    out.add(('class', t[1]))
                    continue
                for m in self.member(t, x.attr):
                    if m[0] == 'of':    # a part of an open thing, but not the result of a call
                        m = PLAIN if x.attr in _VALUES else ('result', m[1], m[2])
                    elif m[0] == 'function' and any([isinstance(d, ast.Name) and d.id in ('property', 'cached_property') for d in m[1].node.decorator_list]):
                        out |= self.returns(m[1].node, m[1])
                        continue
                    out.add(m)
            return out
        if kind == 'Call':
            return self.call(x, scopes, file)
        if kind in ('Constant', 'JoinedStr', 'Compare', 'FormattedValue', 'TemplateStr'):
            return {PLAIN}
        if kind in ('List', 'Tuple', 'Set', 'Dict'):
            out = set()
            for v in x.values if kind == 'Dict' else x.elts:
                out |= self.items(self.what(v.value, scopes, file)) if isinstance(v, ast.Starred) else self.what(v, scopes, file)
            return {('many', frozenset(out))}
        if kind in ('ListComp', 'SetComp', 'GeneratorExp', 'DictComp'):
            return {('many', frozenset(self.what(x.value if kind == 'DictComp' else x.elt, scopes, file)))}
        if kind == 'Subscript':
            things = self.what(x.value, scopes, file)
            if isinstance(x.slice, ast.Slice):
                return things
            return {PLAIN} if any([t[0] == 'library' for t in things]) else self.items(things)
        if kind == 'BinOp':
            both = self.what(x.left, scopes, file) | self.what(x.right, scopes, file)
            path = ('result', 'pathlib.Path', ())
            if isinstance(x.op, ast.Div) and (path in both or OPEN in both):
                return {path if path in both else OPEN}         # `folder / 'name'`: the text does not tell what the folder is
            return {t for t in both if t[0] == 'many'} or ({PLAIN} if PLAIN in both else {OPEN})
        if kind == 'UnaryOp':
            return {PLAIN}
        if kind in ('IfExp', 'BoolOp'):
            out = set()
            for v in x.values if kind == 'BoolOp' else (x.body, x.orelse):
                out |= self.what(v, scopes, file)
            return out
        if kind in ('NamedExpr', 'Await', 'Starred'):
            return self.what(x.value, scopes, file)
        return {OPEN}

    def returns(self, node, part):
        out = self.annotation(node.returns, part.scopes, part.home) if node.returns is not None else set()
        if isinstance(node, ast.AsyncFunctionDef) or OPEN in out or not out:
            for y in _gives(node):
                if isinstance(y, ast.Return) and y.value is not None:
                    out |= self.what(y.value, part.scopes, part.home)
                elif isinstance(y, (ast.Yield, ast.YieldFrom)):
                    out.add(OPEN)
        return out or {PLAIN}

    def call(self, x, scopes, file):
        out = set()
        for t in self.what(x.func, scopes, file):
            how = t[0]
            if how == 'library':
                out |= self.result(t[1], x, scopes, file)
            elif how == 'class':
                out.add(('object', t[1]))
            elif how == 'function':
                out |= self.returns(t[1].node, t[1])
            elif how == 'inner':
                out |= self.returns(t[1], t[2])
            elif how == 'object':
                for m in t[1].find('__call__'):
                    if m[0] == 'function':
                        out |= self.returns(m[1].node, m[1])
            elif how in ('result', 'counted'):       # the attribute of an open thing was `result` already
                out.add(t)
            elif how == 'plain' and isinstance(x.func, ast.Attribute):
                values = self.what(x.func.value, scopes, file)
                many = {v for v in values if v[0] == 'many'}
                out |= (self.items(many) if x.func.attr in ('pop', 'get', 'popleft', 'setdefault') else many) if many else {PLAIN}
            else:
                out.add(OPEN)
        return out or {OPEN}

    def result(self, name, x, scopes, file):
        module, _, last = name.rpartition('.')
        if module == 'builtins':
            if last == 'super':
                for names in scopes:
                    for sources in names.values():
                        for s in sources:
                            if s[0] in ('object', 'class') and s[1].node is not None and names is scopes[0]:
                                return {('super', s[1])}
                return {OPEN}
            if last == 'type' and len(x.args) == 1:
                return {('class', t[1]) if t[0] == 'object' else PLAIN for t in self.what(x.args[0], scopes, file)}
            if last in _SAME_ITEMS and x.args:
                return {('many', frozenset(self.items(self.what(x.args[-1], scopes, file))))}
            if last in ('next', 'min', 'max') and x.args:
                return self.items(self.what(x.args[0], scopes, file))
            if last in ('enumerate', 'zip', 'map', 'vars', 'dict'):
                some = set()
                for a in x.args:
                    some |= self.items(self.what(a, scopes, file))
                return {('many', frozenset(some | ({OPEN} if last == 'map' else set())))}
            if last == 'getattr':
                return self.what(_attribute(x), scopes, file) if _attribute(x) else {OPEN}
            if last != 'open':
                return {PLAIN}
        if name in ('pathlib.Path', 'pathlib.PosixPath') or module == 'pathlib.Path' and last in _PATH_PARTS:
            return {('result', 'pathlib.Path', ())}
        if module == 'pathlib.Path' and last in _PATH_LISTS:
            return {('many', frozenset([('result', 'pathlib.Path', ())]))}
        if name in ('copy.copy', 'copy.deepcopy', 'typing.cast', 'contextlib.closing') and x.args:
            return self.what(x.args[-1], scopes, file)
        if name == 'xml.etree.ElementTree.parse':
            return {('result', 'xml.etree.ElementTree.ElementTree', ())}
        lasts = _lasts(name)
        if name in _MODES:
            lasts = tuple(self.mode(name, x))
        return {PLAIN} if not lasts and touches(name) and name not in ('os.scandir',) else {('result', name, lasts)}

    def mode(self, name, call):
        at, mode = _MODES[name]
        if len(call.args) > at:
            mode = call.args[at]
        for k in call.keywords:
            if k.arg in ('mode', None):
                mode = k.value
        if not isinstance(mode, str):
            if not (isinstance(mode, ast.Constant) and isinstance(mode.value, str)):
                return _BOTH.split()
            mode = mode.value
        return _BOTH.split() if '+' in mode else ['write'] if set(mode) & set('wax') else ['read']

    def annotation(self, x, scopes, file):
        kind = type(x).__name__
        if kind == 'Constant':
            if isinstance(x.value, str):
                try:
                    return self.annotation(ast.parse(x.value, mode='eval').body, scopes, file)
                except SyntaxError:
                    return {OPEN}
            return {PLAIN}
        if kind == 'BinOp':
            return self.annotation(x.left, scopes, file) | self.annotation(x.right, scopes, file)
        if kind == 'Subscript':
            name = (ast.unparse(x.value)).rpartition('.')[2]
            args = x.slice.elts if isinstance(x.slice, ast.Tuple) else [x.slice]
            if name in ('Optional', 'Union', 'Annotated', 'ClassVar', 'Final', 'Required', 'NotRequired', 'ReadOnly'):
                out = set()
                for a in args[:1] if name == 'Annotated' else args:
                    out |= self.annotation(a, scopes, file)
                return out
            if name in ('Literal', 'LiteralString'):
                return {PLAIN}
            if name in _HOLDERS:
                if name in ('Generator', 'dict', 'Dict', 'Mapping', 'MutableMapping', 'defaultdict', 'DefaultDict', 'OrderedDict'):
                    args = args[:1] if name == 'Generator' else args[1:]
                some = set()
                for a in args:
                    if not (isinstance(a, ast.Constant) and a.value is ...):
                        some |= self.annotation(a, scopes, file)
                return {('many', frozenset(some))}
            return self.annotation(x.value, scopes, file)
        if kind == 'Name' and x.id in _PLAIN_TYPES:
            return {PLAIN}
        if kind == 'Name' and x.id in _HOLDERS and x.id[0].islower():
            return {('many', frozenset([OPEN]))}
        out = set()
        for t in self.what(x, scopes, file):
            if t[0] == 'class':
                out.add(('object', t[1]))
            elif t[0] == 'library' and t[1].split('.')[0] not in ('typing', 'builtins', 'collections', 'types', 'typing_extensions'):
                out.add(('result', 'pathlib.Path' if t[1].startswith('pathlib.') else t[1], _lasts(t[1])))
            elif t[0] == 'library' and t[1].endswith(('TextIO', 'BinaryIO', 'IO')):
                out.add(PLAIN)
            else:
                out.add(OPEN)
        return out

    # -- what the parts do
    def function(self, f):
        node = f.node
        for d in node.decorator_list:
            words = self.needs(d, f.outer, f.home)
            if words is not None:
                f.needs = words
            else:
                self.walk(f, d, f.outer, f.home)
        for value in [*node.args.defaults, *node.args.kw_defaults]:
            if value is not None:
                self.hold(f, value, f.outer, f.home)
        for x in node.body:
            self.walk(f, x, f.scopes, f.home)

    def class_part(self, c):
        inner = (c.members, *c.scopes)
        for d in c.node.decorator_list:
            words = self.needs(d, c.scopes, c.home)
            if words is None:
                self.hold(c.made, d, c.scopes, c.home)
                continue
            for sources in c.members.values():
                for s in sources:
                    if s[0] == 'function' and s[1].needs is None:
                        s[1].needs = words
        c.made.uses.append(c)
        for some in c.family():
            for name, sources in some.members.items():
                if name in _MAKES or _runs(name) or name[0] != '_' and any([base.split('.')[0] not in _QUIET_BASES for base in some.libraries]):
                    (c.made if name in _MAKES else c).uses += [s[1] for s in sources if s[0] == 'function']
            for base in some.libraries:
                found = touches(base)
                c.add(['unknown'] if found is None else found, 'a kind of ' + base, some.line)
        for x in c.node.body:           # `field(default_factory=f)`: it runs for each new object
            if isinstance(x, (ast.Assign, ast.AnnAssign)) and isinstance(x.value, ast.Call):
                for k in x.value.keywords:
                    if k.arg in ('default_factory', 'factory', 'default'):
                        self.hold(c.made, k.value, inner, c.home)

    def top(self, file):
        def go(body, scopes):
            for x in body:
                if isinstance(x, _DEFS):
                    for d in x.decorator_list:
                        if self.needs(d, scopes, file) is None:
                            self.walk(file.top, d, scopes, file)
                    if isinstance(x, ast.ClassDef):
                        for b in [*x.bases, *[k.value for k in x.keywords]]:
                            if not isinstance(b, (ast.Name, ast.Attribute)):
                                self.walk(file.top, b, scopes, file)
                        c = next(iter([c for c in self.classes if c.node is x]), None)
                        go(x.body, (c.members, *scopes) if c else scopes)
                    else:
                        for value in [*x.args.defaults, *x.args.kw_defaults]:
                            if value is not None and not isinstance(value, (ast.Name, ast.Attribute, ast.Lambda)):
                                self.walk(file.top, value, scopes, file)
                elif isinstance(x, (ast.If, ast.Try, ast.With, ast.For, ast.While, ast.TryStar, ast.AsyncWith, ast.AsyncFor)):
                    blocks = [getattr(x, name, ()) for name in ('body', 'orelse', 'finalbody')] + [h.body for h in getattr(x, 'handlers', ())]
                    for y in ast.iter_child_nodes(x):
                        if not isinstance(y, (ast.stmt, ast.ExceptHandler)):
                            self.walk(file.top, y, scopes, file)
                    for block in blocks:
                        go(block, scopes)
                else:
                    self.walk(file.top, x, scopes, file)
        go(file.tree.body, file.scopes)

    def needs(self, d, scopes, file):
        """The words of `@needs('files', ...)`; None for another decorator."""
        func = d.func if isinstance(d, ast.Call) else d
        if ('library', 'ptl_verify.needs') not in self.what(func, scopes, file):
            return None
        if func is d:
            raise ValueError('%s.py:%d: write `@needs()` or `@needs(\'files\')`: without the brackets it says nothing' % (file.name, d.lineno))
        for a in [*d.args, *d.keywords]:
            if not isinstance(a, ast.Constant):
                raise ValueError('%s.py:%d: `@needs` takes words, such as `@needs(\'files\')`' % (file.name, d.lineno))
        return expand([a.value for a in d.args])

    def walk(self, part, x, scopes, file, call=None):
        """Put down what the code does when it runs. `call`: the call that `x` is the function of."""
        kind = type(x).__name__
        if kind == 'Name':
            if isinstance(x.ctx, ast.Load):
                for s in self.lookup(x.id, scopes, file):
                    self.mention(part, s, x.id, x, call, scopes, file)
        elif kind == 'Attribute':
            self.attribute(part, x, scopes, file, call)
        elif kind == 'Call':
            things = self.what(x.func, scopes, file)
            if ('library', 'builtins.getattr') in things:
                name = _attribute(x)
                if name is not None:
                    self.walk(part, name, scopes, file)
                elif x.args and any([t[0] in ('library', 'module', 'open') and t != OPEN for t in self.what(x.args[0], scopes, file)]):
                    part.add(['anything'], _short(x), x.lineno)
                elif len(x.args) > 1:
                    start = _start(x.args[1])
                    for t in self.what(x.args[0], scopes, file):
                        if t[0] in ('object', 'class'):
                            some = [s[1] for c in dict.fromkeys(t[1].family() + t[1].family(False)) for n, sources in c.members.items()
                                    for s in sources if s[0] == 'function' and n.startswith(start) and not _runs(n)]
                            if start:
                                part.uses += some
                            else:
                                part.perhaps += [(f, _short(x)) for f in some if f is not part]
            self.walk(part, x.func, scopes, file, x)
            self.called(part, things, x)
            if not (isinstance(x.func, ast.Attribute) and x.func.attr in _PUTS):
                for a in [*x.args, *[k.value for k in x.keywords]]:
                    if isinstance(a, (ast.Name, ast.Subscript)):
                        self.called(part, [t for t in self.what(a, scopes, file) if t[0] == 'function'], x)
            for t in things:
                if t[0] == 'library' and t[1][:9] == 'builtins.' and t[1][9:] in _ASKS:
                    for a in x.args:
                        self.asks(part, a, _ASKS[t[1][9:]], scopes, file)
            tests = any([t in things for t in (('library', 'builtins.isinstance'), ('library', 'builtins.issubclass'))])
            args = x.args[:1] if tests else x.args
            if ('library', 'builtins.getattr') in things and args and all([t[0] in ('library', 'module') for t in self.what(args[0], scopes, file)]):
                args = args[1:]
            for a in [*args, *x.keywords]:
                self.walk(part, a, scopes, file)
        elif kind in ('Import', 'ImportFrom'):
            for a in x.names:
                module = a.name if kind == 'Import' else '.' * x.level + (x.module or '')
                things = self.imported(module, None if kind == 'Import' or a.name == '*' else a.name)
                home = self.home(module)
                if home is not None:
                    part.uses.append(home.top)
                elif any([t[0] == 'module' for t in things]):
                    part.uses += [t[1].top for t in things if t[0] == 'module']
                elif touches(module) is None and part is not file.top:
                    part.add(['unknown'], 'import ' + module, x.lineno)
        elif kind == 'AnnAssign':
            for y in (x.target, x.value):
                if y is not None:
                    self.walk(part, y, scopes, file)
        elif kind == 'ExceptHandler':
            for y in x.body:
                self.walk(part, y, scopes, file)
        elif isinstance(x, (*_FUNCS, ast.Lambda)):
            for d in getattr(x, 'decorator_list', ()):
                if self.needs(d, scopes, file) is not None:
                    raise ValueError('%s.py:%d: `@needs` has no effect on a function inside a function; put it on the outer one' % (file.name, d.lineno))
            for y in [*getattr(x, 'decorator_list', ()), *x.args.defaults, *x.args.kw_defaults, *(x.body if isinstance(x.body, list) else [x.body])]:
                if y is not None:
                    self.walk(part, y, scopes, file)
        elif kind != 'TypeAlias':
            if kind == 'Subscript':
                self.asks(part, x.value, _ITEMS, scopes, file)
            elif kind in ('For', 'AsyncFor', 'comprehension'):
                self.asks(part, x.iter, _LOOP, scopes, file)
            elif kind == 'withitem':
                self.asks(part, x.context_expr, _WITH, scopes, file)
            elif kind == 'Await':
                self.asks(part, x.value, ['__await__'], scopes, file)
            elif kind == 'FormattedValue':
                self.asks(part, x.value, _SHOWS, scopes, file)
            elif kind in ('BinOp', 'AugAssign'):
                for y in (x.left, x.right) if kind == 'BinOp' else (x.target, x.value):
                    self.asks(part, y, ['__%s%s__' % (side, _OPS[type(x.op).__name__]) for side in ('', 'r', 'i')], scopes, file)
            elif kind == 'Compare':
                for y in (x.left, *x.comparators):
                    self.asks(part, y, _COMPARES, scopes, file)
            for y in ast.iter_child_nodes(x):
                self.walk(part, y, scopes, file)

    def called(self, part, things, x):
        """A call of a thing that no name shows: from a table, a list or a result."""
        for t in things:
            if t[0] in ('function', 'class'):
                self.touch(part, t, x.func, x)
            elif t[0] == 'inner':
                part.uses.append(t[2])
            elif t[0] == 'object':
                part.uses += [s[1] for s in t[1].find('__call__') if s[0] == 'function']

    def asks(self, part, x, names, scopes, file):
        """An operator or a statement calls these methods of an object of the project."""
        for t in self.what(x, scopes, file):
            if t[0] == 'object':
                part.uses += [s[1] for name in names for s in t[1].find(name) if s[0] == 'function']

    def mention(self, part, source, name, x, call, scopes, file):
        """Code names something: a function (it can call it), a library, or a value from outside."""
        how = source[0]
        if how == 'import':
            for t in self.imported(source[1], source[2]):
                self.touch(part, t, x, call)
            home = self.home(source[1])
            if home is not None and source[2] is not None:
                for s in self.lookup(source[2], home.scopes, home):
                    if s[0] != 'import':
                        self.mention(part, s, source[2], x, call, home.scopes, home)
        elif how in ('function', 'class'):
            self.touch(part, source, x, call)
        elif how in ('from', 'value', 'item', 'deep') and (how == 'from' or name not in scopes[0] or scopes[0] is file.names):
            home = next(iter([names for names in scopes if name in names]), None)
            if home is file.names or how == 'from':
                part.uses.append(self.value(source, name, file, file.scopes))

    def value(self, source, name, file, scopes):
        """The part that stands for what a variable of a file or an object holds."""
        key = id(source)
        if key not in self.values:
            held = self.values[key] = _Part(file.name, name, 0)
            held.keep = source          # its `id` stays the one of this source
            if source[0] == 'from':
                source, scopes, file = source[1:]
            if source[0] in ('value', 'item', 'deep'):
                held.file = file.name
                self.hold(held, source[1], scopes, file)
        return self.values[key]

    def hold(self, part, x, scopes, file):
        """Put down what somebody can do who gets the value of `x`."""
        kind = type(x).__name__
        if kind == 'Lambda':
            self.walk(part, x, scopes, file)
        elif kind in ('Name', 'Attribute'):
            if not all([t == PLAIN for t in self.what(x, scopes, file)]):
                self.walk(part, x, scopes, file)
        elif kind == 'Call':
            for t in self.what(x, scopes, file):
                if t[0] == 'result':
                    part.add(t[2], _short(x), x.lineno)
                elif t[0] == 'object':
                    part.uses.append(t[1])
                elif t[0] in ('function', 'inner'):
                    part.uses.append(t[1] if t[0] == 'function' else t[2])
            plain = all([t[0] == 'library' and t[1].startswith('builtins.') and t[1][9:] not in ('map', 'filter', 'iter') for t in self.what(x.func, scopes, file)])
            kinds = ('function', 'inner', 'library')
            if not any([t[0] == 'library' and t[1] not in _WRAPPERS for t in self.what(x.func, scopes, file)]):
                kinds += ('result', 'many')
            for a in () if plain else [*x.args, *[k.value for k in x.keywords]]:
                if isinstance(a, ast.Lambda) or any([t[0] in kinds for t in self.what(a, scopes, file)]):
                    self.hold(part, a, scopes, file)
        elif kind == 'Subscript':
            if any([t[0] == 'many' for t in self.what(x.value, scopes, file)]):
                self.hold(part, x.value, scopes, file)
        elif kind not in ('Constant', 'JoinedStr', 'Compare', 'UnaryOp'):
            for y in ast.iter_child_nodes(x):
                if isinstance(y, (ast.expr, ast.comprehension)) and not (kind == 'comprehension' and y is not x.iter):
                    self.hold(part, y, scopes, file)

    def touch(self, part, t, x, call):
        """`x` names the thing `t`."""
        how = t[0]
        if how == 'library':
            name = t[1]
            effects = touches(name, call is not None)
            if not effects and effects is not None and name.rpartition('.')[2] in _ANY:
                effects = _ANY[name.rpartition('.')[2]].split()       # `plt.savefig`
            if name in _MODES and call is not None:
                effects = self.mode(name, call)
            elif name == 'pathlib.Path.open':
                effects = _BOTH.split()
            elif name == 'logging.basicConfig' and (call is None or any([k.arg in ('filename', None) for k in call.keywords])):
                effects = ['write']
            elif name == 'time.strftime' and (call is None or len(call.args) < 2):
                effects = ['clock']
            part.add(['unknown'] if effects is None else effects, _short(call if call is not None else x), x.lineno)
        elif how == 'function':
            part.uses.append(t[1])
        elif how == 'class':
            part.uses.append(t[1].made)

    def attribute(self, part, x, scopes, file, call):
        name, base = x.attr, x.value
        things = self.what(base, scopes, file)
        text = _short(call if call is not None else x)
        if name in _HIDDEN:
            part.add(['anything'], text, x.lineno)
        direct = isinstance(base, (ast.Name, ast.Attribute))
        inner = True                    # look at `base` too
        for t in things:
            how = t[0]
            if how in ('library', 'module'):
                inner = inner and not direct
                for m in self.member(t, name):
                    if m[0] == 'library':
                        self.touch(part, m, x, call)
                if how == 'module':
                    for s in t[1].names.get(name, ()) or self.lookup(name, t[1].scopes, t[1]):
                        if s[:2] != ('import', 'builtins'):
                            self.mention(part, s, name, x, call, t[1].scopes, t[1])
            elif how in ('class', 'object', 'super'):
                if how == 'class' and direct:
                    inner = False
                found = t[1].find(name, how == 'super')
                for s in found:
                    if s[0] in ('function', 'class'):
                        self.touch(part, s, x, call)
                    elif isinstance(x.ctx, ast.Load) and s[0] in ('from', 'value'):
                        part.uses.append(self.value(s, '%s.%s' % (t[1].name, name), t[1].home, (t[1].members, *t[1].scopes)))
                if not found:
                    for m in self.member(t, name):
                        if m[0] == 'library':
                            self.touch(part, m, x, call)
                    for some in t[1].family(False)[1:] if how == 'object' else ():
                        for s in some.find(name):
                            if s[0] == 'function':
                                self.touch(part, s, x, call)
            elif how == 'result':
                full = t[1] + '.' + name
                if t[1] == 'pathlib.Path':
                    self.touch(part, ('library', full), x, call)
                elif full in _TOUCH:
                    part.add(_TOUCH[full].split(), text, x.lineno)
                elif _frame(name, call) and t[1].split('.')[0] in ('pandas', 'polars') or name == 'save' and t[1].startswith('PIL.'):
                    part.add(['write'], text, x.lineno)
                elif name in _ANY and name not in _FRAMES:
                    part.add(_ANY[name].split(), text, x.lineno)
                else:
                    part.add(t[2], text, x.lineno)
            elif t == OPEN and isinstance(x.ctx, ast.Load):
                self.nobody_knows(part, x, call, text, file)
        if inner:
            self.walk(part, base, scopes, file)

    def nobody_knows(self, part, x, call, text, file):
        name, some = x.attr, self.methods.get(x.attr, ())
        if name in _FRAMES:
            if (file.frames or name in _ANY) and _frame(name, call):
                part.add(['write'], text, x.lineno)
        elif name in _ANY:
            part.add(_ANY[name].split(), text, x.lineno)
        elif file.paths and name in _PATHS:
            if not (name == 'open' and call is None or name == 'rename' and call is not None and (len(call.args) + len(call.keywords) != 1
                    or any([k.arg != 'target' for k in call.keywords]) or call.args and isinstance(call.args[0], ast.Dict))):
                self.touch(part, ('library', 'pathlib.Path.' + name), x, call)
        elif file.paths and name == 'replace' and call is not None and len(call.args) == 1 and not call.keywords and not isinstance(call.args[0], ast.Dict):
            part.add(['write'], text, x.lineno)     # the one of a text has two
        if name in _COMMON:
            part.perhaps += [(f, _short(x.value)) for f in some]
        else:
            part.uses += some


def _frame(name, call):
    """`table.to_csv(path)`: without a place it gives a text."""
    return name in _FRAMES and (call is None or bool(call.args) or any([k.arg in (None, 'path_or_buf', 'path', 'buf', 'excel_writer', 'file') for k in call.keywords]))


def _last(x):
    """`c` for `a.b.c`, and for a call of it."""
    while isinstance(x, ast.Call):
        x = x.func
    return x.attr if isinstance(x, ast.Attribute) else x.id if isinstance(x, ast.Name) else ''


def _root(x):
    """The list or table that `T[key].append` changes, and how deep the new value is in it."""
    depth = 1
    while True:
        if isinstance(x, ast.Subscript):
            x = x.value
        elif isinstance(x, ast.Call) and isinstance(x.func, ast.Attribute) and x.func.attr in ('setdefault', 'get'):
            x = x.func.value
        else:
            return x, depth
        depth += 1


def _first(node):
    some = [*node.args.posonlyargs, *node.args.args]
    return some[0].arg if some else None


def _all_params(node):
    """The parameters of a function and of the functions inside it."""
    return {x.arg for y in ast.walk(node) if isinstance(y, (*_FUNCS, ast.Lambda)) for x in [*y.args.posonlyargs, *y.args.args, *y.args.kwonlyargs]}


def _start(x):
    """The constant start of a text that the code makes: `'do_' + name`."""
    while isinstance(x, ast.BinOp):
        x = x.left
    if isinstance(x, ast.JoinedStr) and x.values:
        x = x.values[0]
    return x.value if isinstance(x, ast.Constant) and isinstance(x.value, str) else ''


def _attribute(call):
    """`getattr(x, 'name')` as `x.name`."""
    if len(call.args) < 2 or not (isinstance(call.args[1], ast.Constant) and isinstance(call.args[1].value, str)):
        return None
    if not hasattr(call, 'as_attribute'):
        call.as_attribute = ast.copy_location(ast.Attribute(value=call.args[0], attr=call.args[1].value, ctx=ast.Load()), call)
    return call.as_attribute


def _gives(node):
    """The `return` and `yield` nodes of a function."""
    if not hasattr(node, 'gives'):
        node.gives, todo = [], list(node.body)
        while todo:
            x = todo.pop()
            if isinstance(x, (ast.Return, ast.Yield, ast.YieldFrom)):
                node.gives.append(x)
            if not isinstance(x, (*_DEFS, ast.Lambda)):
                todo += ast.iter_child_nodes(x)
    return node.gives


def functions(texts):
    """Every function of the files (name: text) with what it and the parts that it uses can touch."""
    project = _Project(texts)
    everyone, links = [*project.found], {}
    seen = {id(p) for p in everyone}
    for p in everyone:
        p.all = {effect: (why, line, p) for effect, (why, line) in p.own.items()}
        for other in [*p.uses, *[f for f, _ in p.perhaps]]:
            if id(other) not in seen:
                seen.add(id(other))
                everyone.append(other)
        for other in {id(o): o for o in p.uses if o is not p}.values():
            links.setdefault(id(other), []).append(p)
    todo = [p for p in everyone if p.all]
    while todo:                         # the reasons go up to each part that uses this one
        p = todo.pop()
        for user in links.get(id(p), ()):
            new = [effect for effect in p.all if effect not in user.all]
            if new:
                user.all.update({effect: p.all[effect] for effect in new})
                todo.append(user)
    return project.found


def effects(texts, allow=None):
    """The list of `potato effects`, ready for JSON. `allow`: what every function can need at most."""
    allow = None if allow is None else expand(allow)
    out = []
    for f in functions(texts):
        item = {'file': f.file, 'name': f.name, 'line': f.line, 'effects': []}
        for effect in EFFECTS:
            if effect in f.all:
                why, line, origin = f.all[effect]
                item['effects'].append({'effect': effect, 'why': why, 'file': origin.file, 'line': line,
                                        'via': None if origin is f else origin.name})
        limits = [some for some in (f.needs, allow) if some is not None]
        extra = [effect for effect in EFFECTS if effect in f.all and any([effect not in some for some in limits])]
        if f.needs is not None:
            item['needs'] = f.needs
        if extra:
            item['extra'] = extra
        perhaps = {(effect, other.name, shown): None for other, shown in f.perhaps for effect in other.all if effect not in f.all}
        if perhaps:
            item['perhaps'] = [{'effect': effect, 'via': name, 'object': shown} for effect, name, shown in perhaps]
        out.append(item)
    return out
