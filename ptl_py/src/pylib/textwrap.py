"""Text wrapping and filling."""

import re

__all__ = ['TextWrapper', 'wrap', 'fill', 'dedent', 'indent', 'shorten']

_SPACES = '\t\n\x0b\x0c\r '


def _letter(c):
    return (c.isalnum() or c == '_') and not c.isdecimal()


def _before_dash(c):
    return c.isalnum() or c in '_!"\'&.,?'


def _word_after(text, j):
    """True when a run of two or more dashes at j is followed by a word character."""
    size = len(text)
    k = j
    while k < size and text[k] == '-':
        k += 1
    if k - j < 2 or k >= size:
        return 0
    c = text[k]
    return k if c.isalnum() or c == '_' else 0


def _split_word(word, out):
    """Cut a word containing dashes after its hyphens and around em-dashes."""
    size = len(word)
    i = 0
    while i < size:
        if word[i] == '-' and i and _before_dash(word[i - 1]):
            end = _word_after(word, i)
            if end:
                out.append(word[i:end])
                i = end
                continue
        j = i + 1
        while j < size:
            if word[j] == '-':
                if ((j >= 2 and _letter(word[j - 1])
                        and (_letter(word[j - 2])
                             or (j >= 3 and word[j - 2] == '-' and _letter(word[j - 3]))))
                        and j + 2 < size and _letter(word[j + 1])
                        and (_letter(word[j + 2])
                             or (word[j + 2] == '-' and j + 3 < size and _letter(word[j + 3])))):
                    j += 1
                    break
                if _before_dash(word[j - 1]) and _word_after(word, j):
                    break
            j += 1
        out.append(word[i:j])
        i = j


class TextWrapper:
    def __init__(self, width=70, initial_indent='', subsequent_indent='', expand_tabs=True,
                 replace_whitespace=True, fix_sentence_endings=False, break_long_words=True,
                 drop_whitespace=True, break_on_hyphens=True, tabsize=8, *, max_lines=None,
                 placeholder=' [...]'):
        self.width = width
        self.initial_indent = initial_indent
        self.subsequent_indent = subsequent_indent
        self.expand_tabs = expand_tabs
        self.replace_whitespace = replace_whitespace
        self.fix_sentence_endings = fix_sentence_endings
        self.break_long_words = break_long_words
        self.drop_whitespace = drop_whitespace
        self.break_on_hyphens = break_on_hyphens
        self.tabsize = tabsize
        self.max_lines = max_lines
        self.placeholder = placeholder

    def _munge(self, text):
        if self.expand_tabs:
            text = text.expandtabs(self.tabsize)
        if self.replace_whitespace:
            for c in '\t\n\x0b\x0c\r':
                if c in text:
                    text = text.replace(c, ' ')
        return text

    def _split(self, text):
        pieces = re.split('([\t\n\x0b\x0c\r ]+)', text)
        if not self.break_on_hyphens:
            return [p for p in pieces if p]
        chunks = []
        for piece in pieces:
            if not piece:
                continue
            if '-' in piece:
                _split_word(piece, chunks)
            else:
                chunks.append(piece)
        return chunks

    def _split_chunks(self, text):
        chunks = self._split(self._munge(text))
        if self.fix_sentence_endings:
            i = 0
            while i < len(chunks) - 1:
                if chunks[i + 1] == ' ' and self._ends_sentence(chunks[i]):
                    chunks[i + 1] = '  '
                    i += 2
                else:
                    i += 1
        return chunks

    def _ends_sentence(self, chunk):
        if chunk[-1:] in ('"', "'"):
            chunk = chunk[:-1]
        return (len(chunk) >= 2 and chunk[-1] in '.!?'
                and 'a' <= chunk[-2] <= 'z')

    def _break_long_word(self, stack, line, used, width):
        room = 1 if width < 1 else width - used
        if self.break_long_words:
            end = room
            chunk = stack[-1]
            if self.break_on_hyphens and len(chunk) > room:
                hyphen = chunk.rfind('-', 0, room)
                if hyphen > 0 and chunk[:hyphen].strip('-'):
                    end = hyphen + 1
            line.append(chunk[:end])
            stack[-1] = chunk[end:]
        elif not line:
            line.append(stack.pop())

    def _wrap_chunks(self, chunks):
        max_lines = self.max_lines
        placeholder = self.placeholder
        drop = self.drop_whitespace
        if self.width <= 0:
            raise ValueError('invalid width %r (must be > 0)' % self.width)
        if max_lines is not None:
            margin = self.subsequent_indent if max_lines > 1 else self.initial_indent
            if len(margin) + len(placeholder.lstrip()) > self.width:
                raise ValueError('placeholder too large for max width')
        lines = []
        stack = chunks[::-1]
        while stack:
            line = []
            used = 0
            margin = self.subsequent_indent if lines else self.initial_indent
            width = self.width - len(margin)
            if drop and lines and not stack[-1].strip():
                stack.pop()
            while stack:
                size = len(stack[-1])
                if used + size > width:
                    break
                line.append(stack.pop())
                used += size
            if stack and len(stack[-1]) > width:
                self._break_long_word(stack, line, used, width)
                used = sum([len(c) for c in line])
            if drop and line and not line[-1].strip():
                used -= len(line.pop())
            if not line:
                continue
            if (max_lines is None or len(lines) + 1 < max_lines
                    or ((not stack or drop and len(stack) == 1 and not stack[0].strip())
                        and used <= width)):
                lines.append(margin + ''.join(line))
                continue
            # Out of lines: end this one with the placeholder.
            while line:
                if line[-1].strip() and used + len(placeholder) <= width:
                    line.append(placeholder)
                    lines.append(margin + ''.join(line))
                    break
                used -= len(line.pop())
            else:
                if lines:
                    previous = lines[-1].rstrip()
                    if len(previous) + len(placeholder) <= self.width:
                        lines[-1] = previous + placeholder
                        break
                lines.append(margin + placeholder.lstrip())
            break
        return lines

    def wrap(self, text):
        return self._wrap_chunks(self._split_chunks(text))

    def fill(self, text):
        return '\n'.join(self.wrap(text))


def wrap(text, width=70, **kwargs):
    return TextWrapper(width=width, **kwargs).wrap(text)


def fill(text, width=70, **kwargs):
    return TextWrapper(width=width, **kwargs).fill(text)


def shorten(text, width, **kwargs):
    wrapper = TextWrapper(width=width, max_lines=1, **kwargs)
    return wrapper.fill(' '.join(text.strip().split()))


def dedent(text):
    lines = text.split('\n')
    margin = None
    for i, line in enumerate(lines):
        body = line.lstrip(' \t')
        if not body:
            lines[i] = ''
            continue
        lead = line[:len(line) - len(body)]
        if margin is None:
            margin = lead
        elif not lead.startswith(margin):
            shared = 0
            limit = min(len(lead), len(margin))
            while shared < limit and lead[shared] == margin[shared]:
                shared += 1
            margin = margin[:shared]
    if margin:
        width = len(margin)
        lines = [line[width:] for line in lines]
    return '\n'.join(lines)


def indent(text, prefix, predicate=None):
    out = []
    for line in text.splitlines(True):
        if not line.isspace() if predicate is None else predicate(line):
            out.append(prefix)
        out.append(line)
    return ''.join(out)
