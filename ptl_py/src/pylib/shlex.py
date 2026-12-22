"""Shell-like splitting and quoting."""

__all__ = ['shlex', 'split', 'quote', 'join']

_WORD = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_'
_SAFE = _WORD + '@%+=:,./-'


class shlex:
    """A lexical analyser for simple shell-like syntax."""

    def __init__(self, instream=None, infile=None, posix=False):
        if instream is None:
            raise ValueError('s argument must not be None')
        self._text = instream if isinstance(instream, str) else instream.read()
        self._pos = 0
        self.infile = infile
        self.posix = posix
        self.eof = None if posix else ''
        self.commenters = '#'
        self.wordchars = _WORD
        if posix:
            self.wordchars += ''.join([chr(i) for i in range(0xc0, 0x100) if i not in (0xd7, 0xf7)])
            self.wordchars += '\xdf'
        self.whitespace = ' \t\r\n'
        self.whitespace_split = False
        self.quotes = '\'"'
        self.escape = '\\'
        self.escapedquotes = '"'

    @property
    def lineno(self):
        return self._text.count('\n', 0, self._pos) + 1

    def _skip_line(self, i):
        end = self._text.find('\n', i)
        return len(self._text) if end < 0 else end + 1

    def _quoted(self, i, token):
        """Add the contents of the quoted string at i to token; return the index after it."""
        text = self._text
        size = len(text)
        quote = text[i]
        escapes = self.escape if self.posix and quote in self.escapedquotes else ''
        i += 1
        while i < size:
            c = text[i]
            if c == quote:
                return i + 1
            if c in escapes:
                i += 1
                if i >= size:
                    raise ValueError('No escaped character')
                if text[i] != quote and text[i] != c:
                    token.append(c)
                token.append(text[i])
            else:
                token.append(c)
            i += 1
        raise ValueError('No closing quotation')

    def get_token(self):
        text = self._text
        size = len(text)
        i = self._pos
        posix = self.posix
        whitespace = self.whitespace
        commenters = self.commenters
        quotes = self.quotes
        escape = self.escape if posix else ''
        wordchars = self.wordchars
        split_all = self.whitespace_split
        while i < size:
            c = text[i]
            if c in whitespace:
                i += 1
            elif c in commenters:
                i = self._skip_line(i)
            else:
                break
        if i >= size:
            self._pos = i
            return self.eof
        c = text[i]
        token = []
        if c in quotes and not posix:
            i = self._quoted(i, token)
            self._pos = i
            return c + ''.join(token) + c
        if not (split_all or c in wordchars or c in quotes or c in escape):
            self._pos = i + 1
            return c
        quoted = False
        while i < size:
            c = text[i]
            if c in whitespace:
                i += 1
                if token or quoted:
                    break
            elif c in commenters:
                i = self._skip_line(i)
                if posix and (token or quoted):
                    break
            elif posix and c in quotes:
                i = self._quoted(i, token)
                quoted = True
            elif c in escape:
                i += 1
                if i >= size:
                    raise ValueError('No escaped character')
                token.append(text[i])
                i += 1
            elif split_all or c in wordchars or c in quotes:
                token.append(c)
                i += 1
            else:
                break
        self._pos = i
        if posix and not token and not quoted:
            return None
        return ''.join(token)

    def __iter__(self):
        return self

    def __next__(self):
        token = self.get_token()
        if token == self.eof:
            raise StopIteration
        return token


def split(s, comments=False, posix=True):
    lexer = shlex(s, posix=posix)
    lexer.whitespace_split = True
    if not comments:
        lexer.commenters = ''
    return list(lexer)


def quote(s):
    """Return a shell-escaped version of the string."""
    if not s:
        return "''"
    if not isinstance(s, str):
        raise TypeError('expected string or bytes-like object, got %r' % type(s).__name__)
    for c in s:
        if c not in _SAFE:
            return "'" + s.replace("'", "'\"'\"'") + "'"
    return s


def join(split_command):
    return ' '.join([quote(arg) for arg in split_command])
