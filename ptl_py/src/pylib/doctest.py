"""Run the examples in docstrings and compare the output."""
import contextlib
import io
import linecache
import re
import sys
import traceback
from collections import namedtuple

__all__ = ['register_optionflag', 'DONT_ACCEPT_TRUE_FOR_1', 'DONT_ACCEPT_BLANKLINE', 'NORMALIZE_WHITESPACE', 'ELLIPSIS', 'SKIP',
           'IGNORE_EXCEPTION_DETAIL', 'COMPARISON_FLAGS', 'REPORT_UDIFF', 'REPORT_CDIFF', 'REPORT_NDIFF', 'REPORT_ONLY_FIRST_FAILURE',
           'REPORTING_FLAGS', 'FAIL_FAST', 'Example', 'DocTest', 'DocTestParser', 'DocTestFinder', 'DocTestRunner', 'OutputChecker',
           'DocTestFailure', 'UnexpectedException', 'run_docstring_examples', 'testmod', 'DocTestSuite', 'TestResults']

OPTIONFLAGS_BY_NAME = {}


def register_optionflag(name):
    return OPTIONFLAGS_BY_NAME.setdefault(name, 1 << len(OPTIONFLAGS_BY_NAME))


DONT_ACCEPT_TRUE_FOR_1 = register_optionflag('DONT_ACCEPT_TRUE_FOR_1')
DONT_ACCEPT_BLANKLINE = register_optionflag('DONT_ACCEPT_BLANKLINE')
NORMALIZE_WHITESPACE = register_optionflag('NORMALIZE_WHITESPACE')
ELLIPSIS = register_optionflag('ELLIPSIS')
SKIP = register_optionflag('SKIP')
IGNORE_EXCEPTION_DETAIL = register_optionflag('IGNORE_EXCEPTION_DETAIL')
COMPARISON_FLAGS = DONT_ACCEPT_TRUE_FOR_1 | DONT_ACCEPT_BLANKLINE | NORMALIZE_WHITESPACE | ELLIPSIS | SKIP | IGNORE_EXCEPTION_DETAIL
REPORT_UDIFF = register_optionflag('REPORT_UDIFF')
REPORT_CDIFF = register_optionflag('REPORT_CDIFF')
REPORT_NDIFF = register_optionflag('REPORT_NDIFF')
REPORT_ONLY_FIRST_FAILURE = register_optionflag('REPORT_ONLY_FIRST_FAILURE')
FAIL_FAST = register_optionflag('FAIL_FAST')
REPORTING_FLAGS = REPORT_UDIFF | REPORT_CDIFF | REPORT_NDIFF | REPORT_ONLY_FIRST_FAILURE | FAIL_FAST

BLANKLINE_MARKER = '<BLANKLINE>'
ELLIPSIS_MARKER = '...'

_HEADER = re.compile(r'^Traceback \((?:most recent call last|innermost last)\):\s*$')
_DIRECTIVE = re.compile(r'#\s*doctest:\s*([^\n\'"]*)$', re.MULTILINE)
_QUIET_LINE = re.compile(r'^[ ]*(#.*)?$')
_DOC_LINE = re.compile(r'(^|.*:)\s*\w*("|\')')


class TestResults(namedtuple('TestResults', 'failed attempted')):
    def __new__(cls, failed, attempted, *, skipped=0):
        self = super().__new__(cls, failed, attempted)
        self.skipped = skipped
        return self

    def __repr__(self):
        extra = f', skipped={self.skipped}' if self.skipped else ''
        return f'TestResults(failed={self.failed}, attempted={self.attempted}{extra})'


def _indent(text, width=4):
    return re.sub('(?m)^(?!$)', ' ' * width, text)


def _plural(n, word):
    return f'{n} {word}' if n == 1 else f'{n} {word}s'


class Example:
    def __init__(self, source, want, exc_msg=None, lineno=0, indent=0, options=None):
        if not source.endswith('\n'):
            source += '\n'
        if want and not want.endswith('\n'):
            want += '\n'
        if exc_msg is not None and not exc_msg.endswith('\n'):
            exc_msg += '\n'
        self.source, self.want, self.exc_msg, self.lineno, self.indent = source, want, exc_msg, lineno, indent
        self.options = {} if options is None else options


class DocTest:
    def __init__(self, examples, globs, name, filename, lineno, docstring):
        self.examples, self.docstring, self.name, self.filename, self.lineno = examples, docstring, name, filename, lineno
        self.globs = globs.copy()

    def __repr__(self):
        n = len(self.examples)
        count = 'no examples' if not n else _plural(n, 'example')
        return f'<{type(self).__name__} {self.name} from {self.filename}:{self.lineno} ({count})>'

    def __lt__(self, other):
        return (self.name, self.filename or '', self.lineno or 0) < (other.name, other.filename or '', other.lineno or 0)


class DocTestParser:
    def parse(self, string, name='<string>'):
        """Split a docstring into text pieces and Examples."""
        lines = string.expandtabs().split('\n')
        margin = min((len(l) - len(l.lstrip(' ')) for l in lines if l.strip(' ')), default=0)
        if margin:
            lines = [l[margin:] for l in lines]
        output, text, i = [], [], 0
        n = len(lines)
        while i < n:
            line = lines[i]
            body = line.lstrip(' ')
            if not body.startswith('>>>'):
                text.append(line + '\n')
                i += 1
                continue
            indent = len(line) - len(body)
            start = i
            source = []
            prompt = '>>>'
            while i < n and lines[i].startswith(' ' * indent + prompt):
                rest = lines[i][indent + 3:]
                if rest and rest[0] != ' ':
                    raise ValueError('line %r of the docstring for %s lacks blank after %s: %r' % (i + 1, name, prompt, lines[i]))
                source.append(rest[1:])
                prompt = '...'
                i += 1
            want = []
            while i < n and lines[i].strip(' ') and not lines[i].lstrip(' ').startswith('>>>'):
                if not lines[i].startswith(' ' * indent):
                    raise ValueError('line %r of the docstring for %s has inconsistent leading whitespace: %r' % (i + 1, name, lines[i]))
                want.append(lines[i][indent:] + '\n')
                i += 1
            code = '\n'.join(source) + '\n'
            options = self._options(code, name, start)
            if all(_QUIET_LINE.match(s) for s in source):
                continue
            exc_msg = None
            if want and _HEADER.match(want[0]):
                for k in range(1, len(want)):
                    if re.match(r'\w', want[k]):
                        exc_msg = ''.join(want[k:])
                        break
            output.append(''.join(text))
            text = []
            output.append(Example(code, ''.join(want), exc_msg, start, margin + indent, options))
        output.append(''.join(text))
        return output

    def _options(self, source, name, lineno):
        options = {}
        for found in _DIRECTIVE.finditer(source):
            for option in found.group(1).replace(',', ' ').split():
                if option[0] not in '+-' or option[1:] not in OPTIONFLAGS_BY_NAME:
                    raise ValueError('line %r of the doctest for %s has an invalid option: %r' % (lineno + 1, name, option))
                options[OPTIONFLAGS_BY_NAME[option[1:]]] = option[0] == '+'
        if options and all(_QUIET_LINE.match(s) for s in source.split('\n')):
            raise ValueError('line %r of the doctest for %s has an option directive on a line with no example: %r' % (lineno, name, source))
        return options

    def get_examples(self, string, name='<string>'):
        return [x for x in self.parse(string, name) if isinstance(x, Example)]

    def get_doctest(self, string, globs, name, filename, lineno):
        return DocTest(self.get_examples(string, name), globs, name, filename, lineno, string)


def _is_routine(obj):
    return type(obj).__name__ in ('function', 'builtin_function_or_method', 'method', 'method_descriptor')


class DocTestFinder:
    def __init__(self, verbose=False, parser=None, recurse=True, exclude_empty=True):
        self._verbose, self._recurse, self._exclude_empty = verbose, recurse, exclude_empty
        self._parser = parser or DocTestParser()

    def find(self, obj, name=None, module=None, globs=None, extraglobs=None):
        if self._verbose:
            print('Finding tests in %s' % name)
        if name is None:
            name = getattr(obj, '__name__', None)
            if name is None:
                raise ValueError("DocTestFinder.find: name must be provided when obj.__name__ doesn't exist: %r" % (type(obj),))
        if module is False:
            module = None
        elif module is None:
            module = obj if type(obj) is type(sys) else sys.modules.get(getattr(obj, '__module__', None) or '__main__')
        filename = getattr(module, '__file__', None)
        lines = (linecache.getlines(filename) or None) if filename else None
        if globs is None:
            globs = {} if module is None else module.__dict__.copy()
        else:
            globs = globs.copy()
        if extraglobs is not None:
            globs.update(extraglobs)
        globs.setdefault('__name__', '__main__')
        tests = []
        self._find(tests, obj, name, module, filename, lines, globs, set())
        tests.sort()
        return tests

    def _from_module(self, module, obj):
        if module is None:
            return True
        if isinstance(obj, property):
            return True
        inner = getattr(obj, '__wrapped__', obj)
        if hasattr(inner, '__globals__'):
            return inner.__globals__ is module.__dict__ or inner.__module__ == module.__name__
        return getattr(inner, '__module__', module.__name__) == module.__name__

    def _find(self, tests, obj, name, module, filename, lines, globs, seen):
        if id(obj) in seen:
            return
        seen.add(id(obj))
        test = self._get_test(obj, name, module, filename, lines, globs)
        if test is not None:
            tests.append(test)
        if not self._recurse:
            return
        if type(obj) is type(sys):
            for key, value in list(obj.__dict__.items()):
                if (_is_routine(getattr(value, '__wrapped__', value)) or isinstance(value, type)) and self._from_module(module, value):
                    self._find(tests, value, f'{name}.{key}', module, filename, lines, globs, seen)
            for key, value in getattr(obj, '__test__', {}).items():
                if not isinstance(key, str):
                    raise ValueError('DocTestFinder.find: __test__ keys must be strings: %r' % (type(key),))
                self._find(tests, value, f'{name}.__test__.{key}', module, filename, lines, globs, seen)
        if isinstance(obj, type):
            for key, value in list(vars(obj).items()):
                if isinstance(value, (staticmethod, classmethod)):
                    value = value.__func__
                if (_is_routine(value) or isinstance(value, (type, property))) and self._from_module(module, value):
                    self._find(tests, value, f'{name}.{key}', module, filename, lines, globs, seen)

    def _get_test(self, obj, name, module, filename, lines, globs):
        if isinstance(obj, str):
            docstring = obj
        else:
            docstring = getattr(obj, '__doc__', None)
            if docstring is None:
                docstring = ''
            elif not isinstance(docstring, str):
                docstring = str(docstring)
        if self._exclude_empty and not docstring:
            return None
        lineno = self._find_lineno(obj, lines)
        return self._parser.get_doctest(docstring, globs, name, filename, lineno)

    def _find_lineno(self, obj, lines):
        lineno = None
        if type(obj) is type(sys):
            lineno = 0
        elif isinstance(obj, type) and lines:
            pattern = re.compile(r'^\s*class\s*%s\b' % re.escape(obj.__name__))
            lineno = next((i for i, line in enumerate(lines) if pattern.match(line)), None)
        else:
            if isinstance(obj, property):
                obj = obj.fget
            obj = getattr(obj, '__func__', obj)
            obj = getattr(obj, '__wrapped__', obj)
            code = getattr(obj, '__code__', None)
            if code is not None:
                lineno = code.co_firstlineno - 1
        if lineno is None or lines is None:
            return None if lineno is None else lineno + 1
        for i in range(lineno, len(lines)):
            if _DOC_LINE.match(lines[i]):
                return i
        return None


class OutputChecker:
    def check_output(self, want, got, optionflags):
        if got == want:
            return True
        if not optionflags & DONT_ACCEPT_TRUE_FOR_1 and (got, want) in (('True\n', '1\n'), ('False\n', '0\n')):
            return True
        if not optionflags & DONT_ACCEPT_BLANKLINE:
            want = re.sub(r'(?m)^%s\s*?$' % re.escape(BLANKLINE_MARKER), '', want)
            got = re.sub(r'(?m)^[^\S\n]+$', '', got)
            if got == want:
                return True
        if optionflags & NORMALIZE_WHITESPACE:
            got, want = ' '.join(got.split()), ' '.join(want.split())
            if got == want:
                return True
        return bool(optionflags & ELLIPSIS) and _ellipsis_match(want, got)

    def _fancy(self, want, got, optionflags):
        if not optionflags & (REPORT_UDIFF | REPORT_CDIFF | REPORT_NDIFF):
            return False
        return bool(optionflags & REPORT_NDIFF) or want.count('\n') > 2 and got.count('\n') > 2

    def output_difference(self, example, got, optionflags):
        want = example.want
        if not optionflags & DONT_ACCEPT_BLANKLINE:
            got = re.sub('(?m)^[ ]*(?=\n)', BLANKLINE_MARKER, got)
        if self._fancy(want, got, optionflags):
            import difflib
            a, b = want.splitlines(True), got.splitlines(True)
            if optionflags & REPORT_UDIFF:
                diff = list(difflib.unified_diff(a, b, n=2))[2:]
                kind = 'unified diff with -expected +actual'
            elif optionflags & REPORT_CDIFF:
                diff = list(difflib.context_diff(a, b, n=2))[2:]
                kind = 'context diff with expected followed by actual'
            else:
                diff = list(difflib.Differ(charjunk=difflib.IS_CHARACTER_JUNK).compare(a, b))
                kind = 'ndiff with -expected +actual'
            return f'Differences ({kind}):\n' + _indent(''.join(diff))
        if want and got:
            return f'Expected:\n{_indent(want)}Got:\n{_indent(got)}'
        if want:
            return f'Expected:\n{_indent(want)}Got nothing\n'
        if got:
            return f'Expected nothing\nGot:\n{_indent(got)}'
        return 'Expected nothing\nGot nothing\n'


def _ellipsis_match(want, got):
    if ELLIPSIS_MARKER not in want:
        return want == got
    pieces = want.split(ELLIPSIS_MARKER)
    start, end = 0, len(got)
    first, last = pieces[0], pieces[-1]
    if first:
        if not got.startswith(first):
            return False
        start = len(first)
    if last:
        if not got.endswith(last):
            return False
        end -= len(last)
    if start > end:
        return False
    for piece in pieces[1:-1]:
        start = got.find(piece, start, end)
        if start < 0:
            return False
        start += len(piece)
    return True


class DocTestFailure(Exception):
    def __init__(self, test, example, got):
        self.test, self.example, self.got = test, example, got

    def __str__(self):
        return str(self.test)


class UnexpectedException(Exception):
    def __init__(self, test, example, exc_info):
        self.test, self.example, self.exc_info = test, example, exc_info

    def __str__(self):
        return str(self.test)


def _statements(source):
    """The parts of a one-line `a; b` example, so that each shows its value."""
    if ';' not in source or source.count('\n') > 1 or re.match(r'\s*(if|for|while|with|def|class|try|async|@)\b', source):
        return [source]
    parts, depth, start = [], 0, 0
    for found in re.finditer(r'''("(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|#.*)|([(\[{])|([)\]}])|(;)''', source):
        if found.group(2):
            depth += 1
        elif found.group(3):
            depth -= 1
        elif found.group(4) and not depth:
            parts.append(source[start:found.start()])
            start = found.end()
    parts.append(source[start:])
    return [p.strip() for p in parts if p.strip()]


def _run_source(source, filename, globs):
    """Run one example the way the interactive prompt does: show an expression's value."""
    for part in _statements(source):
        try:
            code = compile(part, filename, 'eval')
        except SyntaxError:
            exec(compile(part, filename, 'exec'), globs)
        else:
            value = eval(code, globs)
            if value is not None:
                print(repr(value))


def _exception_name(message):
    end = message.find('\n')
    name = message[:end] if end >= 0 else message
    colon = name.find(':')
    if colon >= 0:
        name = name[:colon]
    return name[name.rfind('.') + 1:]


class DocTestRunner:
    DIVIDER = '*' * 70

    def __init__(self, checker=None, verbose=None, optionflags=0):
        self._checker = checker or OutputChecker()
        self._verbose = '-v' in sys.argv if verbose is None else verbose
        self.optionflags = self.original_optionflags = optionflags
        self.tries = self.failures = self.skips = 0
        self._stats = {}

    def report_start(self, out, test, example):
        if self._verbose:
            out('Trying:\n' + _indent(example.source)
                + ('Expecting:\n' + _indent(example.want) if example.want else 'Expecting nothing\n'))

    def report_success(self, out, test, example, got):
        if self._verbose:
            out('ok\n')

    def report_failure(self, out, test, example, got):
        out(self._header(test, example) + self._checker.output_difference(example, got, self.optionflags))

    def report_unexpected_exception(self, out, test, example, exc_info):
        out(self._header(test, example) + 'Exception raised:\n' + _indent(''.join(traceback.format_exception(*exc_info))))

    def _header(self, test, example):
        out = [self.DIVIDER]
        if test.filename:
            known = test.lineno is not None and example.lineno is not None
            line = test.lineno + example.lineno + 1 if known else '?'
            out.append(f'File "{test.filename}", line {line}, in {test.name}')
        else:
            out.append(f'Line {example.lineno + 1}, in {test.name}')
        out.append('Failed example:')
        out.append(_indent(example.source))
        return '\n'.join(out)

    def run(self, test, compileflags=None, out=None, clear_globs=True):
        if out is None:
            out = sys.stdout.write
        failures = attempted = skips = 0
        for number, example in enumerate(test.examples):
            self.optionflags = self.original_optionflags
            for flag, on in example.options.items():
                self.optionflags = self.optionflags | flag if on else self.optionflags & ~flag
            attempted += 1
            if self.optionflags & SKIP:
                skips += 1
                continue
            quiet = self.optionflags & REPORT_ONLY_FIRST_FAILURE and failures > 0
            if not quiet:
                self.report_start(out, test, example)
            buffer = io.StringIO()
            error = None
            try:
                with contextlib.redirect_stdout(buffer):
                    _run_source(example.source, f'<doctest {test.name}[{number}]>', test.globs)
            except KeyboardInterrupt:
                raise
            except BaseException as e:
                error = (type(e), e, e.__traceback__)
            got = buffer.getvalue()
            if got and not got.endswith('\n'):
                got += '\n'
            if error is None:
                ok = self._checker.check_output(example.want, got, self.optionflags)
            elif example.exc_msg is None:
                ok = None
            else:
                message = ''.join(traceback.format_exception_only(*error[:2]))
                ok = self._checker.check_output(example.exc_msg, message, self.optionflags)
                if not ok and self.optionflags & IGNORE_EXCEPTION_DETAIL:
                    ok = self._checker.check_output(_exception_name(example.exc_msg), _exception_name(message), self.optionflags)
                got += 'Traceback (most recent call last):\n' + message
            if ok:
                if not quiet:
                    self.report_success(out, test, example, got)
            else:
                failures += 1
                if not quiet:
                    if ok is None:
                        self.report_unexpected_exception(out, test, example, error)
                    else:
                        self.report_failure(out, test, example, got)
                if self.optionflags & FAIL_FAST:
                    break
        self.optionflags = self.original_optionflags
        old = self._stats.get(test.name, (0, 0, 0))
        self._stats[test.name] = (old[0] + failures, old[1] + attempted, old[2] + skips)
        self.failures += failures
        self.tries += attempted
        self.skips += skips
        if clear_globs:
            test.globs.clear()
        return TestResults(failures, attempted, skipped=skips)

    def summarize(self, verbose=None):
        if verbose is None:
            verbose = self._verbose
        notests, passed, failed = [], [], []
        for name, (failures, tries, skips) in self._stats.items():
            if not tries:
                notests.append(name)
            elif not failures:
                passed.append((name, tries))
            else:
                failed.append((name, (failures, tries)))
        if verbose:
            if notests:
                print(f"{_plural(len(notests), 'item')} had no tests:")
                for name in sorted(notests):
                    print(f'    {name}')
            if passed:
                print(f"{_plural(len(passed), 'item')} passed all tests:")
                for name, count in sorted(passed):
                    print(f" {count:3d} test{'' if count == 1 else 's'} in {name}")
        if failed:
            print(self.DIVIDER)
            print(f"{_plural(len(failed), 'item')} had failures:")
            for name, (failures, tries) in sorted(failed):
                print(f' {failures:3d} of {tries:3d} in {name}')
        if verbose:
            print(f"{_plural(self.tries, 'test')} in {_plural(len(self._stats), 'item')}.")
            rest = f' and {self.failures} failed' if self.failures else ''
            print(f'{self.tries - self.failures} passed{rest}.')
        if failed:
            skipped = f" and {_plural(self.skips, 'skipped test')}" if self.skips else ''
            print(f"***Test Failed*** {_plural(self.failures, 'failure')}{skipped}.")
        elif verbose:
            print('Test passed.')
        return TestResults(self.failures, self.tries, skipped=self.skips)


def testmod(m=None, name=None, globs=None, verbose=None, report=True, optionflags=0, extraglobs=None, raise_on_error=False,
            exclude_empty=False):
    if m is None:
        m = sys.modules.get('__main__')
    if type(m) is not type(sys):
        raise TypeError('testmod: module required; %r' % (m,))
    finder = DocTestFinder(exclude_empty=exclude_empty)
    runner = (DebugRunner if raise_on_error else DocTestRunner)(verbose=verbose, optionflags=optionflags)
    for test in finder.find(m, name or m.__name__, globs=globs, extraglobs=extraglobs):
        runner.run(test)
    if report:
        runner.summarize()
    return TestResults(runner.failures, runner.tries, skipped=runner.skips)


class DebugRunner(DocTestRunner):
    def report_unexpected_exception(self, out, test, example, exc_info):
        raise UnexpectedException(test, example, exc_info)

    def report_failure(self, out, test, example, got):
        raise DocTestFailure(test, example, got)


def run_docstring_examples(f, globs, verbose=False, name='NoName', compileflags=None, optionflags=0):
    finder = DocTestFinder(verbose=verbose, recurse=False)
    runner = DocTestRunner(verbose=verbose, optionflags=optionflags)
    for test in finder.find(f, name, globs=globs):
        runner.run(test, compileflags=compileflags)


def DocTestSuite(module=None, globs=None, extraglobs=None, test_finder=None, **options):
    """The module's doctests as a unittest suite."""
    import unittest
    if module is None:
        module = sys.modules['__main__']

    class DocTestCase(unittest.TestCase):
        def __init__(self, test):
            super().__init__()
            self._dt_test = test

        def runTest(self):
            report = io.StringIO()
            runner = DocTestRunner(optionflags=options.get('optionflags', 0), verbose=False)
            results = runner.run(self._dt_test, out=report.write, clear_globs=False)
            if results.failed:
                test = self._dt_test
                line = 'unknown line number' if test.lineno is None else test.lineno
                raise self.failureException('Failed doctest test for %s\n  File "%s", line %s, in %s\n\n%s' % (
                    test.name, test.filename, line, test.name.split('.')[-1], report.getvalue()))

        def id(self):
            return self._dt_test.name

        def __str__(self):
            name = self._dt_test.name
            return f"{name.rsplit('.', 1)[-1]} ({'.'.join(name.split('.')[:-1])})"

        def shortDescription(self):
            return 'Doctest: ' + self._dt_test.name

    suite = unittest.TestSuite()
    for test in (test_finder or DocTestFinder()).find(module, globs=globs, extraglobs=extraglobs):
        if test.examples:
            suite.addTest(DocTestCase(test))
    return suite
