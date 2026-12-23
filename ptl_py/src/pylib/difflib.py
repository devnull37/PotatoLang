"""Comparing sequences."""

import re
from collections import namedtuple

__all__ = ['get_close_matches', 'ndiff', 'restore', 'SequenceMatcher', 'Differ', 'IS_CHARACTER_JUNK',
           'IS_LINE_JUNK', 'context_diff', 'unified_diff', 'Match']

Match = namedtuple('Match', 'a b size')


def _ratio(matches, length):
    if length:
        return 2.0 * matches / length
    return 1.0


class SequenceMatcher:
    __class_getitem__ = classmethod(type(list[int]))

    def __init__(self, isjunk=None, a='', b='', autojunk=True):
        self.isjunk = isjunk
        self.a = None
        self.b = None
        self.autojunk = autojunk
        self.set_seqs(a, b)

    def set_seqs(self, a, b):
        self.set_seq1(a)
        self.set_seq2(b)

    def set_seq1(self, a):
        if a is self.a:
            return
        self.a = a
        self.matching_blocks = None
        self.opcodes = None

    def set_seq2(self, b):
        if b is self.b:
            return
        self.b = b
        self.matching_blocks = None
        self.opcodes = None
        self.fullbcount = None
        self._index_b()

    def _index_b(self):
        b = self.b
        positions = {}
        for i, element in enumerate(b):
            found = positions.get(element)
            if found is None:
                positions[element] = [i]
            else:
                found.append(i)
        junk = set()
        isjunk = self.isjunk
        if isjunk:
            junk = set([element for element in positions if isjunk(element)])
            for element in junk:
                del positions[element]
        popular = set()
        size = len(b)
        if self.autojunk and size >= 200:
            limit = size // 100 + 1
            popular = set([e for e, found in positions.items() if len(found) > limit])
            for element in popular:
                del positions[element]
        self.b2j = positions
        self.bjunk = junk
        self.bpopular = popular

    def find_longest_match(self, alo=0, ahi=None, blo=0, bhi=None):
        a = self.a
        b = self.b
        positions = self.b2j.get
        junk = self.bjunk
        if ahi is None:
            ahi = len(a)
        if bhi is None:
            bhi = len(b)
        best_i = alo
        best_j = blo
        best = 0
        # lengths[j]: size of the longest match ending at a[i - 1] and b[j].
        lengths = {}
        nothing = ()
        for i in range(alo, ahi):
            current = {}
            previous = lengths.get
            for j in positions(a[i], nothing):
                if j < blo:
                    continue
                if j >= bhi:
                    break
                size = current[j] = previous(j - 1, 0) + 1
                if size > best:
                    best_i = i - size + 1
                    best_j = j - size + 1
                    best = size
            lengths = current
        # Grow the match with plain elements first, then with junk on both sides.
        for wanted in (False, True):
            while (best_i > alo and best_j > blo and (b[best_j - 1] in junk) == wanted
                   and a[best_i - 1] == b[best_j - 1]):
                best_i -= 1
                best_j -= 1
                best += 1
            while (best_i + best < ahi and best_j + best < bhi
                   and (b[best_j + best] in junk) == wanted and a[best_i + best] == b[best_j + best]):
                best += 1
        return Match(best_i, best_j, best)

    def get_matching_blocks(self):
        if self.matching_blocks is not None:
            return self.matching_blocks
        len_a = len(self.a)
        len_b = len(self.b)
        todo = [(0, len_a, 0, len_b)]
        found = []
        while todo:
            alo, ahi, blo, bhi = todo.pop()
            match = self.find_longest_match(alo, ahi, blo, bhi)
            i, j, size = match
            if size:
                found.append(match)
                if alo < i and blo < j:
                    todo.append((alo, i, blo, j))
                if i + size < ahi and j + size < bhi:
                    todo.append((i + size, ahi, j + size, bhi))
        found.sort()
        merged = []
        i1 = j1 = k1 = 0
        for i2, j2, k2 in found:
            if i1 + k1 == i2 and j1 + k1 == j2:
                k1 += k2
            else:
                if k1:
                    merged.append(Match(i1, j1, k1))
                i1, j1, k1 = i2, j2, k2
        if k1:
            merged.append(Match(i1, j1, k1))
        merged.append(Match(len_a, len_b, 0))
        self.matching_blocks = merged
        return merged

    def get_opcodes(self):
        if self.opcodes is not None:
            return self.opcodes
        i = j = 0
        result = self.opcodes = []
        for ai, bj, size in self.get_matching_blocks():
            if i < ai and j < bj:
                result.append(('replace', i, ai, j, bj))
            elif i < ai:
                result.append(('delete', i, ai, j, bj))
            elif j < bj:
                result.append(('insert', i, ai, j, bj))
            i = ai + size
            j = bj + size
            if size:
                result.append(('equal', ai, i, bj, j))
        return result

    def get_grouped_opcodes(self, n=3):
        codes = self.get_opcodes() or [('equal', 0, 1, 0, 1)]
        tag, i1, i2, j1, j2 = codes[0]
        if tag == 'equal':
            codes[0] = (tag, max(i1, i2 - n), i2, max(j1, j2 - n), j2)
        tag, i1, i2, j1, j2 = codes[-1]
        if tag == 'equal':
            codes[-1] = (tag, i1, min(i2, i1 + n), j1, min(j2, j1 + n))
        group = []
        for tag, i1, i2, j1, j2 in codes:
            if tag == 'equal' and i2 - i1 > n + n:
                group.append((tag, i1, min(i2, i1 + n), j1, min(j2, j1 + n)))
                yield group
                group = []
                i1 = max(i1, i2 - n)
                j1 = max(j1, j2 - n)
            group.append((tag, i1, i2, j1, j2))
        if group and not (len(group) == 1 and group[0][0] == 'equal'):
            yield group

    def ratio(self):
        matches = 0
        for block in self.get_matching_blocks():
            matches += block[2]
        return _ratio(matches, len(self.a) + len(self.b))

    def quick_ratio(self):
        counts = self.fullbcount
        if counts is None:
            counts = self.fullbcount = {}
            for element in self.b:
                counts[element] = counts.get(element, 0) + 1
        left = {}
        matches = 0
        for element in self.a:
            available = left[element] if element in left else counts.get(element, 0)
            left[element] = available - 1
            if available > 0:
                matches += 1
        return _ratio(matches, len(self.a) + len(self.b))

    def real_quick_ratio(self):
        len_a = len(self.a)
        len_b = len(self.b)
        return _ratio(min(len_a, len_b), len_a + len_b)


def get_close_matches(word, possibilities, n=3, cutoff=0.6):
    if not n > 0:
        raise ValueError('n must be > 0: %r' % (n,))
    if not 0.0 <= cutoff <= 1.0:
        raise ValueError('cutoff must be in [0.0, 1.0]: %r' % (cutoff,))
    scored = []
    matcher = SequenceMatcher()
    matcher.set_seq2(word)
    for candidate in possibilities:
        matcher.set_seq1(candidate)
        if (matcher.real_quick_ratio() >= cutoff and matcher.quick_ratio() >= cutoff
                and matcher.ratio() >= cutoff):
            scored.append((matcher.ratio(), candidate))
    scored.sort(reverse=True)
    return [candidate for _, candidate in scored[:n]]


def IS_LINE_JUNK(line, pat=None):
    if pat is None:
        return line.strip() in ('', '#')
    return pat(line) is not None


def IS_CHARACTER_JUNK(ch, ws=' \t'):
    return ch in ws


def _dump(tag, lines, low, high):
    for i in range(low, high):
        yield '%s %s' % (tag, lines[i])


def _keep_space(line, marks):
    return ''.join([c if mark == ' ' and c.isspace() else mark
                    for c, mark in zip(line, marks)]).rstrip()


class Differ:
    def __init__(self, linejunk=None, charjunk=None):
        self.linejunk = linejunk
        self.charjunk = charjunk

    def compare(self, a, b):
        matcher = SequenceMatcher(self.linejunk, a, b)
        for tag, alo, ahi, blo, bhi in matcher.get_opcodes():
            if tag == 'replace':
                yield from self._replace(a, alo, ahi, b, blo, bhi)
            elif tag == 'delete':
                yield from _dump('-', a, alo, ahi)
            elif tag == 'insert':
                yield from _dump('+', b, blo, bhi)
            else:
                yield from _dump(' ', a, alo, ahi)

    def _closest_pair(self, matcher, a, alo, ahi, b, blo, bhi):
        """The most similar (i, j, identical) lines, or None."""
        best = 0.74
        best_i = best_j = 0
        equal = None
        for j in range(blo, bhi):
            line = b[j]
            matcher.set_seq2(line)
            for i in range(alo, ahi):
                other = a[i]
                if other == line:
                    if equal is None:
                        equal = (i, j)
                    continue
                matcher.set_seq1(other)
                if matcher.real_quick_ratio() > best and matcher.quick_ratio() > best:
                    score = matcher.ratio()
                    if score > best:
                        best = score
                        best_i = i
                        best_j = j
        if best >= 0.75:
            return best_i, best_j, False
        if equal is not None:
            return equal[0], equal[1], True
        return None

    def _replace(self, a, alo, ahi, b, blo, bhi):
        """Synchronise a replaced block on its most similar lines, without recursion."""
        matcher = SequenceMatcher(self.charjunk)
        todo = [(None, alo, ahi, blo, bhi)]
        while todo:
            pair, alo, ahi, blo, bhi = todo.pop()
            if pair is not None:
                i, j, identical = pair
                if identical:
                    yield '  ' + a[i]
                else:
                    yield from self._changed_pair(matcher, a[i], b[j])
            elif alo < ahi and blo < bhi:
                found = self._closest_pair(matcher, a, alo, ahi, b, blo, bhi)
                if found is None:
                    if bhi - blo < ahi - alo:
                        yield from _dump('+', b, blo, bhi)
                        yield from _dump('-', a, alo, ahi)
                    else:
                        yield from _dump('-', a, alo, ahi)
                        yield from _dump('+', b, blo, bhi)
                    continue
                i, j, _ = found
                todo.append((None, i + 1, ahi, j + 1, bhi))
                todo.append((found, 0, 0, 0, 0))
                todo.append((None, alo, i, blo, j))
            elif alo < ahi:
                yield from _dump('-', a, alo, ahi)
            elif blo < bhi:
                yield from _dump('+', b, blo, bhi)

    def _changed_pair(self, matcher, old, new):
        old_marks = []
        new_marks = []
        matcher.set_seqs(old, new)
        for tag, i1, i2, j1, j2 in matcher.get_opcodes():
            if tag == 'replace':
                old_marks.append('^' * (i2 - i1))
                new_marks.append('^' * (j2 - j1))
            elif tag == 'delete':
                old_marks.append('-' * (i2 - i1))
            elif tag == 'insert':
                new_marks.append('+' * (j2 - j1))
            else:
                old_marks.append(' ' * (i2 - i1))
                new_marks.append(' ' * (j2 - j1))
        old_tags = _keep_space(old, ''.join(old_marks))
        new_tags = _keep_space(new, ''.join(new_marks))
        yield '- ' + old
        if old_tags:
            yield '? %s\n' % old_tags
        yield '+ ' + new
        if new_tags:
            yield '? %s\n' % new_tags


def ndiff(a, b, linejunk=None, charjunk=IS_CHARACTER_JUNK):
    return Differ(linejunk, charjunk).compare(a, b)


def restore(delta, which):
    if which not in (1, 2):
        raise ValueError('unknown delta choice (must be 1 or 2): %r' % which)
    prefixes = ('  ', '- ' if which == 1 else '+ ')
    for line in delta:
        if line[:2] in prefixes:
            yield line[2:]


def _check_lines(a, b, texts):
    for lines in (a, b):
        if lines and not isinstance(lines[0], str):
            raise TypeError('lines to compare must be str, not %s (%r)'
                            % (type(lines[0]).__name__, lines[0]))
    if isinstance(a, str):
        raise TypeError('input must be a sequence of strings, not %s' % type(a).__name__)
    if isinstance(b, str):
        raise TypeError('input must be a sequence of strings, not %s' % type(b).__name__)
    for text in texts:
        if not isinstance(text, str):
            raise TypeError('all arguments must be str, not: %r' % (text,))


def _unified_range(start, stop):
    first = start + 1
    length = stop - start
    if length == 1:
        return str(first)
    if not length:
        first -= 1
    return '%d,%d' % (first, length)


def _context_range(start, stop):
    first = start + 1
    length = stop - start
    if not length:
        first -= 1
    if length <= 1:
        return str(first)
    return '%d,%d' % (first, first + length - 1)


def unified_diff(a, b, fromfile='', tofile='', fromfiledate='', tofiledate='', n=3,
                 lineterm='\n'):
    _check_lines(a, b, (fromfile, tofile, fromfiledate, tofiledate, lineterm))
    started = False
    for group in SequenceMatcher(None, a, b).get_grouped_opcodes(n):
        if not started:
            started = True
            before = '\t' + fromfiledate if fromfiledate else ''
            after = '\t' + tofiledate if tofiledate else ''
            yield '--- %s%s%s' % (fromfile, before, lineterm)
            yield '+++ %s%s%s' % (tofile, after, lineterm)
        first = group[0]
        last = group[-1]
        yield '@@ -%s +%s @@%s' % (_unified_range(first[1], last[2]),
                                   _unified_range(first[3], last[4]), lineterm)
        for tag, i1, i2, j1, j2 in group:
            if tag == 'equal':
                for line in a[i1:i2]:
                    yield ' ' + line
                continue
            if tag != 'insert':
                for line in a[i1:i2]:
                    yield '-' + line
            if tag != 'delete':
                for line in b[j1:j2]:
                    yield '+' + line


def context_diff(a, b, fromfile='', tofile='', fromfiledate='', tofiledate='', n=3,
                 lineterm='\n'):
    _check_lines(a, b, (fromfile, tofile, fromfiledate, tofiledate, lineterm))
    prefix = {'insert': '+ ', 'delete': '- ', 'replace': '! ', 'equal': '  '}
    started = False
    for group in SequenceMatcher(None, a, b).get_grouped_opcodes(n):
        if not started:
            started = True
            before = '\t' + fromfiledate if fromfiledate else ''
            after = '\t' + tofiledate if tofiledate else ''
            yield '*** %s%s%s' % (fromfile, before, lineterm)
            yield '--- %s%s%s' % (tofile, after, lineterm)
        first = group[0]
        last = group[-1]
        yield '***************' + lineterm
        yield '*** %s ****%s' % (_context_range(first[1], last[2]), lineterm)
        if any([code[0] == 'replace' or code[0] == 'delete' for code in group]):
            for tag, i1, i2, _, _ in group:
                if tag != 'insert':
                    for line in a[i1:i2]:
                        yield prefix[tag] + line
        yield '--- %s ----%s' % (_context_range(first[3], last[4]), lineterm)
        if any([code[0] == 'replace' or code[0] == 'insert' for code in group]):
            for tag, _, _, j1, j2 in group:
                if tag != 'delete':
                    for line in b[j1:j2]:
                        yield prefix[tag] + line
