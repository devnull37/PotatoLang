"""Shell-style wildcard matching."""

import re

__all__ = ['filter', 'fnmatch', 'fnmatchcase', 'translate']

_cache = {}


class _Set:
    def __init__(self, chunks):
        first = chunks[0]
        self.never = len(chunks) == 1 and first == ''
        self.always = len(chunks) == 1 and first == '!'
        self.negated = first[:1] == '!'
        if self.negated:
            chunks = [first[1:]] + chunks[1:]
        self.chars = ''.join(chunks)
        self.ranges = [(chunks[k][-1], chunks[k + 1][0]) for k in range(len(chunks) - 1)
                       if chunks[k]]
        self.chunks = chunks

    def has(self, char):
        if self.never:
            return False
        if self.always:
            return True
        found = char in self.chars
        if not found:
            for low, high in self.ranges:
                if low <= char <= high:
                    found = True
                    break
        return found != self.negated

    def regex(self):
        if self.never:
            return '(?!)'
        if self.always:
            return '.'
        text = '-'.join(c.replace('\\', '\\\\').replace('-', '\\-') for c in self.chunks)
        for char in '&~|':
            text = text.replace(char, '\\' + char)
        if self.negated:
            text = '^' + text
        elif text[0] in '^[':
            text = '\\' + text
        return '[' + text + ']'


def _chunks(pat, i, j):
    if '-' not in pat[i:j]:
        return [pat[i:j]]
    chunks = []
    k = i + 2 if pat[i] == '!' else i + 1
    while True:
        k = pat.find('-', k, j)
        if k < 0:
            break
        chunks.append(pat[i:k])
        i = k + 1
        k += 3
    if i < j:
        chunks.append(pat[i:j])
    else:
        chunks[-1] += '-'
    for k in range(len(chunks) - 1, 0, -1):
        if chunks[k - 1][-1] > chunks[k][0]:
            chunks[k - 1] = chunks[k - 1][:-1] + chunks[k][1:]
            del chunks[k]
    return chunks


def _parse(pat):
    tokens = []
    i, n = 0, len(pat)
    while i < n:
        char = pat[i]
        i += 1
        if char == '*':
            if not tokens or tokens[-1] is not None:
                tokens.append(None)
        elif char == '?':
            tokens.append(True)
        elif char == '[':
            j = i
            if j < n and pat[j] == '!':
                j += 1
            if j < n and pat[j] == ']':
                j += 1
            while j < n and pat[j] != ']':
                j += 1
            if j >= n:
                tokens.append('[')
            else:
                tokens.append(_Set(_chunks(pat, i, j)))
                i = j + 1
        else:
            tokens.append(char)
    return tokens


def _tokens(pat):
    tokens = _cache.get(pat)
    if tokens is None:
        if len(_cache) >= 256:
            _cache.clear()
        text = pat.decode('latin-1') if isinstance(pat, bytes) else pat
        tokens = _cache[pat] = _parse(text)
    return tokens


def _match(tokens, name):
    i = j = mark = 0
    star = -1
    size, count = len(name), len(tokens)
    while i < size:
        if j < count:
            token = tokens[j]
            if token is None:
                star = j
                mark = i
                j += 1
                continue
            if token is True or token == name[i] or (type(token) is _Set and token.has(name[i])):
                i += 1
                j += 1
                continue
        if star < 0:
            return False
        mark += 1
        i = mark
        j = star + 1
    while j < count and tokens[j] is None:
        j += 1
    return j == count


def _prepare(name, pat_is_bytes):
    if isinstance(name, str):
        if pat_is_bytes:
            raise TypeError('cannot use a bytes pattern on a string-like object')
        return name
    if isinstance(name, (bytes, bytearray)):
        if not pat_is_bytes:
            raise TypeError('cannot use a string pattern on a bytes-like object')
        return name.decode('latin-1')
    raise TypeError('expected string or bytes-like object, got %r' % type(name).__name__)


def fnmatchcase(name, pat):
    tokens = _tokens(pat)
    return _match(tokens, _prepare(name, isinstance(pat, bytes)))


def fnmatch(name, pat):
    for value in (name, pat):
        if not isinstance(value, (str, bytes)):
            raise TypeError('expected str, bytes or os.PathLike object, not ' + type(value).__name__)
    return fnmatchcase(name, pat)


def filter(names, pat):
    tokens = _tokens(pat)
    binary = isinstance(pat, bytes)
    return [name for name in names if _match(tokens, _prepare(name, binary))]


def translate(pat):
    segments = [[]]
    for token in _parse(pat):
        if token is None:
            segments.append([])
        elif token is True:
            segments[-1].append('.')
        elif type(token) is _Set:
            segments[-1].append(token.regex())
        else:
            segments[-1].append(re.escape(token))
    parts = [''.join(segments[0])]
    if len(segments) > 1:
        for segment in segments[1:-1]:
            parts.append('(?>.*?' + ''.join(segment) + ')')
        parts.append('.*' + ''.join(segments[-1]))
    return r'(?s:%s)\Z' % ''.join(parts)
