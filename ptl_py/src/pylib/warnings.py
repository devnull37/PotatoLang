"""Warning messages go to standard error."""
import sys
import _traceback

filters = []
_state = {'action': 'default', 'seen': set(), 'record': None}


class WarningMessage:
    def __init__(self, message, category, filename, lineno, file=None, line=None, source=None):
        self.message = message
        self.category = category
        self.filename = filename
        self.lineno = lineno
        self.file = file
        self.line = line
        self.source = source


def showwarning(message, category, filename, lineno, file=None, line=None):
    (file or sys.stderr).write(formatwarning(message, category, filename, lineno, line))


def formatwarning(message, category, filename, lineno, line=None):
    return f'{filename}:{lineno}: {category.__name__}: {message}\n'


def warn(message, category=None, stacklevel=1, source=None, *, skip_file_prefixes=()):
    if isinstance(message, Warning):
        category = type(message)
    elif category is None:
        category = UserWarning
    if not (isinstance(category, type) and issubclass(category, Warning)):
        raise TypeError(f"category must be a Warning subclass, not '{type(category).__name__}'")
    action = _state['action']
    for a, text, kind in filters:
        if issubclass(category, kind) and (not text or str(message).startswith(text)):
            action = a
            break
    if action == 'ignore':
        return
    if action == 'error':
        raise message if isinstance(message, Warning) else category(message)
    if not isinstance(message, Warning):
        message = category(message)
    lineno = _traceback.caller('warnings', stacklevel)[1]
    _show(action, message, category, 'main.py', lineno)


def _show(action, message, category, filename, lineno):
    if _state['record'] is not None:
        _state['record'].append(WarningMessage(message, category, filename, lineno))
        return
    if action != 'always' and action != 'all':
        key = (str(message), category, lineno if action == 'default' else None)
        if key in _state['seen']:
            return
        _state['seen'].add(key)
    showwarning(message, category, filename, lineno)


def warn_explicit(message, category, filename, lineno, module=None, registry=None, module_globals=None, source=None):
    if isinstance(message, Warning):
        category = type(message)
    else:
        message = category(message)
    action = _state['action']
    for a, text, kind in filters:
        if issubclass(category, kind) and (not text or str(message).startswith(text)):
            action = a
            break
    if action == 'error':
        raise message
    if action != 'ignore':
        _show(action, message, category, filename, lineno)


def filterwarnings(action, message='', category=Warning, module='', lineno=0, append=False):
    filters.insert(len(filters) if append else 0, (action, message, category))


def simplefilter(action, category=Warning, lineno=0, append=False):
    filters.insert(len(filters) if append else 0, (action, '', category))


def resetwarnings():
    filters.clear()


class catch_warnings:
    def __init__(self, *, record=False, module=None, action=None, category=Warning, lineno=0, append=False):
        self._record = record
        self._action = action
        self._category = category

    def __enter__(self):
        self._saved = (filters[:], _state['record'])
        if self._action:
            simplefilter(self._action, self._category)
        if self._record:
            _state['record'] = []
            return _state['record']

    def __exit__(self, *exc):
        filters[:], _state['record'] = self._saved


def deprecated(message, /, *, category=DeprecationWarning, stacklevel=1):
    def decorate(f):
        from functools import wraps

        @wraps(f)
        def wrapper(*args, **kwargs):
            warn(message, category)
            return f(*args, **kwargs)
        return f if isinstance(f, type) else wrapper
    return decorate
