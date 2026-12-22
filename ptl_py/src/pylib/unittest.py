"""Unit testing: TestCase, suites, a loader, a text runner and main()."""

import sys
import time
import re
import functools

__all__ = ['TestCase', 'TestSuite', 'TextTestRunner', 'TextTestResult', 'TestResult',
           'TestLoader', 'defaultTestLoader', 'main', 'SkipTest', 'skip', 'skipIf', 'skipUnless',
           'expectedFailure', 'FunctionTestCase', 'IsolatedAsyncioTestCase']

_case_classes = []
_NOTHING = object()


class SkipTest(Exception):
    pass


class _ShouldStop(Exception):
    pass


def _strclass(cls):
    return '%s.%s' % (cls.__module__, cls.__qualname__)


def _safe_repr(obj, short=False):
    try:
        result = repr(obj)
    except Exception:
        result = object.__repr__(obj)
    if not short or len(result) < 80:
        return result
    return result[:80] + ' [truncated]...'


def _shorten(text, head, tail):
    skip = len(text) - head - tail
    if skip > 12:
        return '%s[%d chars]%s' % (text[:head], skip, text[len(text) - tail:])
    return text


def _pair_reprs(first, second):
    reprs = (_safe_repr(first), _safe_repr(second))
    longest = max(len(reprs[0]), len(reprs[1]))
    if longest <= 80:
        return reprs
    a, b = reprs
    size = 0
    limit = min(len(a), len(b))
    while size < limit and a[size] == b[size]:
        size += 1
    prefix = a[:size]
    common = 80 - (longest - size + 5 + 12)
    if common > 5:
        prefix = _shorten(prefix, 5, common)
        return tuple(prefix + s[size:] for s in reprs)
    prefix = _shorten(prefix, 5, 5)
    return tuple(prefix + _shorten(s[size:], 41, 5) for s in reprs)


def _ndiff_of(first, second):
    import difflib
    import pprint
    return '\n' + '\n'.join(difflib.ndiff(pprint.pformat(first).splitlines(),
                                          pprint.pformat(second).splitlines()))


def skip(reason):
    def decorate(item):
        if not isinstance(item, type):
            @functools.wraps(item)
            def skipper(*args, **kwargs):
                raise SkipTest(reason)
            target = skipper
        else:
            target = item
        target.__unittest_skip__ = True
        target.__unittest_skip_why__ = reason
        return target
    if callable(reason) and not isinstance(reason, str):
        item, reason = reason, ''
        return decorate(item)
    return decorate


def skipIf(condition, reason):
    if condition:
        return skip(reason)
    return lambda item: item


def skipUnless(condition, reason):
    if not condition:
        return skip(reason)
    return lambda item: item


def expectedFailure(item):
    item.__unittest_expecting_failure__ = True
    return item


class _RaisesContext:
    def __init__(self, expected, case, expected_regex=None):
        self.expected = expected
        self.case = case
        self.expected_regex = expected_regex
        self.obj_name = None
        self.msg = None

    def handle(self, name, args, kwargs):
        classes = self.expected if isinstance(self.expected, tuple) else (self.expected,)
        for cls in classes:
            if not (isinstance(cls, type) and issubclass(cls, BaseException)):
                raise TypeError('%s() arg 1 must be an exception type or tuple of exception types'
                                % name)
        if not args:
            self.msg = kwargs.pop('msg', None)
            if kwargs:
                raise TypeError('%r is an invalid keyword argument for this function'
                                % next(iter(kwargs)))
            return self
        func, args = args[0], args[1:]
        self.obj_name = getattr(func, '__name__', None) or str(func)
        with self:
            func(*args, **kwargs)

    def __enter__(self):
        return self

    def _fail(self, standard):
        raise self.case.failureException(self.case._formatMessage(self.msg, standard))

    def __exit__(self, kind, value, tb):
        if kind is None:
            name = getattr(self.expected, '__name__', None) or str(self.expected)
            if self.obj_name:
                self._fail('%s not raised by %s' % (name, self.obj_name))
            self._fail('%s not raised' % name)
        if not issubclass(kind, self.expected):
            return False
        self.exception = value
        if self.expected_regex is not None:
            pattern = re.compile(self.expected_regex)
            if not pattern.search(str(value)):
                self._fail('"%s" does not match "%s"' % (pattern.pattern, str(value)))
        return True


class _LogsContext:
    def __init__(self, case, logger, level, absent):
        import logging
        self.case = case
        self.name = logger
        if isinstance(level, str):
            level = logging.getLevelName(level)
        self.level = level or logging.INFO
        self.absent = absent

    def __enter__(self):
        import logging
        logger = self.name
        if not isinstance(logger, logging.Logger):
            logger = logging.getLogger(logger)
        self.logger = logger
        watcher = self

        class Capture(logging.Handler):
            def emit(self, record):
                watcher.records.append(record)
                watcher.output.append(self.format(record))

        self.records = []
        self.output = []
        handler = Capture()
        handler.setFormatter(logging.Formatter('%(levelname)s:%(name)s:%(message)s'))
        handler.setLevel(self.level)
        self.saved = (logger.handlers, logger.level, logger.propagate)
        logger.handlers = [handler]
        logger.setLevel(self.level)
        logger.propagate = False
        return None if self.absent else self

    def __exit__(self, kind, value, tb):
        import logging
        self.logger.handlers, level, self.logger.propagate = self.saved
        self.logger.setLevel(level)
        if kind is not None:
            return False
        if self.absent:
            if self.records:
                self.case.fail('Unexpected logs found: %r' % self.output)
        elif not self.records:
            self.case.fail('no logs of level %s or higher triggered on %s'
                           % (logging.getLevelName(self.level), self.logger.name))


class _SubTest:
    def __init__(self, case, message, params):
        self.test_case = case
        self.message = message
        self.params = params
        self.failureException = case.failureException

    def _description(self):
        parts = []
        if self.message is not _NOTHING:
            parts.append('[%s]' % (self.message,))
        if self.params:
            parts.append('(%s)' % ', '.join('%s=%r' % (k, v) for k, v in self.params.items()))
        return ' '.join(parts) or '(<subtest>)'

    def id(self):
        return '%s %s' % (self.test_case.id(), self._description())

    def shortDescription(self):
        return self.test_case.shortDescription()

    def __str__(self):
        return '%s %s' % (self.test_case, self._description())


class _SubTestContext:
    def __init__(self, case, sub):
        self.case = case
        self.sub = sub

    def __enter__(self):
        case = self.case
        self.parent = case._subtest
        case._subtest = self.sub
        return self.sub

    def __exit__(self, kind, value, tb):
        case = self.case
        case._subtest = self.parent
        result = case._result
        if result is None or kind is KeyboardInterrupt:
            return False
        if kind is None:
            result.addSubTest(case, self.sub, None)
            return False
        case._sub_failed = True
        if issubclass(kind, SkipTest):
            result.addSkip(self.sub, str(value))
        else:
            result.addSubTest(case, self.sub, (kind, value, tb))
        if result.shouldStop:
            raise _ShouldStop
        return True


class TestCase:
    failureException = AssertionError
    longMessage = True
    maxDiff = 80 * 8

    def __init_subclass__(cls, **kwargs):
        _case_classes.append(cls)

    def __init__(self, methodName='runTest'):
        self._testMethodName = methodName
        if methodName != 'runTest' and not hasattr(self, methodName):
            raise ValueError('no such test method in %s: %s' % (type(self), methodName))
        method = getattr(self, methodName, None)
        self._testMethodDoc = getattr(method, '__doc__', None)
        self._cleanups = []
        self._subtest = None
        self._result = None
        self._sub_failed = False
        self._equality = {dict: self.assertDictEqual, list: self.assertListEqual,
                          tuple: self.assertTupleEqual, set: self.assertSetEqual,
                          frozenset: self.assertSetEqual, str: self.assertMultiLineEqual}

    def addTypeEqualityFunc(self, typeobj, function):
        self._equality[typeobj] = function

    def setUp(self):
        pass

    def tearDown(self):
        pass

    @classmethod
    def setUpClass(cls):
        pass

    @classmethod
    def tearDownClass(cls):
        pass

    def addCleanup(*args, **kwargs):
        self, function = args[0], args[1]
        self._cleanups.append((function, args[2:], kwargs))

    @classmethod
    def addClassCleanup(*args, **kwargs):
        cls, function = args[0], args[1]
        if '_class_cleanups' not in cls.__dict__:
            cls._class_cleanups = []
        cls._class_cleanups.append((function, args[2:], kwargs))

    def enterContext(self, manager):
        result = manager.__enter__()
        self.addCleanup(manager.__exit__, None, None, None)
        return result

    def countTestCases(self):
        return 1

    def defaultTestResult(self):
        return TestResult()

    def shortDescription(self):
        doc = self._testMethodDoc
        return doc.strip().split('\n')[0].strip() if doc else None

    def id(self):
        return '%s.%s' % (_strclass(type(self)), self._testMethodName)

    def __eq__(self, other):
        if type(self) is not type(other):
            return NotImplemented
        return self._testMethodName == other._testMethodName

    def __hash__(self):
        return hash((type(self), self._testMethodName))

    def __str__(self):
        return '%s (%s.%s)' % (self._testMethodName, _strclass(type(self)), self._testMethodName)

    def __repr__(self):
        return '<%s testMethod=%s>' % (_strclass(type(self)), self._testMethodName)

    def skipTest(self, reason):
        raise SkipTest(reason)

    def subTest(self, msg=_NOTHING, **params):
        if self._subtest is not None:
            for key, value in self._subtest.params.items():
                params.setdefault(key, value)
        return _SubTestContext(self, _SubTest(self, msg, params))

    def _guard(self, function, result, expecting=None):
        try:
            function()
        except KeyboardInterrupt:
            raise
        except _ShouldStop:
            pass
        except SkipTest as error:
            result.addSkip(self, str(error))
        except BaseException:
            info = sys.exc_info()
            if expecting is not None:
                expecting.append(info)
            elif issubclass(info[0], self.failureException):
                result.addFailure(self, info)
            else:
                result.addError(self, info)
        else:
            return True
        return False

    def _call_setup(self):
        self.setUp()

    def _call_method(self, method):
        method()

    def _call_teardown(self):
        self.tearDown()

    def _call_cleanup(self, function, args, kwargs):
        function(*args, **kwargs)

    def run(self, result=None):
        if result is None:
            result = self.defaultTestResult()
        result.startTest(self)
        method = getattr(self, self._testMethodName)
        for item in (type(self), method):
            if getattr(item, '__unittest_skip__', False):
                result.addSkip(self, getattr(item, '__unittest_skip_why__', ''))
                result.stopTest(self)
                return result
        expecting = (getattr(method, '__unittest_expecting_failure__', False)
                     or getattr(type(self), '__unittest_expecting_failure__', False))
        expected = [] if expecting else None
        self._result = result
        self._sub_failed = False
        ok = False
        if self._guard(self._call_setup, result):
            ok = self._guard(lambda: self._call_method(method), result, expected)
            ok = self._guard(self._call_teardown, result) and ok
        ok = self.doCleanups() and ok
        if expected:
            result.addExpectedFailure(self, expected[0])
        elif ok and not self._sub_failed:
            if expecting:
                result.addUnexpectedSuccess(self)
            else:
                result.addSuccess(self)
        self._result = None
        result.stopTest(self)
        return result

    def doCleanups(self):
        ok = True
        result = self._result or self.defaultTestResult()
        while self._cleanups:
            function, args, kwargs = self._cleanups.pop()
            ok = self._guard(lambda: self._call_cleanup(function, args, kwargs), result) and ok
        return ok

    def __call__(self, *args, **kwargs):
        return self.run(*args, **kwargs)

    def debug(self):
        self.setUp()
        getattr(self, self._testMethodName)()
        self.tearDown()
        while self._cleanups:
            function, args, kwargs = self._cleanups.pop()
            function(*args, **kwargs)

    def _formatMessage(self, msg, standard):
        if not self.longMessage:
            return msg or standard
        if msg is None:
            return standard
        return '%s : %s' % (standard, msg)

    def _fail_with(self, msg, standard):
        raise self.failureException(self._formatMessage(msg, standard))

    def fail(self, msg=None):
        raise self.failureException(msg)

    def assertFalse(self, expr, msg=None):
        if expr:
            self._fail_with(msg, '%s is not false' % _safe_repr(expr))

    def assertTrue(self, expr, msg=None):
        if not expr:
            self._fail_with(msg, '%s is not true' % _safe_repr(expr))

    def assertEqual(self, first, second, msg=None):
        if type(first) is type(second):
            special = self._equality.get(type(first))
            if special is not None:
                special(first, second, msg=msg)
                return
        if not first == second:
            self._fail_with(msg, '%s != %s' % _pair_reprs(first, second))

    def assertNotEqual(self, first, second, msg=None):
        if not first != second:
            self._fail_with(msg, '%s == %s' % (_safe_repr(first), _safe_repr(second)))

    def assertAlmostEqual(self, first, second, places=None, msg=None, delta=None):
        if first == second:
            return
        if delta is not None and places is not None:
            raise TypeError('specify delta or places not both')
        diff = abs(first - second)
        if delta is not None:
            if diff <= delta:
                return
            standard = '%s != %s within %s delta (%s difference)' % (
                _safe_repr(first), _safe_repr(second), _safe_repr(delta), _safe_repr(diff))
        else:
            if places is None:
                places = 7
            if round(diff, places) == 0:
                return
            standard = '%s != %s within %r places (%s difference)' % (
                _safe_repr(first), _safe_repr(second), places, _safe_repr(diff))
        self._fail_with(msg, standard)

    def assertNotAlmostEqual(self, first, second, places=None, msg=None, delta=None):
        if delta is not None and places is not None:
            raise TypeError('specify delta or places not both')
        diff = abs(first - second)
        if delta is not None:
            if not first == second and diff > delta:
                return
            standard = '%s == %s within %s delta (%s difference)' % (
                _safe_repr(first), _safe_repr(second), _safe_repr(delta), _safe_repr(diff))
        else:
            if places is None:
                places = 7
            if not first == second and round(diff, places) != 0:
                return
            standard = '%s == %s within %r places' % (_safe_repr(first), _safe_repr(second), places)
        self._fail_with(msg, standard)

    def _with_diff(self, standard, diff):
        if self.maxDiff is None or len(diff) <= self.maxDiff:
            return standard + diff
        return standard + ('\nDiff is %s characters long. Set self.maxDiff to None to see it.'
                           % len(diff))

    def assertSequenceEqual(self, seq1, seq2, msg=None, seq_type=None):
        if seq_type is not None:
            name = seq_type.__name__
            for label, seq in (('First', seq1), ('Second', seq2)):
                if not isinstance(seq, seq_type):
                    raise self.failureException('%s sequence is not a %s: %s'
                                                % (label, name, _safe_repr(seq)))
        else:
            name = 'sequence'
        differing = None
        sizes = []
        for label, seq in (('First', seq1), ('Second', seq2)):
            try:
                sizes.append(len(seq))
            except (TypeError, NotImplementedError):
                differing = '%s %s has no length.    Non-sequence?' % (label, name)
                break
        if differing is None:
            if seq1 == seq2:
                return
            differing = '%ss differ: %s != %s\n' % (
                (name.capitalize(),) + _pair_reprs(seq1, seq2))
            size1, size2 = sizes
            for index in range(min(size1, size2)):
                try:
                    item1 = seq1[index]
                except (TypeError, IndexError, NotImplementedError):
                    differing += '\nUnable to index element %d of first %s\n' % (index, name)
                    break
                try:
                    item2 = seq2[index]
                except (TypeError, IndexError, NotImplementedError):
                    differing += '\nUnable to index element %d of second %s\n' % (index, name)
                    break
                if item1 != item2:
                    differing += '\nFirst differing element %d:\n%s\n%s\n' % (
                        (index,) + _pair_reprs(item1, item2))
                    break
            else:
                if size1 == size2 and seq_type is None and type(seq1) != type(seq2):
                    return
            if size1 != size2:
                label, longer, common = (('First', seq1, size2) if size1 > size2
                                         else ('Second', seq2, size1))
                differing += '\n%s %s contains %d additional elements.\n' % (
                    label, name, abs(size1 - size2))
                try:
                    differing += 'First extra element %d:\n%s\n' % (common,
                                                                    _safe_repr(longer[common]))
                except (TypeError, IndexError, NotImplementedError):
                    differing += 'Unable to index element %d of %s %s\n' % (common, label.lower(),
                                                                            name)
        self.fail(self._formatMessage(msg, self._with_diff(differing, _ndiff_of(seq1, seq2))))

    def assertListEqual(self, list1, list2, msg=None):
        self.assertSequenceEqual(list1, list2, msg, seq_type=list)

    def assertTupleEqual(self, tuple1, tuple2, msg=None):
        self.assertSequenceEqual(tuple1, tuple2, msg, seq_type=tuple)

    def assertSetEqual(self, set1, set2, msg=None):
        differences = []
        for label, a, b in (('first', set1, set2), ('second', set2, set1)):
            try:
                differences.append(a.difference(b))
            except TypeError as error:
                self.fail('invalid type when attempting set difference: %s' % error)
            except AttributeError as error:
                self.fail('%s argument does not support set difference: %s' % (label, error))
        if not (differences[0] or differences[1]):
            return
        lines = []
        for title, items in zip(('Items in the first set but not the second:',
                                 'Items in the second set but not the first:'), differences):
            if items:
                lines.append(title)
                lines.extend(repr(item) for item in items)
        self.fail(self._formatMessage(msg, '\n'.join(lines)))

    def assertDictEqual(self, d1, d2, msg=None):
        self.assertIsInstance(d1, dict, 'First argument is not a dictionary')
        self.assertIsInstance(d2, dict, 'Second argument is not a dictionary')
        if d1 != d2:
            standard = '%s != %s' % _pair_reprs(d1, d2)
            self.fail(self._formatMessage(msg, self._with_diff(standard, _ndiff_of(d1, d2))))

    def assertMultiLineEqual(self, first, second, msg=None):
        self.assertIsInstance(first, str, 'First argument is not a string')
        self.assertIsInstance(second, str, 'Second argument is not a string')
        if first == second:
            return
        if len(first) > 65536 or len(second) > 65536:
            self._fail_with(msg, '%s != %s' % _pair_reprs(first, second))
        text1, text2 = first, second
        if first and second:
            if first[-1] != '\n' or second[-1] != '\n':
                text1 += '\n'
                text2 += '\n'
        elif second and second[-1] != '\n':
            text2 += '\n'
        elif first and first[-1] != '\n':
            text1 += '\n'
        lines1 = text1.splitlines(keepends=True)
        lines2 = text2.splitlines(keepends=True)
        import difflib
        standard = '%s != %s' % _pair_reprs(first, second)
        diff = '\n' + ''.join(difflib.ndiff(lines1, lines2))
        self.fail(self._formatMessage(msg, self._with_diff(standard, diff)))

    def assertCountEqual(self, first, second, msg=None):
        first, second = list(first), list(second)
        try:
            counts = {}
            for item in first:
                counts[item] = counts.get(item, 0) + 1
            other = {}
            for item in second:
                other[item] = other.get(item, 0) + 1
            if counts == other:
                return
            differences = [(n, other.get(item, 0), item) for item, n in counts.items()
                           if n != other.get(item, 0)]
            differences += [(0, n, item) for item, n in other.items() if item not in counts]
        except TypeError:
            items = []
            for item in first + second:
                if item not in items:
                    items.append(item)
            differences = [(first.count(item), second.count(item), item) for item in items
                           if first.count(item) != second.count(item)]
        if differences:
            lines = '\n'.join('First has %d, Second has %d:  %r' % d for d in differences)
            standard = self._with_diff('Element counts were not equal:\n', lines)
            self.fail(self._formatMessage(msg, standard))

    def assertIn(self, member, container, msg=None):
        if member not in container:
            self._fail_with(msg, '%s not found in %s' % (_safe_repr(member), _safe_repr(container)))

    def assertNotIn(self, member, container, msg=None):
        if member in container:
            self._fail_with(msg, '%s unexpectedly found in %s'
                            % (_safe_repr(member), _safe_repr(container)))

    def assertIs(self, expr1, expr2, msg=None):
        if expr1 is not expr2:
            self._fail_with(msg, '%s is not %s' % (_safe_repr(expr1), _safe_repr(expr2)))

    def assertIsNot(self, expr1, expr2, msg=None):
        if expr1 is expr2:
            self._fail_with(msg, 'unexpectedly identical: %s' % _safe_repr(expr1))

    def assertIsNone(self, obj, msg=None):
        if obj is not None:
            self._fail_with(msg, '%s is not None' % _safe_repr(obj))

    def assertIsNotNone(self, obj, msg=None):
        if obj is None:
            self._fail_with(msg, 'unexpectedly None')

    def assertIsInstance(self, obj, cls, msg=None):
        if not isinstance(obj, cls):
            self._fail_with(msg, '%s is not an instance of %r' % (_safe_repr(obj), cls))

    def assertNotIsInstance(self, obj, cls, msg=None):
        if isinstance(obj, cls):
            self._fail_with(msg, '%s is an instance of %r' % (_safe_repr(obj), cls))

    def assertGreater(self, a, b, msg=None):
        if not a > b:
            self._fail_with(msg, '%s not greater than %s' % (_safe_repr(a), _safe_repr(b)))

    def assertGreaterEqual(self, a, b, msg=None):
        if not a >= b:
            self._fail_with(msg, '%s not greater than or equal to %s'
                            % (_safe_repr(a), _safe_repr(b)))

    def assertLess(self, a, b, msg=None):
        if not a < b:
            self._fail_with(msg, '%s not less than %s' % (_safe_repr(a), _safe_repr(b)))

    def assertLessEqual(self, a, b, msg=None):
        if not a <= b:
            self._fail_with(msg, '%s not less than or equal to %s'
                            % (_safe_repr(a), _safe_repr(b)))

    def assertRegex(self, text, expected_regex, msg=None):
        if isinstance(expected_regex, (str, bytes)):
            assert expected_regex, 'expected_regex must not be empty.'
            expected_regex = re.compile(expected_regex)
        if not expected_regex.search(text):
            standard = "Regex didn't match: %r not found in %r" % (expected_regex.pattern, text)
            raise self.failureException(self._formatMessage(msg, standard))

    def assertNotRegex(self, text, unexpected_regex, msg=None):
        if isinstance(unexpected_regex, (str, bytes)):
            unexpected_regex = re.compile(unexpected_regex)
        match = unexpected_regex.search(text)
        if match:
            standard = 'Regex matched: %r matches %r in %r' % (
                text[match.start():match.end()], unexpected_regex.pattern, text)
            raise self.failureException(self._formatMessage(msg, standard))

    def assertRaises(self, expected_exception, *args, **kwargs):
        context = _RaisesContext(expected_exception, self)
        return context.handle('assertRaises', args, kwargs)

    def assertRaisesRegex(self, expected_exception, expected_regex, *args, **kwargs):
        context = _RaisesContext(expected_exception, self, expected_regex)
        return context.handle('assertRaisesRegex', args, kwargs)

    def assertLogs(self, logger=None, level=None):
        return _LogsContext(self, logger, level, False)

    def assertNoLogs(self, logger=None, level=None):
        return _LogsContext(self, logger, level, True)


class FunctionTestCase(TestCase):
    def __init__(self, testFunc, setUp=None, tearDown=None, description=None):
        super().__init__()
        self._function = testFunc
        self._before = setUp
        self._after = tearDown
        self._text = description

    def setUp(self):
        if self._before is not None:
            self._before()

    def tearDown(self):
        if self._after is not None:
            self._after()

    def runTest(self):
        self._function()

    def id(self):
        return self._function.__name__

    def shortDescription(self):
        if self._text is not None:
            return self._text
        doc = self._function.__doc__
        return doc and doc.split('\n')[0].strip() or None

    def __str__(self):
        return '%s (%s)' % (_strclass(type(self)), self._function.__name__)


class IsolatedAsyncioTestCase(TestCase):
    async def asyncSetUp(self):
        pass

    async def asyncTearDown(self):
        pass

    def addAsyncCleanup(self, function, /, *args, **kwargs):
        self.addCleanup(function, *args, **kwargs)

    def _complete(self, value):
        if hasattr(value, '__await__') or hasattr(value, 'send'):
            return self._runner.run(value)
        return value

    def _call_setup(self):
        import asyncio
        self._runner = asyncio.Runner()
        self.setUp()
        self._runner.run(self.asyncSetUp())

    def _call_method(self, method):
        self._complete(method())

    def _call_teardown(self):
        self._runner.run(self.asyncTearDown())
        self.tearDown()

    def _call_cleanup(self, function, args, kwargs):
        self._complete(function(*args, **kwargs))

    def run(self, result=None):
        self._runner = None
        try:
            return super().run(result)
        finally:
            if self._runner is not None:
                self._runner.close()


class _ErrorHolder:
    failureException = None

    def __init__(self, description):
        self.description = description

    def id(self):
        return self.description

    def shortDescription(self):
        return None

    def __str__(self):
        return self.description


class TestSuite:
    def __init__(self, tests=()):
        self._tests = []
        self.addTests(tests)

    def __repr__(self):
        return '<%s tests=%s>' % (_strclass(type(self)), list(self))

    def __iter__(self):
        return iter(self._tests)

    def __eq__(self, other):
        if not isinstance(other, TestSuite):
            return NotImplemented
        return list(self) == list(other)

    def addTest(self, test):
        if not callable(test):
            raise TypeError('%r is not callable' % (test,))
        self._tests.append(test)

    def addTests(self, tests):
        if isinstance(tests, str):
            raise TypeError('tests must be an iterable of tests, not a string')
        for test in tests:
            self.addTest(test)

    def countTestCases(self):
        return sum(test.countTestCases() for test in self)

    def _flatten(self):
        for test in self._tests:
            if isinstance(test, TestSuite):
                yield from test._flatten()
            else:
                yield test

    def run(self, result):
        current = None
        broken = False
        for test in self._flatten():
            if result.shouldStop:
                break
            cls = type(test)
            if cls is not current:
                if current is not None and not broken:
                    self._leave(current, result)
                current = cls
                broken = not self._enter(cls, result)
            if not broken:
                test(result)
        if current is not None and not broken:
            self._leave(current, result)
        return result

    def __call__(self, result):
        return self.run(result)

    def _fixture(self, function, result, description):
        try:
            function()
        except KeyboardInterrupt:
            raise
        except SkipTest as error:
            result.addSkip(_ErrorHolder(description), str(error))
        except Exception:
            result.addError(_ErrorHolder(description), sys.exc_info())
        else:
            return True
        return False

    def _enter(self, cls, result):
        if getattr(cls, '__unittest_skip__', False):
            return True
        ok = self._fixture(cls.setUpClass, result, 'setUpClass (%s)' % _strclass(cls))
        if not ok:
            self._class_cleanups(cls, result)
        return ok

    def _leave(self, cls, result):
        if getattr(cls, '__unittest_skip__', False):
            return
        self._fixture(cls.tearDownClass, result, 'tearDownClass (%s)' % _strclass(cls))
        self._class_cleanups(cls, result)

    def _class_cleanups(self, cls, result):
        pending = cls.__dict__.get('_class_cleanups')
        while pending:
            function, args, kwargs = pending.pop()
            self._fixture(lambda: function(*args, **kwargs), result,
                          'tearDownClass (%s)' % _strclass(cls))


class TestLoader:
    testMethodPrefix = 'test'
    suiteClass = TestSuite
    testNamePatterns = None

    def getTestCaseNames(self, testCaseClass):
        names = []
        for name in dir(testCaseClass):
            if name.startswith(self.testMethodPrefix) and callable(getattr(testCaseClass, name)):
                if self.testNamePatterns:
                    from fnmatch import fnmatchcase
                    full = '%s.%s' % (_strclass(testCaseClass), name)
                    if not any(fnmatchcase(full, p) for p in self.testNamePatterns):
                        continue
                names.append(name)
        names.sort()
        return names

    def loadTestsFromTestCase(self, testCaseClass):
        names = self.getTestCaseNames(testCaseClass)
        if not names and hasattr(testCaseClass, 'runTest'):
            names = ['runTest']
        return self.suiteClass([testCaseClass(name) for name in names])

    def _classes_of(self, module):
        found = []
        for name in dir(module):
            value = getattr(module, name)
            if (isinstance(value, type) and issubclass(value, TestCase)
                    and value not in (TestCase, FunctionTestCase, IsolatedAsyncioTestCase)):
                found.append(value)
        return found

    def loadTestsFromModule(self, module, pattern=None):
        return self.suiteClass([self.loadTestsFromTestCase(c) for c in self._classes_of(module)])

    def loadTestsFromName(self, name, module=None):
        parts = name.split('.')
        if module is None:
            module = sys.modules[parts.pop(0)]
        elif len(parts) > 1 and parts[0] == getattr(module, '__name__', None):
            parts.pop(0)
        target = module
        parent = None
        for part in parts:
            parent = target
            try:
                target = getattr(target, part)
            except AttributeError as error:
                return self.suiteClass([_Failed(part, error)])
        if isinstance(target, type) and issubclass(target, TestCase):
            return self.loadTestsFromTestCase(target)
        if isinstance(target, TestSuite):
            return target
        if isinstance(parent, type) and issubclass(parent, TestCase):
            return self.suiteClass([parent(parts[-1])])
        if callable(target):
            made = target()
            return made if isinstance(made, TestSuite) else self.suiteClass([made])
        raise TypeError("don't know how to make test from: %s" % target)

    def loadTestsFromNames(self, names, module=None):
        return self.suiteClass([self.loadTestsFromName(name, module) for name in names])


class _Failed(TestCase):
    def __init__(self, name, error):
        self._error = error
        self._name = name
        super().__init__()

    def runTest(self):
        raise self._error

    def __str__(self):
        return '%s (unittest.loader._FailedTest.%s)' % (self._name, self._name)


if _Failed in _case_classes:
    _case_classes.remove(_Failed)
if IsolatedAsyncioTestCase in _case_classes:
    _case_classes.remove(IsolatedAsyncioTestCase)
if FunctionTestCase in _case_classes:
    _case_classes.remove(FunctionTestCase)

defaultTestLoader = TestLoader()


class TestResult:
    def __init__(self, stream=None, descriptions=None, verbosity=None):
        self.failures = []
        self.errors = []
        self.skipped = []
        self.expectedFailures = []
        self.unexpectedSuccesses = []
        self.testsRun = 0
        self.shouldStop = False
        self.failfast = False
        self.buffer = False

    def __repr__(self):
        return '<%s run=%i errors=%i failures=%i>' % (_strclass(type(self)), self.testsRun,
                                                      len(self.errors), len(self.failures))

    def startTest(self, test):
        self.testsRun += 1

    def stopTest(self, test):
        pass

    def startTestRun(self):
        pass

    def stopTestRun(self):
        pass

    def stop(self):
        self.shouldStop = True

    def wasSuccessful(self):
        return not (self.failures or self.errors or self.unexpectedSuccesses)

    def _format_error(self, info, test):
        kind, value, tb = info
        import traceback
        try:
            own = TestCase.run.__code__.co_filename
        except AttributeError:
            own = None
        lines = traceback.format_exception(kind, value, tb)
        if own:
            marker = 'File "%s"' % own
            lines = [line for line in lines if marker not in line.split('\n')[0]]
        return ''.join(lines)

    def _record(self, bucket, test, info):
        if self.failfast:
            self.stop()
        bucket.append((test, self._format_error(info, test)))

    def addSuccess(self, test):
        pass

    def addError(self, test, err):
        self._record(self.errors, test, err)

    def addFailure(self, test, err):
        self._record(self.failures, test, err)

    def addSubTest(self, test, subtest, err):
        if err is not None:
            if issubclass(err[0], test.failureException):
                self._record(self.failures, subtest, err)
            else:
                self._record(self.errors, subtest, err)

    def addSkip(self, test, reason):
        self.skipped.append((test, reason))

    def addExpectedFailure(self, test, err):
        self.expectedFailures.append((test, self._format_error(err, test)))

    def addUnexpectedSuccess(self, test):
        if self.failfast:
            self.stop()
        self.unexpectedSuccesses.append(test)


class TextTestResult(TestResult):
    __module__ = 'unittest.runner'

    separator1 = '=' * 70
    separator2 = '-' * 70

    def __init__(self, stream, descriptions, verbosity):
        super().__init__()
        self.stream = stream
        self.descriptions = descriptions
        self.showAll = verbosity > 1
        self.dots = verbosity == 1
        self._newline = True

    def _write(self, text):
        self.stream.write(text)
        flush = getattr(self.stream, 'flush', None)
        if flush is not None:
            flush()

    def getDescription(self, test):
        doc = test.shortDescription()
        if self.descriptions and doc:
            return '\n'.join((str(test), doc))
        return str(test)

    def startTest(self, test):
        super().startTest(test)
        if self.showAll:
            self._write(self.getDescription(test) + ' ... ')
            self._newline = False

    def _report(self, test, word, letter):
        if self.showAll:
            if isinstance(test, _SubTest):
                if not self._newline:
                    self._write('\n')
                self._write('  ' + self.getDescription(test) + ' ... ')
            elif self._newline:
                self._write(self.getDescription(test) + ' ... ')
            self._write(word + '\n')
            self._newline = True
        elif self.dots:
            self._write(letter)

    def addSuccess(self, test):
        super().addSuccess(test)
        self._report(test, 'ok', '.')

    def addError(self, test, err):
        super().addError(test, err)
        self._report(test, 'ERROR', 'E')

    def addFailure(self, test, err):
        super().addFailure(test, err)
        self._report(test, 'FAIL', 'F')

    def addSubTest(self, test, subtest, err):
        super().addSubTest(test, subtest, err)
        if err is not None:
            if issubclass(err[0], subtest.failureException):
                self._report(subtest, 'FAIL', 'F')
            else:
                self._report(subtest, 'ERROR', 'E')

    def addSkip(self, test, reason):
        super().addSkip(test, reason)
        self._report(test, 'skipped %r' % reason, 's')

    def addExpectedFailure(self, test, err):
        super().addExpectedFailure(test, err)
        self._report(test, 'expected failure', 'x')

    def addUnexpectedSuccess(self, test):
        super().addUnexpectedSuccess(test)
        self._report(test, 'unexpected success', 'u')

    def printErrors(self):
        if self.dots or self.showAll:
            self._write('\n')
        for flavour, items in (('ERROR', self.errors), ('FAIL', self.failures)):
            for test, text in items:
                self._write('%s\n%s: %s\n%s\n%s\n' % (self.separator1, flavour,
                                                      self.getDescription(test),
                                                      self.separator2, text))
        if self.unexpectedSuccesses:
            self._write(self.separator1 + '\n')
            for test in self.unexpectedSuccesses:
                self._write('UNEXPECTED SUCCESS: %s\n' % self.getDescription(test))


class TextTestRunner:
    resultclass = TextTestResult

    def __init__(self, stream=None, descriptions=True, verbosity=1, failfast=False,
                 buffer=False, resultclass=None, warnings=None, *, tb_locals=False,
                 durations=None):
        self.stream = sys.stderr if stream is None else stream
        self.descriptions = descriptions
        self.verbosity = verbosity
        self.failfast = failfast
        if resultclass is not None:
            self.resultclass = resultclass

    def run(self, test):
        result = self.resultclass(self.stream, self.descriptions, self.verbosity)
        result.failfast = self.failfast
        clock = getattr(time, 'perf_counter', time.time)
        start = clock()
        result.startTestRun()
        try:
            test(result)
        finally:
            result.stopTestRun()
        elapsed = clock() - start
        result.printErrors()
        run = result.testsRun
        write = self.stream.write
        write(result.separator2 + '\n')
        write('Ran %d test%s in %.3fs\n\n' % (run, '' if run == 1 else 's', elapsed))
        infos = []
        if not result.wasSuccessful():
            word = 'FAILED'
            if result.failures:
                infos.append('failures=%d' % len(result.failures))
            if result.errors:
                infos.append('errors=%d' % len(result.errors))
        elif run == 0 and not result.skipped:
            word = 'NO TESTS RAN'
        else:
            word = 'OK'
        if result.skipped:
            infos.append('skipped=%d' % len(result.skipped))
        if result.expectedFailures:
            infos.append('expected failures=%d' % len(result.expectedFailures))
        if result.unexpectedSuccesses:
            infos.append('unexpected successes=%d' % len(result.unexpectedSuccesses))
        write(word + (' (%s)' % ', '.join(infos) if infos else '') + '\n')
        flush = getattr(self.stream, 'flush', None)
        if flush is not None:
            flush()
        return result


class main:
    def __init__(self, module='__main__', defaultTest=None, argv=None, testRunner=None,
                 testLoader=None, exit=True, verbosity=1, failfast=None, catchbreak=None,
                 buffer=None, warnings=None, *, tb_locals=False, durations=None):
        loader = testLoader or defaultTestLoader
        names = []
        patterns = []
        arguments = list(argv if argv is not None else getattr(sys, 'argv', []))[1:]
        while arguments:
            arg = arguments.pop(0)
            if arg in ('-v', '--verbose'):
                verbosity = 2
            elif arg in ('-q', '--quiet'):
                verbosity = 0
            elif arg in ('-f', '--failfast'):
                failfast = True
            elif arg == '-k' and arguments:
                pattern = arguments.pop(0)
                patterns.append(pattern if '*' in pattern else '*%s*' % pattern)
            elif not arg.startswith('-'):
                names.append(arg)
        classes = None
        if isinstance(module, type):
            classes = [module]
            if isinstance(defaultTest, type):
                classes.append(defaultTest)
                defaultTest = None
            module = None
        elif isinstance(module, (list, tuple)):
            classes, module = list(module), None
        elif isinstance(module, str):
            module = getattr(sys, 'modules', {}).get(module)
        if not names and defaultTest is not None:
            names = [defaultTest] if isinstance(defaultTest, str) else list(defaultTest)
        if classes is None:
            classes = loader._classes_of(module) if module is not None else []
            if not classes:
                classes = sorted((c for c in _case_classes if c.__module__ == '__main__'),
                                 key=lambda c: c.__name__)
        previous = loader.testNamePatterns
        loader.testNamePatterns = patterns or None
        try:
            if names:
                by_name = {c.__name__: c for c in classes}
                suites = []
                for name in names:
                    if name.startswith('__main__.'):
                        name = name[9:]
                    first, dot, rest = name.partition('.')
                    if first in by_name:
                        cls = by_name[first]
                        suites.append(loader.suiteClass([cls(rest)]) if rest
                                      else loader.loadTestsFromTestCase(cls))
                    else:
                        suites.append(loader.loadTestsFromName(name, module))
            else:
                suites = [loader.loadTestsFromTestCase(c) for c in classes]
        finally:
            loader.testNamePatterns = previous
        self.test = loader.suiteClass(suites)
        if testRunner is None:
            testRunner = TextTestRunner
        if isinstance(testRunner, type):
            testRunner = testRunner(verbosity=verbosity, failfast=bool(failfast))
        setup = getattr(module, 'setUpModule', None) if module is not None else None
        if setup is not None:
            setup()
        try:
            self.result = testRunner.run(self.test)
        finally:
            teardown = getattr(module, 'tearDownModule', None) if module is not None else None
            if teardown is not None:
                teardown()
        if exit:
            if self.result.testsRun == 0 and not self.result.skipped:
                sys.exit(5)
            sys.exit(not self.result.wasSuccessful())
