"""Module level example.

>>> 1 + 1
2
"""
import contextlib
import doctest
import io
import sys


def add(a, b):
    """Add two numbers.

    >>> add(1, 2)
    3
    >>> add('a', 'b')
    'ab'
    >>> x = add(2, 2)
    >>> x
    4
    >>> print(add(1, 1))
    2
    >>> None
    >>> add(1,
    ...     5)
    6
    >>> for i in range(2):
    ...     print(i)
    0
    1
    """
    return a + b


def bad(x):
    """
    >>> bad(1)
    100
    >>> bad(2)
    >>> y = 1
    >>> y
    """
    return x


def boom():
    """
    >>> boom()
    Traceback (most recent call last):
      ...
    ValueError: nope
    >>> boom()
    Traceback (most recent call last):
    ValueError: other
    >>> 1 / 0
    Traceback (most recent call last):
        ...
    ZeroDivisionError: division by zero
    >>> raise KeyError('k')  # doctest: +IGNORE_EXCEPTION_DETAIL
    Traceback (most recent call last):
    mod.KeyError: something else
    >>> undefined_name
    """
    raise ValueError('nope')


class Stack:
    """A stack.

    >>> s = Stack()
    >>> s.push(1)
    >>> s.items
    [1]
    >>> list(range(30))  # doctest: +ELLIPSIS
    [0, 1, ..., 29]
    >>> print('a   b\\n c')  # doctest: +NORMALIZE_WHITESPACE
    a b c
    >>> print('a\\n\\nb')
    a
    <BLANKLINE>
    b
    >>> True
    1
    >>> 'skipped'  # doctest: +SKIP
    'nope'
    """

    def __init__(self):
        self.items = []

    def push(self, item):
        """
        >>> s = Stack()
        >>> s.push(3); s.items; ';'  # a; comment
        [3]
        ';'
        """
        self.items.append(item)

    @property
    def top(self):
        """
        >>> Stack().top is None
        True
        """
        return self.items[-1] if self.items else None

    @staticmethod
    def make():
        """
        >>> Stack.make().items
        ['wrong']
        """
        return Stack()


def nodoc():
    return 1


__test__ = {'extra': '>>> nodoc()\n1\n'}


def show(fn, *args, **kwargs):
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        result = fn(*args, **kwargs)
    text = out.getvalue().replace(__file__, 'main.py')
    print('\n'.join(l for l in text.split('\n') if not l.startswith('      ')))
    print(result)


show(doctest.testmod)
print('=== verbose')
show(doctest.run_docstring_examples, add, {'add': add}, verbose=True, name='add')
show(doctest.run_docstring_examples, bad, {'bad': bad}, name='bad')
print(doctest.testmod(report=False, optionflags=doctest.FAIL_FAST | doctest.REPORT_ONLY_FIRST_FAILURE) if False else 'skip')


def diff():
    """
    >>> print('one\\ntwo\\nthree\\nfour')
    one
    2
    three
    four
    """


show(doctest.run_docstring_examples, diff, {}, name='diff', optionflags=doctest.REPORT_UDIFF)
show(doctest.run_docstring_examples, diff, {}, name='diff', optionflags=doctest.REPORT_CDIFF)
show(doctest.run_docstring_examples, diff, {}, name='diff', optionflags=doctest.REPORT_NDIFF)
parser = doctest.DocTestParser()
for ex in parser.get_examples('Text\n  >>> a = 1  # doctest: +SKIP\n  >>> a\n  1\n\nmore'):
    print(repr(ex.source), repr(ex.want), ex.lineno, ex.indent, ex.options)
print(doctest.TestResults(1, 2), doctest.TestResults(0, 0, skipped=2))
