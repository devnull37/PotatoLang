"""Format and print stack traces and exceptions like the interpreter does."""

import sys

try:
    import _traceback
except ImportError:
    _traceback = None

__all__ = ['extract_stack', 'extract_tb', 'format_exception', 'format_exception_only',
           'format_list', 'format_stack', 'format_tb', 'print_exc', 'format_exc', 'print_exception',
           'print_last', 'print_stack', 'print_tb', 'clear_frames', 'FrameSummary', 'StackSummary',
           'TracebackException', 'walk_stack', 'walk_tb', 'print_list']

_UNSET = object()
_files = {}
_CAUSE = '\nThe above exception was the direct cause of the following exception:\n\n'
_CONTEXT = '\nDuring handling of the above exception, another exception occurred:\n\n'
_HEADER = 'Traceback (most recent call last):\n'

try:
    _GROUP = BaseExceptionGroup
except NameError:
    _GROUP = ()


def _source_line(filename, lineno):
    if _traceback is not None and filename == 'main.py':
        return _traceback.source_line(lineno, filename) if lineno and lineno > 0 else ''
    lines = _files.get(filename)
    if lines is None:
        lines = []
        if filename and not filename.startswith('<'):
            try:
                with open(filename) as handle:
                    lines = handle.read().split('\n')
            except Exception:
                pass
        _files[filename] = lines
    if lineno is not None and 0 < lineno <= len(lines):
        return lines[lineno - 1]
    return ''


class FrameSummary:
    def __init__(self, filename, lineno, name, *, lookup_line=True, locals=None, line=None,
                 end_lineno=None, colno=None, end_colno=None):
        self.filename = filename
        self.lineno = lineno
        self.name = name
        self._line = line
        self.locals = {k: repr(v) for k, v in locals.items()} if locals else None
        self.end_lineno = lineno if end_lineno is None else end_lineno
        self.colno = colno
        self.end_colno = end_colno
        if lookup_line:
            self.line

    @property
    def line(self):
        if self._line is None:
            if self.lineno is None:
                return None
            self._line = _source_line(self.filename, self.lineno)
        return self._line.strip()

    def __eq__(self, other):
        if isinstance(other, FrameSummary):
            return (self.filename == other.filename and self.lineno == other.lineno
                    and self.name == other.name and self.locals == other.locals)
        if isinstance(other, tuple):
            return tuple(self) == other
        return NotImplemented

    def __getitem__(self, pos):
        return (self.filename, self.lineno, self.name, self.line)[pos]

    def __iter__(self):
        return iter([self.filename, self.lineno, self.name, self.line])

    def __repr__(self):
        return '<FrameSummary file %s, line %s in %s>' % (self.filename, self.lineno, self.name)

    def __len__(self):
        return 4


def walk_tb(tb):
    while tb is not None:
        yield getattr(tb, 'tb_frame', None), getattr(tb, 'tb_lineno', None)
        tb = getattr(tb, 'tb_next', None)


def walk_stack(f):
    if f is None:
        f = _caller_frame(2)
    while f is not None:
        yield f, getattr(f, 'f_lineno', None)
        f = getattr(f, 'f_back', None)


def _caller_frame(depth):
    try:
        raise ZeroDivisionError
    except ZeroDivisionError:
        frame = getattr(sys.exc_info()[2], 'tb_frame', None)
    for _ in range(depth):
        frame = getattr(frame, 'f_back', None)
    return frame


class StackSummary(list):
    @classmethod
    def extract(cls, frame_gen, *, limit=None, lookup_lines=True, capture_locals=False):
        frames = list(frame_gen)
        if limit is not None:
            frames = frames[:limit] if limit >= 0 else frames[limit:]
        result = cls()
        for frame, lineno in frames:
            code = getattr(frame, 'f_code', None)
            values = getattr(frame, 'f_locals', None) if capture_locals else None
            result.append(FrameSummary(getattr(code, 'co_filename', '<unknown>'), lineno,
                                       getattr(code, 'co_name', '<unknown>'),
                                       lookup_line=lookup_lines, locals=values))
        return result

    @classmethod
    def from_list(cls, a_list):
        result = cls()
        for frame in a_list:
            if not isinstance(frame, FrameSummary):
                filename, lineno, name, line = frame
                frame = FrameSummary(filename, lineno, name, line=line)
            result.append(frame)
        return result

    def format_frame_summary(self, frame):
        text = '  File "%s", line %s, in %s\n' % (frame.filename, frame.lineno, frame.name)
        line = frame.line
        if line:
            text += '    %s\n' % line
        if frame.locals:
            for name, value in sorted(frame.locals.items()):
                text += '    %s = %s\n' % (name, value)
        return text

    def format(self):
        result = []
        last = None
        count = 0

        def repeated():
            if count > 3:
                extra = count - 3
                result.append('  [Previous line repeated %d more time%s]\n'
                              % (extra, 's' if extra > 1 else ''))

        for frame in self:
            text = self.format_frame_summary(frame)
            if text is None:
                continue
            key = (frame.filename, frame.lineno, frame.name)
            if key != last:
                repeated()
                last = key
                count = 0
            count += 1
            if count <= 3:
                result.append(text)
        repeated()
        return result


def _engine_frames(exc, limit):
    frames = [FrameSummary(f, l, n) for f, l, n in _traceback.entries(exc)]
    if limit is not None:
        frames = frames[:limit] if limit >= 0 else frames[limit:]
    return StackSummary(frames)


def extract_tb(tb, limit=None):
    if _traceback is not None and tb is not None and sys.exc_info()[1] is not None:
        return _engine_frames(sys.exc_info()[1], limit)
    return StackSummary.extract(walk_tb(tb), limit=limit)


def extract_stack(f=None, limit=None):
    if f is None:
        f = _caller_frame(2)
    frames = list(walk_stack(f)) if f is not None else []
    if limit is not None:
        frames = frames[:limit] if limit >= 0 else frames[limit:]
    frames.reverse()
    return StackSummary.extract(frames)


def format_list(extracted_list):
    return StackSummary.from_list(extracted_list).format()


def print_list(extracted_list, file=None):
    file = sys.stderr if file is None else file
    for item in format_list(extracted_list):
        file.write(item)


def format_tb(tb, limit=None):
    return extract_tb(tb, limit).format()


def print_tb(tb, limit=None, file=None):
    print_list(extract_tb(tb, limit), file)


def format_stack(f=None, limit=None):
    if f is None:
        f = _caller_frame(2)
    return extract_stack(f, limit).format()


def print_stack(f=None, limit=None, file=None):
    if f is None:
        f = _caller_frame(2)
    print_list(extract_stack(f, limit), file)


def clear_frames(tb):
    pass


def _safe_str(value, what='exception'):
    try:
        return str(value)
    except Exception:
        return '<%s str() failed>' % what


def _type_name(cls):
    name = cls.__qualname__
    module = getattr(cls, '__module__', None)
    if module not in ('__main__', 'builtins', None):
        if not isinstance(module, str):
            module = '<unknown>'
        name = module + '.' + name
    return name


class TracebackException:
    def __init__(self, exc_type, exc_value, exc_traceback, *, limit=None, lookup_lines=True,
                 capture_locals=False, compact=False, max_group_width=15, max_group_depth=10,
                 save_exc_type=True, _seen=None):
        root = _seen is None
        if root:
            _seen = set()
        _seen.add(id(exc_value))
        self.max_group_width = max_group_width
        self.max_group_depth = max_group_depth
        if _traceback is not None and exc_traceback is not None:
            self.stack = _engine_frames(exc_value, limit)
        else:
            self.stack = StackSummary.extract(walk_tb(exc_traceback), limit=limit,
                                              lookup_lines=lookup_lines,
                                              capture_locals=capture_locals)
        self.exc_type = exc_type
        self._str = _safe_str(exc_value)
        self.__notes__ = getattr(exc_value, '__notes__', None)
        self._syntax = None
        if exc_type and isinstance(exc_value, SyntaxError):
            self._syntax = exc_value
            for name in ('filename', 'lineno', 'end_lineno', 'text', 'offset', 'end_offset', 'msg'):
                setattr(self, name, getattr(exc_value, name, None))
        self.__suppress_context__ = getattr(exc_value, '__suppress_context__', False)
        self.__cause__ = self.__context__ = None
        self.exceptions = None
        if not root:
            return
        queue = [(self, exc_value)]
        while queue:
            item, value = queue.pop()
            options = dict(limit=limit, lookup_lines=lookup_lines, capture_locals=capture_locals,
                           max_group_width=max_group_width, max_group_depth=max_group_depth,
                           _seen=_seen)

            def wrap(other):
                made = TracebackException(type(other), other,
                                          getattr(other, '__traceback__', None), **options)
                queue.append((made, other))
                return made

            cause = getattr(value, '__cause__', None)
            if cause is not None and id(cause) not in _seen:
                item.__cause__ = wrap(cause)
            context = getattr(value, '__context__', None)
            if (context is not None and id(context) not in _seen
                    and not (compact and (item.__cause__ or item.__suppress_context__))):
                item.__context__ = wrap(context)
            if isinstance(value, _GROUP):
                item.exceptions = [wrap(inner) for inner in value.exceptions]

    @classmethod
    def from_exception(cls, exc, *args, **kwargs):
        return cls(type(exc), exc, getattr(exc, '__traceback__', None), *args, **kwargs)

    @property
    def exc_type_str(self):
        if self.exc_type is None:
            return None
        return _type_name(self.exc_type)

    def __str__(self):
        return self._str

    def format_exception_only(self, *, show_group=False, _depth=0):
        indent = '   ' * _depth
        if self.exc_type is None:
            yield indent + 'NoneType: %s\n' % self._str
            return
        name = _type_name(self.exc_type)
        if self._syntax is None:
            line = '%s: %s\n' % (name, self._str) if self._str else name + '\n'
            yield indent + line
        else:
            for line in self._format_syntax(name):
                yield indent + line
        notes = self.__notes__
        if isinstance(notes, (list, tuple)):
            for note in notes:
                for line in _safe_str(note, 'note').split('\n'):
                    yield indent + line + '\n'
        elif notes is not None:
            yield indent + '%s\n' % _safe_str(notes, '__notes__')
        if self.exceptions and show_group:
            for inner in self.exceptions:
                yield from inner.format_exception_only(show_group=show_group, _depth=_depth + 1)

    def _format_syntax(self, name):
        suffix = ''
        if self.lineno is not None:
            yield '  File "%s", line %s\n' % (self.filename or '<string>', self.lineno)
        elif self.filename is not None:
            suffix = ' (%s)' % self.filename
        text = self.text
        if text is not None:
            stripped = text.rstrip('\n')
            line = stripped.lstrip(' \n\f')
            spaces = len(stripped) - len(line)
            yield '    %s\n' % line
            offset = self.offset
            if offset is not None:
                if self.lineno != self.end_lineno:
                    end = len(stripped) + 1
                elif self.end_offset in (None, 0):
                    end = offset
                else:
                    end = self.end_offset
                if text and offset > len(text):
                    offset = len(stripped) + 1
                if text and end > len(text):
                    end = len(stripped) + 1
                if offset >= end or end < 0:
                    end = offset + 1
                column = offset - 1 - spaces
                if column >= 0:
                    pad = ''.join(c if c.isspace() else ' ' for c in line[:column])
                    yield '    %s%s\n' % (pad, '^' * (end - offset))
        yield '%s: %s%s\n' % (name, self.msg or '<no detail>', suffix)

    def _format(self, chain, state):
        pending = []
        item = self
        while item is not None:
            message = following = None
            if chain:
                if item.__cause__ is not None:
                    message, following = _CAUSE, item.__cause__
                elif item.__context__ is not None and not item.__suppress_context__:
                    message, following = _CONTEXT, item.__context__
            pending.append((message, item))
            item = following
        for message, item in reversed(pending):
            if message is not None:
                yield from _emit([message], state)
            if item.exceptions is None:
                if item.stack:
                    yield from _emit([_HEADER], state)
                    yield from _emit(item.stack.format(), state)
                yield from _emit(item.format_exception_only(), state)
            elif state[0] > item.max_group_depth:
                yield from _emit(['... (max_group_depth is %d)\n' % item.max_group_depth], state)
            else:
                yield from item._format_group(chain, state)

    def _format_group(self, chain, state):
        top = state[0] == 0
        if top:
            state[0] = 1
        if self.stack:
            yield from _emit(['Exception Group Traceback (most recent call last):\n'], state,
                             '+' if top else '|')
            yield from _emit(self.stack.format(), state)
        yield from _emit(self.format_exception_only(), state)
        total = len(self.exceptions)
        width = self.max_group_width
        shown = total if total <= width else width + 1
        state[1] = False
        for index in range(shown):
            last = index == shown - 1
            if last:
                state[1] = True
            truncated = index >= width
            yield '%s%s+---------------- %s ----------------\n' % (
                '  ' * state[0], '+-' if index == 0 else '  ',
                '...' if truncated else index + 1)
            state[0] += 1
            if truncated:
                extra = total - width
                yield from _emit(['and %d more exception%s\n'
                                  % (extra, 's' if extra > 1 else '')], state)
            else:
                yield from self.exceptions[index]._format(chain, state)
            if last and state[1]:
                yield '%s+------------------------------------\n' % ('  ' * state[0])
                state[1] = False
            state[0] -= 1
        if top:
            state[0] = 0

    def format(self, *, chain=True):
        yield from self._format(chain, [0, False])

    def print(self, *, file=None, chain=True):
        file = sys.stderr if file is None else file
        for line in self.format(chain=chain):
            file.write(line)


def _emit(chunks, state, margin='|'):
    depth = state[0]
    if not depth:
        yield from chunks
        return
    prefix = '  ' * depth + margin + ' '
    for chunk in chunks:
        yield ''.join(prefix + line for line in chunk.splitlines(keepends=True))


def _split(exc, value, tb):
    if (value is _UNSET) != (tb is _UNSET):
        raise ValueError('Both or neither of value and tb must be given')
    if value is _UNSET:
        if exc is None:
            return None, None, None
        if not isinstance(exc, BaseException):
            raise TypeError('Exception expected for value, %s found' % type(exc).__name__)
        return type(exc), exc, getattr(exc, '__traceback__', None)
    return type(value), value, tb


def format_exception(exc, /, value=_UNSET, tb=_UNSET, limit=None, chain=True):
    kind, value, tb = _split(exc, value, tb)
    if value is None:
        return ['NoneType: None\n']
    return list(TracebackException(kind, value, tb, limit=limit,
                                   compact=True).format(chain=chain))


def format_exception_only(exc, /, value=_UNSET, *, show_group=False):
    if value is _UNSET:
        value = exc
    if value is None:
        return ['NoneType: None\n']
    item = TracebackException(type(value), value, None, compact=True)
    return list(item.format_exception_only(show_group=show_group))


def print_exception(exc, /, value=_UNSET, tb=_UNSET, limit=None, file=None, chain=True):
    file = sys.stderr if file is None else file
    for line in format_exception(exc, value, tb, limit=limit, chain=chain):
        file.write(line)


def format_exc(limit=None, chain=True):
    return ''.join(format_exception(sys.exc_info()[1], limit=limit, chain=chain))


def print_exc(limit=None, file=None, chain=True):
    file = sys.stderr if file is None else file
    file.write(format_exc(limit=limit, chain=chain))


def print_last(limit=None, file=None, chain=True):
    value = getattr(sys, 'last_value', None)
    if value is None:
        raise ValueError('no last exception')
    print_exception(value, limit=limit, file=file, chain=chain)
