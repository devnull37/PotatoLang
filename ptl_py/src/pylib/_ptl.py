"""Helpers every sandboxed program has: small file, CSV and tool shortcuts."""

import _legacy


def read_file(path):
    with open(path, encoding='utf-8', newline='') as f:
        return f.read()


def write_file(path, text):
    with open(path, 'w', encoding='utf-8', newline='') as f:
        f.write(text)


def append_file(path, text):
    with open(path, 'a', encoding='utf-8', newline='') as f:
        f.write(text)


def _loads(s, delimiter=','):
    return _legacy.call('csv.loads', s, delimiter=delimiter)


def _loads_dicts(s, delimiter=','):
    return _legacy.call('csv.loads_dicts', s, delimiter=delimiter)


def _dumps(rows, delimiter=','):
    import csv
    import io
    f = io.StringIO()
    csv.writer(f, delimiter=delimiter, lineterminator='\n').writerows(rows)
    return f.getvalue()


def _read(path, delimiter=','):
    return _legacy.call('csv.read', path, delimiter=delimiter)


def _read_dicts(path, delimiter=','):
    return _legacy.call('csv.read_dicts', path, delimiter=delimiter)


def _write(path, rows, delimiter=','):
    write_file(path, _dumps(rows, delimiter))


def _write_dicts(path, rows, fieldnames=None, delimiter=','):
    rows = list(rows)
    head = list(fieldnames or dict.fromkeys(k for r in rows for k in r))
    _write(path, [head] + [[r.get(k) for k in head] for r in rows], delimiter)


# reached as csv.NAME
CSV = {'loads': _loads, 'loads_dicts': _loads_dicts, 'read': _read, 'read_dicts': _read_dicts,
       'dumps': _dumps, 'write': _write, 'write_dicts': _write_dicts}
