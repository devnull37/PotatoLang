"""Comma separated values."""

import _csv

__all__ = ['QUOTE_MINIMAL', 'QUOTE_ALL', 'QUOTE_NONNUMERIC', 'QUOTE_NONE', 'QUOTE_STRINGS',
           'QUOTE_NOTNULL', 'Error', 'Dialect', 'excel', 'excel_tab', 'unix_dialect', 'reader',
           'writer', 'register_dialect', 'unregister_dialect', 'get_dialect', 'list_dialects',
           'DictReader', 'DictWriter', 'field_size_limit', 'Sniffer']

QUOTE_MINIMAL = 0
QUOTE_ALL = 1
QUOTE_NONNUMERIC = 2
QUOTE_NONE = 3
QUOTE_STRINGS = 4
QUOTE_NOTNULL = 5

_DEFAULTS = {'delimiter': ',', 'doublequote': True, 'escapechar': None, 'lineterminator': '\r\n',
             'quotechar': '"', 'quoting': QUOTE_MINIMAL, 'skipinitialspace': False,
             'strict': False}
_dialects = {}
_field_limit = [131072]


class Error(Exception):
    pass


def _check_char(name, value, optional):
    if value is None and optional:
        return
    if not isinstance(value, str):
        raise TypeError('"%s" must be string%s, not %s'
                        % (name, ' or None' if optional else '', type(value).__name__))
    if len(value) != 1:
        raise TypeError('"%s" must be a 1-character string' % name)


class _Options:
    def __init__(self, dialect, changes):
        if isinstance(dialect, str):
            if dialect not in _dialects:
                raise Error('unknown dialect')
            dialect = _dialects[dialect]
        for name in changes:
            if name not in _DEFAULTS:
                raise TypeError('this function got an unexpected keyword argument %r' % name)
        values = {}
        for name, default in _DEFAULTS.items():
            if name in changes:
                values[name] = changes[name]
            elif dialect is not None:
                values[name] = getattr(dialect, name, default)
            else:
                values[name] = default
        _check_char('delimiter', values['delimiter'], False)
        _check_char('escapechar', values['escapechar'], True)
        _check_char('quotechar', values['quotechar'], True)
        lineterminator = values['lineterminator']
        if lineterminator is None:
            raise TypeError('lineterminator must be set')
        if not isinstance(lineterminator, str):
            raise TypeError('"lineterminator" must be a string')
        quoting = values['quoting']
        if type(quoting) is not int:
            raise TypeError('"quoting" must be an integer')
        if quoting < 0 or quoting > 5:
            raise TypeError('bad "quoting" value')
        if values['quotechar'] is None:
            if 'quotechar' in changes and 'quoting' not in changes:
                quoting = values['quoting'] = QUOTE_NONE
            if quoting != QUOTE_NONE:
                raise TypeError('quotechar must be set if quoting enabled')
        # characters that mean something else cannot do a job of their own
        spaces = not values['skipinitialspace']
        for name, space_ok in (('delimiter', True), ('escapechar', spaces), ('quotechar', spaces)):
            c = values[name]
            if c is None:
                continue
            if c in '\r\n' or (c == ' ' and not space_ok):
                raise ValueError('bad %s value' % name)
            if c in lineterminator:
                raise ValueError('bad %s or lineterminator value' % name)
        for one, two in (('delimiter', 'escapechar'), ('delimiter', 'quotechar'), ('escapechar', 'quotechar')):
            if values[one] is not None and values[one] == values[two]:
                raise ValueError('bad %s or %s value' % (one, two))
        self.delimiter = values['delimiter']
        self.doublequote = bool(values['doublequote'])
        self.escapechar = values['escapechar']
        self.lineterminator = values['lineterminator']
        self.quotechar = values['quotechar']
        self.quoting = quoting
        self.skipinitialspace = bool(values['skipinitialspace'])
        self.strict = bool(values['strict'])


class Dialect:
    delimiter = None
    quotechar = None
    escapechar = None
    doublequote = None
    skipinitialspace = None
    lineterminator = None
    quoting = None

    def __init__(self):
        try:
            _Options(self, {})
        except TypeError as exc:
            raise Error(str(exc))


class excel(Dialect):
    delimiter = ','
    quotechar = '"'
    doublequote = True
    skipinitialspace = False
    lineterminator = '\r\n'
    quoting = QUOTE_MINIMAL


class excel_tab(excel):
    delimiter = '\t'


class unix_dialect(Dialect):
    delimiter = ','
    quotechar = '"'
    doublequote = True
    skipinitialspace = False
    lineterminator = '\n'
    quoting = QUOTE_ALL


def register_dialect(name, dialect=None, **fmtparams):
    if not isinstance(name, str):
        raise TypeError('dialect name must be a string')
    _dialects[name] = _Options(dialect, fmtparams)


def unregister_dialect(name):
    if name not in _dialects:
        raise Error('unknown dialect')
    del _dialects[name]


def get_dialect(name):
    if name not in _dialects:
        raise Error('unknown dialect')
    return _dialects[name]


def list_dialects():
    return list(_dialects)


def field_size_limit(new_limit=_field_limit):
    old = _field_limit[0]
    if new_limit is not _field_limit:
        if type(new_limit) is not int:
            raise TypeError('limit must be an integer')
        if not -2**63 <= new_limit < 2**63:
            raise OverflowError('Python int too large to convert to C ssize_t')
        _field_limit[0] = new_limit
    return old


register_dialect('excel', excel)
register_dialect('excel-tab', excel_tab)
register_dialect('unix', unix_dialect)

_START_RECORD, _START_FIELD, _ESCAPED, _IN_FIELD, _IN_QUOTED = range(5)
_ESCAPE_IN_QUOTED, _QUOTE_IN_QUOTED, _EAT_CRNL, _AFTER_ESCAPED_NEWLINE = range(5, 9)


class _Reader:
    def __init__(self, iterable, options):
        self._lines = iter(iterable)
        self.dialect = options
        self._cnt = [0]
        # Records of one line are parsed in one step (by _csv).
        spec = None
        if options.quoting in (QUOTE_MINIMAL, QUOTE_ALL, QUOTE_NONE):
            spec = (options.delimiter,
                    '' if options.quoting == QUOTE_NONE else options.quotechar,
                    options.escapechar or '', options.doublequote, options.strict,
                    options.skipinitialspace)
        self._quote = None if options.quoting == QUOTE_NONE else options.quotechar
        self._state = [self._lines, spec, _field_limit, self._cnt, self._slow]

    @property
    def line_num(self):
        return self._cnt[0]

    def __iter__(self):
        return self

    def __next__(self):
        # one native call: the whole record (None at the end of the lines)
        row = _csv.next_row(self._state)
        if row is None:
            raise StopIteration
        return row

    def _line(self):
        line = next(self._lines)
        if not isinstance(line, str):
            raise Error('iterator should return strings, not %s (the file should be opened in '
                        'text mode)' % type(line).__name__)
        self._cnt[0] += 1
        return line

    def _slow(self, line):
        if not isinstance(line, str):
            self._cnt[0] -= 1
            raise Error('iterator should return strings, not %s (the file should be opened in '
                        'text mode)' % type(line).__name__)
        return self._parse(line)

    def _parse(self, line):
        options = self.dialect
        delimiter = options.delimiter
        escape = options.escapechar
        quoting = options.quoting
        quote = self._quote
        row = []
        part = []
        quoted = False
        state = _START_RECORD

        def save():
            text = ''.join(part)
            part.clear()
            if len(text) > _field_limit[0]:
                raise Error('field larger than field limit (%d)' % _field_limit[0])
            if not quoted:
                if quoting == QUOTE_NONNUMERIC:
                    if text:
                        text = float(text)
                elif (quoting == QUOTE_NOTNULL or quoting == QUOTE_STRINGS) and not text:
                    text = None
                elif quoting == QUOTE_STRINGS and text:
                    text = float(text)
            row.append(text)

        while True:
            for c in line:
                newline = c == '\n' or c == '\r'
                if state == _START_RECORD:
                    if newline:
                        state = _EAT_CRNL
                        continue
                    state = _START_FIELD
                if state == _IN_FIELD or state == _AFTER_ESCAPED_NEWLINE:
                    if newline:
                        save()
                        state = _EAT_CRNL
                    elif c == escape:
                        state = _ESCAPED
                    elif c == delimiter:
                        save()
                        quoted = False
                        state = _START_FIELD
                    else:
                        part.append(c)
                elif state == _START_FIELD:
                    quoted = False
                    if newline:
                        save()
                        state = _EAT_CRNL
                    elif c == quote:
                        quoted = True
                        state = _IN_QUOTED
                    elif c == escape:
                        state = _ESCAPED
                    elif c == ' ' and options.skipinitialspace:
                        pass
                    elif c == delimiter:
                        save()
                    else:
                        part.append(c)
                        state = _IN_FIELD
                elif state == _IN_QUOTED:
                    if c == quote:
                        state = _QUOTE_IN_QUOTED if options.doublequote else _IN_FIELD
                    elif c == escape:
                        state = _ESCAPE_IN_QUOTED
                    else:
                        part.append(c)
                elif state == _QUOTE_IN_QUOTED:
                    if c == quote:
                        part.append(c)
                        state = _IN_QUOTED
                    elif c == delimiter:
                        save()
                        quoted = False
                        state = _START_FIELD
                    elif newline:
                        save()
                        state = _EAT_CRNL
                    elif not options.strict:
                        part.append(c)
                        state = _IN_FIELD
                    else:
                        raise Error("'%s' expected after '%s'" % (delimiter, options.quotechar))
                elif state == _ESCAPED:
                    part.append(c)
                    state = _AFTER_ESCAPED_NEWLINE if newline else _IN_FIELD
                elif state == _ESCAPE_IN_QUOTED:
                    part.append(c)
                    state = _IN_QUOTED
                elif not newline:
                    raise Error("new-line character seen in unquoted field - do you need to open "
                                "the file with newline=''?")
            # End of one line of input.
            if state == _IN_FIELD or state == _QUOTE_IN_QUOTED:
                save()
                return row
            if state == _START_FIELD:
                quoted = False
                save()
                return row
            if state == _EAT_CRNL or state == _START_RECORD:
                return row
            if state == _ESCAPED:
                part.append('\n')
                state = _IN_FIELD
            elif state == _ESCAPE_IN_QUOTED:
                part.append('\n')
                state = _IN_QUOTED
            try:
                line = self._line()
            except StopIteration:
                if not part and state != _IN_QUOTED:
                    raise
                if options.strict:
                    raise Error('unexpected end of data')
                save()
                return row


def reader(iterable, dialect='excel', **fmtparams):
    return _Reader(iterable, _Options(dialect, fmtparams))


class _Writer:
    def __init__(self, stream, options):
        write = getattr(stream, 'write', None)
        if write is None:
            raise TypeError('argument 1 must have a "write" method')
        self._write = write
        self.dialect = options
        breaks = [options.delimiter, '\r', '\n']
        for c in options.lineterminator:
            if c not in breaks:
                breaks.append(c)
        self._breaks = tuple(breaks)
        # Rows of plain values are made in one step.
        self._fast = (options.quoting == QUOTE_MINIMAL and options.escapechar is None
                      and options.doublequote and not options.skipinitialspace)

    def _escape(self, text, chars):
        escape = self.dialect.escapechar
        out = []
        for c in text:
            if c in chars:
                if escape is None:
                    raise Error('need to escape, but no escapechar set')
                out.append(escape)
            out.append(c)
        return ''.join(out)

    def writerow(self, row):
        if self._fast:
            options = self.dialect
            text = _csv.join(row, options.delimiter, options.quotechar, options.lineterminator)
            if text is not None:
                return self._write(text)
        try:
            values = iter(row)
        except TypeError:
            raise Error('iterable expected, not %s' % type(row).__name__)
        options = self.dialect
        quoting = options.quoting
        quotechar = options.quotechar
        escape = options.escapechar
        breaks = self._breaks
        out = []
        null = False
        for value in values:
            null = value is None
            if isinstance(value, str):
                text = str.__str__(value)
            elif null:
                text = ''
            elif isinstance(value, float):
                text = float.__repr__(value)
            else:
                text = str(value)
            if quoting == QUOTE_MINIMAL or quoting == QUOTE_NONE:
                quote = False
            elif quoting == QUOTE_ALL:
                quote = True
            elif quoting == QUOTE_NONNUMERIC:
                quote = not isinstance(value, (int, float, complex))
            elif quoting == QUOTE_STRINGS:
                quote = isinstance(value, str)
            else:
                quote = not null
            special = False
            for c in breaks:
                if c in text:
                    special = True
                    break
            has_quote = quotechar is not None and quotechar in text
            has_escape = escape is not None and escape in text
            if quoting == QUOTE_NONE:
                if special or has_quote or has_escape:
                    chars = list(breaks)
                    chars.append(escape)
                    chars.append(quotechar)
                    text = self._escape(text, chars)
            else:
                if has_escape:
                    text = text.replace(escape, escape + escape)
                if has_quote:
                    if options.doublequote:
                        text = text.replace(quotechar, quotechar + quotechar)
                        quote = True
                    else:
                        text = self._escape(text, [quotechar])
                if special:
                    quote = True
                if quote:
                    text = quotechar + text + quotechar
            if not text and options.skipinitialspace and options.delimiter == ' ':
                if quoting == QUOTE_NONE or (null and (quoting == QUOTE_STRINGS
                                                       or quoting == QUOTE_NOTNULL)):
                    raise Error('empty field must be quoted if delimiter is a space and '
                                'skipinitialspace is true')
                text = quotechar + quotechar
            out.append(text)
        if len(out) == 1 and not out[0]:
            if quoting == QUOTE_NONE or (null and (quoting == QUOTE_STRINGS
                                                   or quoting == QUOTE_NOTNULL)):
                raise Error('single empty field record must be quoted')
            out[0] = quotechar + quotechar
        return self._write(options.delimiter.join(out) + options.lineterminator)

    def writerows(self, rows):
        for row in rows:
            self.writerow(row)


def writer(csvfile, dialect='excel', **fmtparams):
    return _Writer(csvfile, _Options(dialect, fmtparams))


class DictReader:
    __class_getitem__ = classmethod(type(list[int]))

    def __init__(self, f, fieldnames=None, restkey=None, restval=None, dialect='excel', *args,
                 **kwds):
        if fieldnames is not None and iter(fieldnames) is fieldnames:
            fieldnames = list(fieldnames)
        self._reader = r = reader(f, dialect, *args, **kwds)
        self.dialect = dialect
        # names, restkey, restval, line_num: what _csv.next_dict reads and writes
        self._d = [fieldnames, restkey, restval, 0, r._state, self._first, self._rest]

    def __iter__(self):
        return self

    @property
    def reader(self):
        return self._reader

    @reader.setter
    def reader(self, value):
        # the native step knows only the first reader: without its state it asks _first
        self._reader = value
        self._d[4] = None

    @property
    def fieldnames(self):
        d = self._d
        if d[0] is None:
            try:
                d[0] = next(self.reader)
            except StopIteration:
                pass
        d[3] = self.reader.line_num
        return d[0]

    @fieldnames.setter
    def fieldnames(self, value):
        self._d[0] = value

    @property
    def restkey(self):
        return self._d[1]

    @restkey.setter
    def restkey(self, value):
        self._d[1] = value

    @property
    def restval(self):
        return self._d[2]

    @restval.setter
    def restval(self, value):
        self._d[2] = value

    @property
    def line_num(self):
        return self._d[3]

    @line_num.setter
    def line_num(self, value):
        self._d[3] = value

    def __next__(self):
        # a method of the class, so that a subclass can take over the iteration;
        # a subclass may also replace `fieldnames`, which the native step does not read
        if type(self) is not DictReader:
            return self._first()
        row = _csv.next_dict(self._d)
        if row is None:
            raise StopIteration
        return row

    def _first(self):
        if self.line_num == 0:
            self.fieldnames
        row = next(self.reader)
        self.line_num = self.reader.line_num
        return self._rest(row)

    def _rest(self, row):
        while row == []:
            row = next(self.reader)
        names = self.fieldnames
        result = dict(zip(names, row))
        expected = len(names)
        found = len(row)
        if expected < found:
            result[self.restkey] = row[expected:]
        elif expected > found:
            for key in names[found:]:
                result[key] = self.restval
        return result


class DictWriter:
    def __init__(self, f, fieldnames, restval='', extrasaction='raise', dialect='excel', *args,
                 **kwds):
        if fieldnames is not None and iter(fieldnames) is fieldnames:
            fieldnames = list(fieldnames)
        self.fieldnames = fieldnames
        self.restval = restval
        extrasaction = extrasaction.lower()
        if extrasaction not in ('raise', 'ignore'):
            raise ValueError("extrasaction (%s) must be 'raise' or 'ignore'" % extrasaction)
        self.extrasaction = extrasaction
        self.writer = writer(f, dialect, *args, **kwds)

    def writeheader(self):
        return self.writerow(dict(zip(self.fieldnames, self.fieldnames)))

    def _values(self, row):
        names = self.fieldnames
        if self.extrasaction == 'raise':
            wrong = [k for k in row.keys() if k not in names]
            if wrong:
                raise ValueError('dict contains fields not in fieldnames: '
                                 + ', '.join([repr(k) for k in wrong]))
        restval = self.restval
        return [row.get(key, restval) for key in names]

    def writerow(self, rowdict):
        return self.writer.writerow(self._values(rowdict))

    def writerows(self, rowdicts):
        for row in rowdicts:
            self.writerow(row)


class Sniffer:
    """Guesses the dialect of a sample of CSV text."""

    preferred = [',', '\t', ';', ' ', ':']

    def sniff(self, sample, delimiters=None):
        quote, double, delimiter, space = self._quoted(sample, delimiters)
        if delimiter is None:
            delimiter, space = self._frequent(sample, delimiters)
        if delimiter is None:
            raise Error('Could not determine delimiter')

        class dialect(Dialect):
            _name = 'sniffed'
            lineterminator = '\r\n'
            quoting = QUOTE_MINIMAL

        dialect.delimiter = delimiter
        dialect.quotechar = quote or '"'
        dialect.doublequote = double
        dialect.skipinitialspace = space
        return dialect

    def _quoted(self, sample, delimiters):
        import re
        matches = []
        for pattern in (r'(?P<d>[^\w\n"\'])(?P<s> ?)(?P<q>["\'])(?:[^\n]|\n)*?(?P=q)(?P=d)',
                        r'(?:^|\n)(?P<q>["\'])(?:[^\n]|\n)*?(?P=q)(?P<d>[^\w\n"\'])(?P<s> ?)',
                        r'(?P<d>[^\w\n"\'])(?P<s> ?)(?P<q>["\'])(?:[^\n]|\n)*?(?P=q)(?:$|\n)',
                        r'(?:^|\n)(?P<q>["\'])[^\n]*?(?P=q)(?:$|\n)'):
            matches = list(re.finditer(pattern, sample, re.MULTILINE))
            if matches:
                break
        if not matches:
            return '', False, None, False
        quotes, delims, spaces = {}, {}, 0
        for m in matches:
            found = m.groupdict()
            quotes[found['q']] = quotes.get(found['q'], 0) + 1
            d = found.get('d')
            if d and (delimiters is None or d in delimiters):
                delims[d] = delims.get(d, 0) + 1
                spaces += bool(found.get('s'))
        quote = max(quotes, key=quotes.get)
        if not delims:
            return quote, False, '', False
        delimiter = max(delims, key=delims.get)
        d = re.escape(delimiter)
        double = re.search(f'(?:{d}|^)\\W*{quote}[^{d}\\n]*{quote}{quote}[^{d}\\n]*{quote}\\W*(?:{d}|$)', sample, re.MULTILINE)
        return quote, bool(double), delimiter, delims[delimiter] == spaces

    def _frequent(self, sample, delimiters):
        lines = [x for x in sample.split('\n') if x]
        if not lines:
            return None, False
        lines = lines[:50]
        best = {}
        for c in sorted(set(''.join(lines))):
            if ord(c) > 127 or c == '\r' or (delimiters is None and (c.isalnum() or c in '"\'')):
                continue
            if delimiters is not None and c not in delimiters:
                continue
            counts = {}
            for line in lines:
                n = line.count(c)
                counts[n] = counts.get(n, 0) + 1
            mode = max(counts, key=counts.get)
            if mode:
                score = (counts[mode] - (len(lines) - counts[mode])) / len(lines)
                if score >= 0.8:
                    best[c] = (score, mode)
        if not best:
            return None, False
        for c in self.preferred:
            if c in best:
                break
        else:
            c = max(best, key=best.get)
        return c, lines[0].count(c) == lines[0].count(c + ' ')

    def has_header(self, sample):
        rows = reader(sample.splitlines(True), self.sniff(sample))
        header = next(rows)
        columns = len(header)
        kinds = dict.fromkeys(range(columns))
        checked = 0
        for row in rows:
            if checked > 20:
                break
            checked += 1
            if len(row) != columns:
                continue
            for col in list(kinds):
                try:
                    complex(row[col])
                    kind = complex
                except (ValueError, OverflowError):
                    kind = len(row[col])
                if kind != kinds[col]:
                    if kinds[col] is None:
                        kinds[col] = kind
                    else:
                        del kinds[col]
        score = 0
        for col, kind in kinds.items():
            if isinstance(kind, int):
                score += 1 if len(header[col]) != kind else -1
            elif kind is not None:
                try:
                    kind(header[col])
                    score -= 1
                except (ValueError, TypeError):
                    score += 1
        return score > 0


def __getattr__(name):
    # shortcuts of the sandbox (`csv.read_dicts(path)`), not part of Python's module
    from _ptl import CSV
    if name in CSV:
        return CSV[name]
    raise AttributeError(f"module 'csv' has no attribute '{name}'")
