"""Executors that run each task at submit time (there are no real threads)."""
import builtins
import sys
from collections import namedtuple

FIRST_COMPLETED = 'FIRST_COMPLETED'
FIRST_EXCEPTION = 'FIRST_EXCEPTION'
ALL_COMPLETED = 'ALL_COMPLETED'

TimeoutError = builtins.TimeoutError


class Error(Exception):
    pass


class CancelledError(Error):
    pass


class InvalidStateError(Error):
    pass


class BrokenExecutor(RuntimeError):
    pass


class BrokenThreadPool(BrokenExecutor):
    pass


class BrokenProcessPool(BrokenExecutor):
    pass


def _deadlock(what):
    return RuntimeError(f'deadlock: {what} of a future that nothing will complete (tasks run inside submit())')


def _report(text, error):
    import traceback
    print(text, file=sys.stderr)
    traceback.print_exception(error, file=sys.stderr)


class Future:
    __class_getitem__ = classmethod(type(list[int]))

    def __init__(self):
        self._state = 'PENDING'
        self._result = None
        self._exception = None
        self._done_callbacks = []

    def _invoke_callbacks(self):
        for callback in self._done_callbacks:
            try:
                callback(self)
            except Exception as e:
                _report(f'exception calling callback for {self!r}', e)

    def __repr__(self):
        text = f'<{type(self).__name__} at {id(self):#x} state={self._state.split("_")[0].lower()}'
        if self._state == 'FINISHED':
            if self._exception is not None:
                text += f' raised {type(self._exception).__name__}'
            else:
                text += f' returned {type(self._result).__name__}'
        return text + '>'

    def cancel(self):
        if self._state in ('RUNNING', 'FINISHED'):
            return False
        if self._state != 'PENDING':
            return True
        self._state = 'CANCELLED'
        self._invoke_callbacks()
        return True

    def cancelled(self):
        return self._state in ('CANCELLED', 'CANCELLED_AND_NOTIFIED')

    def running(self):
        return self._state == 'RUNNING'

    def done(self):
        return self._state in ('CANCELLED', 'CANCELLED_AND_NOTIFIED', 'FINISHED')

    def add_done_callback(self, fn):
        if not self.done():
            self._done_callbacks.append(fn)
            return
        try:
            fn(self)
        except Exception as e:
            _report(f'exception calling callback for {self!r}', e)

    def _wait(self, timeout, what):
        if self.cancelled():
            raise CancelledError()
        if self._state != 'FINISHED':
            if timeout is None:
                raise _deadlock(what)
            raise TimeoutError()

    def result(self, timeout=None):
        self._wait(timeout, 'result()')
        if self._exception is not None:
            raise self._exception
        return self._result

    def exception(self, timeout=None):
        self._wait(timeout, 'exception()')
        return self._exception

    def set_running_or_notify_cancel(self):
        if self._state == 'CANCELLED':
            self._state = 'CANCELLED_AND_NOTIFIED'
            return False
        if self._state == 'PENDING':
            self._state = 'RUNNING'
            return True
        raise RuntimeError('Future in unexpected state')

    def _finish(self):
        self._state = 'FINISHED'
        self._invoke_callbacks()

    def set_result(self, result):
        if self.done():
            raise InvalidStateError(f'{self._state}: {self!r}')
        self._result = result
        self._finish()

    def set_exception(self, exception):
        if self.done():
            raise InvalidStateError(f'{self._state}: {self!r}')
        self._exception = exception
        self._finish()


class Executor:
    _closed = False

    def submit(self, fn, /, *args, **kwargs):
        raise NotImplementedError()

    def map(self, fn, *iterables, timeout=None, chunksize=1):
        fs = [self.submit(fn, *args) for args in zip(*iterables)]

        def result_iterator():
            fs.reverse()
            while fs:
                yield fs.pop().result(timeout)

        return result_iterator()

    def shutdown(self, wait=True, *, cancel_futures=False):
        self._closed = True

    def __enter__(self):
        return self

    def __exit__(self, exc_type, exc_val, exc_tb):
        self.shutdown(wait=True)
        return False


class _EagerExecutor(Executor):
    _broken = False
    _context = None

    def _setup(self, max_workers, initializer, initargs):
        if max_workers <= 0:
            raise ValueError('max_workers must be greater than 0')
        if initializer is not None and not callable(initializer):
            raise TypeError('initializer must be a callable')
        self._max_workers = max_workers
        self._initializer = initializer
        self._initargs = initargs

    def submit(self, fn, /, *args, **kwargs):
        if self._broken:
            raise self._broken_class('A thread initializer failed, the thread pool is not usable anymore')
        if self._closed:
            raise RuntimeError('cannot schedule new futures after shutdown')
        f = Future()
        # the worker has a context of its own, not the caller's
        contextvars = sys.modules.get('contextvars')
        if contextvars is None:
            enter = lambda f, *args, **kwargs: f(*args, **kwargs)
        else:
            if self._context is None:
                self._context = contextvars.Context()
            enter = self._context.run
        if self._initializer is not None:
            init, self._initializer = self._initializer, None
            try:
                enter(init, *self._initargs)
            except BaseException as e:
                _report('Exception in initializer:', e)
                self._broken = True
        if self._broken:
            f.set_exception(self._broken_class('A thread initializer failed, the thread pool is not usable anymore'))
            return f
        f.set_running_or_notify_cancel()
        try:
            result = enter(fn, *args, **kwargs)
        except BaseException as e:
            f.set_exception(e)
        else:
            f.set_result(result)
        return f


class ThreadPoolExecutor(_EagerExecutor):
    _broken_class = BrokenThreadPool

    def __init__(self, max_workers=None, thread_name_prefix='', initializer=None, initargs=()):
        self._thread_name_prefix = thread_name_prefix
        self._setup(5 if max_workers is None else max_workers, initializer, initargs)


class ProcessPoolExecutor(_EagerExecutor):
    _broken_class = BrokenProcessPool

    def __init__(self, max_workers=None, mp_context=None, initializer=None, initargs=(), *, max_tasks_per_child=None):
        self._setup(1 if max_workers is None else max_workers, initializer, initargs)


def as_completed(fs, timeout=None):
    fs = dict.fromkeys(fs)
    later = []
    for f in fs:
        if f.done():
            yield f
        else:
            later.append(f)
    left = len(later)
    for f in later:
        if f.done():
            left -= 1
            yield f
    if left:
        if timeout is None:
            raise _deadlock('as_completed()')
        raise TimeoutError(f'{left} (of {len(fs)}) futures unfinished')


DoneAndNotDoneFutures = namedtuple('DoneAndNotDoneFutures', 'done not_done')


def wait(fs, timeout=None, return_when=ALL_COMPLETED):
    fs = set(fs)
    done = {f for f in fs if f.done()}
    not_done = fs - done
    early = (return_when == FIRST_COMPLETED and done) or (return_when == FIRST_EXCEPTION and any(
        not f.cancelled() and f.exception() is not None for f in done))
    if not_done and not early and timeout is None:
        raise _deadlock('wait()')
    return DoneAndNotDoneFutures(done, not_done)
