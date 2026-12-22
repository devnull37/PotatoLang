"""Find the program's own modules and packages."""
import importlib
import os
import sys
from collections import namedtuple

__all__ = ['get_importer', 'iter_importers', 'walk_packages', 'iter_modules', 'get_data', 'resolve_name', 'extend_path', 'ModuleInfo']

ModuleInfo = namedtuple('ModuleInfo', 'module_finder name ispkg')


class FileFinder:
    def __init__(self, path):
        # kept as given: under virtual files only a relative path stays inside them
        self._folder = path
        self.path = os.path.abspath(path or '.')

    def __repr__(self):
        return f'FileFinder({self.path!r})'


def get_importer(path_item):
    return FileFinder(path_item) if os.path.isdir(path_item or '.') else None


def iter_importers(fullname=''):
    for item in sys.path:
        finder = get_importer(item)
        if finder:
            yield finder


def iter_modules(path=None, prefix=''):
    if isinstance(path, str):
        raise ValueError('path must be None or list of paths to look for modules in')
    seen = set()
    for folder in sys.path if path is None else path:
        folder = os.fspath(folder)
        finder = get_importer(folder)
        if finder is None:
            continue
        for entry in sorted(os.listdir(folder or '.')):
            full = os.path.join(folder, entry)
            package = False
            if os.path.isdir(full):
                name = entry
                if not os.path.isfile(os.path.join(full, '__init__.py')):
                    continue
                package = True
            elif entry.endswith('.py'):
                name = entry[:-3]
            else:
                continue
            if name != '__init__' and '.' not in name and name not in seen:
                seen.add(name)
                yield ModuleInfo(finder, prefix + name, package)


def walk_packages(path=None, prefix='', onerror=None):
    for info in iter_modules(path, prefix):
        yield info
        if info.ispkg:
            try:
                __import__(info.name)
            except ImportError:
                if onerror is None:
                    continue
                onerror(info.name)
            except Exception:
                if onerror is None:
                    raise
                onerror(info.name)
            else:
                inner = os.path.join(info.module_finder._folder, info.name.rsplit('.', 1)[-1])
                yield from walk_packages([inner], info.name + '.', onerror)


def get_data(package, resource):
    module = sys.modules.get(package) or importlib.import_module(package)
    file = getattr(module, '__file__', None)
    if file is None:
        return None
    with open(os.path.join(os.path.dirname(file), *resource.split('/')), 'rb') as f:
        return f.read()


def resolve_name(name):
    """The object a `package.module:attr.path` or dotted name refers to."""
    module_name, colon, rest = name.partition(':')
    if not module_name:
        raise ValueError(f'invalid format: {name!r}')
    if colon:
        obj = importlib.import_module(module_name)
        parts = rest.split('.') if rest else []
    else:
        parts = name.split('.')
        obj = importlib.import_module(parts.pop(0))
        used = obj.__name__
        while parts:
            used += '.' + parts[0]
            try:
                importlib.import_module(used)
            except ImportError:
                break
            obj = getattr(obj, parts.pop(0))
    for part in parts:
        obj = getattr(obj, part)
    return obj


def extend_path(path, name):
    return path
