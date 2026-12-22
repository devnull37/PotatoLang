"""Run the program's own files as scripts."""
import os
import sys

__all__ = ['run_module', 'run_path']


def _execute(path, init_globals, names):
    with open(path, encoding='utf-8') as f:
        source = f.read()
    code = compile(source, path, 'exec')
    scope = dict(init_globals or {})
    scope.update(__cached__=None, __doc__=None, __loader__=None, __spec__=None, __file__=path, **names)
    saved = sys.argv[0]
    sys.argv[0] = path
    try:
        exec(code, scope)
    finally:
        sys.argv[0] = saved
    return scope.copy()


def run_path(path_name, init_globals=None, run_name=None):
    path = os.fspath(path_name)
    if os.path.isdir(path):
        main = os.path.join(path, '__main__.py')
        if not os.path.isfile(main):
            raise ImportError(f"can't find '__main__' module in {path!r}")
        path = main
    return _execute(path, init_globals, {'__name__': run_name or '<run_path>', '__package__': ''})


def run_module(mod_name, init_globals=None, run_name=None, alter_sys=False):
    base = mod_name.replace('.', '/')
    package = mod_name.rpartition('.')[0]
    if os.path.isdir(base):
        path = os.path.join(base, '__main__.py')
        if not os.path.isfile(path):
            raise ImportError(f'No module named {mod_name}.__main__; {mod_name!r} is a package and cannot be directly executed')
        package = mod_name
    else:
        path = base + '.py'
        if not os.path.isfile(path):
            raise ImportError(f'No module named {mod_name}')
    return _execute(path, init_globals, {'__name__': run_name or mod_name, '__package__': package})
