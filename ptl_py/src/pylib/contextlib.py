"""Helpers for with statements."""

import sys
from abc import ABC, abstractmethod
from functools import wraps

__all__ = ['contextmanager', 'asynccontextmanager', 'closing', 'aclosing', 'suppress', 'nullcontext',
           'redirect_stdout', 'redirect_stderr', 'ContextDecorator', 'AsyncContextDecorator',
           'AbstractContextManager', 'AbstractAsyncContextManager', 'ExitStack', 'AsyncExitStack']


def _has_all(cls, names):
    return all([any([name in k.__dict__ and k.__dict__[name] is not None for k in cls.__mro__])
                for name in names])


class AbstractContextManager(ABC):
    __class_getitem__ = classmethod(type(list[int]))

    def __enter__(self):
        return self

    @abstractmethod
    def __exit__(self, exc_type, exc_value, traceback):
        return None

    @classmethod
    def __subclasshook__(cls, other):
        if cls is AbstractContextManager and _has_all(other, ('__enter__', '__exit__')):
            return True
        return NotImplemented


class AbstractAsyncContextManager(ABC):
    __class_getitem__ = classmethod(type(list[int]))

    async def __aenter__(self):
        return self

    @abstractmethod
    async def __aexit__(self, exc_type, exc_value, traceback):
        return None

    @classmethod
    def __subclasshook__(cls, other):
        if cls is AbstractAsyncContextManager and _has_all(other, ('__aenter__', '__aexit__')):
            return True
        return NotImplemented


class ContextDecorator:
    def _recreate_cm(self):
        return self

    def __call__(self, func):
        @wraps(func)
        def inner(*args, **kwds):
            with self._recreate_cm():
                return func(*args, **kwds)
        return inner


class AsyncContextDecorator:
    def _recreate_cm(self):
        return self

    def __call__(self, func):
        @wraps(func)
        async def inner(*args, **kwds):
            async with self._recreate_cm():
                return await func(*args, **kwds)
        return inner


class _GeneratorContextManager(ContextDecorator):
    def __init__(self, func, args, kwds):
        self.gen = func(*args, **kwds)
        self.func = func
        self.args = args
        self.kwds = kwds

    def _recreate_cm(self):
        return self.__class__(self.func, self.args, self.kwds)

    def __enter__(self):
        try:
            return next(self.gen)
        except StopIteration:
            raise RuntimeError("generator didn't yield") from None

    def __exit__(self, typ, value, traceback):
        if typ is None:
            try:
                next(self.gen)
            except StopIteration:
                return False
            try:
                raise RuntimeError("generator didn't stop")
            finally:
                self.gen.close()
        if value is None:
            value = typ()
        try:
            self.gen.throw(value)
        except StopIteration as exc:
            return exc is not value
        except RuntimeError as exc:
            if exc is value:
                return False
            if isinstance(value, StopIteration) and exc.__cause__ is value:
                return False
            raise
        except BaseException as exc:
            if exc is not value:
                raise
            return False
        try:
            raise RuntimeError("generator didn't stop after throw()")
        finally:
            self.gen.close()


class _AsyncGeneratorContextManager(AsyncContextDecorator):
    def __init__(self, func, args, kwds):
        self.gen = func(*args, **kwds)
        self.func = func
        self.args = args
        self.kwds = kwds

    def _recreate_cm(self):
        return self.__class__(self.func, self.args, self.kwds)

    async def __aenter__(self):
        try:
            return await self.gen.__anext__()
        except StopAsyncIteration:
            raise RuntimeError("generator didn't yield") from None

    async def __aexit__(self, typ, value, traceback):
        if typ is None:
            try:
                await self.gen.__anext__()
            except StopAsyncIteration:
                return False
            try:
                raise RuntimeError("generator didn't stop")
            finally:
                await self.gen.aclose()
        if value is None:
            value = typ()
        try:
            await self.gen.athrow(value)
        except StopAsyncIteration as exc:
            return exc is not value
        except RuntimeError as exc:
            if exc is value:
                return False
            if isinstance(value, (StopIteration, StopAsyncIteration)) and exc.__cause__ is value:
                return False
            raise
        except BaseException as exc:
            if exc is not value:
                raise
            return False
        try:
            raise RuntimeError("generator didn't stop after athrow()")
        finally:
            await self.gen.aclose()


def contextmanager(func):
    @wraps(func)
    def helper(*args, **kwds):
        return _GeneratorContextManager(func, args, kwds)
    return helper


def asynccontextmanager(func):
    @wraps(func)
    def helper(*args, **kwds):
        return _AsyncGeneratorContextManager(func, args, kwds)
    return helper


class closing:
    def __init__(self, thing):
        self.thing = thing

    def __enter__(self):
        return self.thing

    def __exit__(self, *exc_info):
        self.thing.close()


class aclosing:
    def __init__(self, thing):
        self.thing = thing

    async def __aenter__(self):
        return self.thing

    async def __aexit__(self, *exc_info):
        await self.thing.aclose()


class suppress:
    def __init__(self, *exceptions):
        self._exceptions = exceptions

    def __enter__(self):
        pass

    def __exit__(self, exctype, excinst, exctb):
        if exctype is None:
            return
        if issubclass(exctype, self._exceptions):
            return True
        split = getattr(excinst, 'split', None)
        if split is not None and hasattr(excinst, 'exceptions'):
            _, rest = split(self._exceptions)
            if rest is None:
                return True
            raise rest
        return False


class nullcontext:
    __class_getitem__ = classmethod(type(list[int]))

    def __init__(self, enter_result=None):
        self.enter_result = enter_result

    def __enter__(self):
        return self.enter_result

    def __exit__(self, *excinfo):
        pass

    async def __aenter__(self):
        return self.enter_result

    async def __aexit__(self, *excinfo):
        pass


class _RedirectStream:
    _stream = None

    def __init__(self, new_target):
        self._new_target = new_target
        self._old_targets = []

    def __enter__(self):
        self._old_targets.append(getattr(sys, self._stream))
        setattr(sys, self._stream, self._new_target)
        return self._new_target

    def __exit__(self, exctype, excinst, exctb):
        setattr(sys, self._stream, self._old_targets.pop())


class redirect_stdout(_RedirectStream):
    _stream = 'stdout'


class redirect_stderr(_RedirectStream):
    _stream = 'stderr'


def _protocol_error(cm, kind):
    cls = type(cm)
    return TypeError("'%s.%s' object does not support the %s protocol"
                     % (cls.__module__, cls.__qualname__, kind))


class _BaseExitStack:
    def __init__(self):
        self._callbacks = []

    def pop_all(self):
        new_stack = type(self)()
        new_stack._callbacks = self._callbacks
        self._callbacks = []
        return new_stack

    def push(self, exit):
        method = getattr(type(exit), '__exit__', None)
        if method is None:
            self._callbacks.append((False, exit))
        else:
            self._callbacks.append((False, lambda *details: method(exit, *details)))
        return exit

    def enter_context(self, cm):
        cls = type(cm)
        enter = getattr(cls, '__enter__', None)
        leave = getattr(cls, '__exit__', None)
        if enter is None or leave is None:
            raise _protocol_error(cm, 'context manager')
        result = enter(cm)
        self._callbacks.append((False, lambda *details: leave(cm, *details)))
        return result

    def callback(self, callback, /, *args, **kwds):
        def run(exc_type, exc, traceback):
            callback(*args, **kwds)
        self._callbacks.append((False, run))
        return callback


def _chain_context(new, old):
    """Make `old` the end of the context chain of `new`."""
    if old is None or new is old:
        return
    node = new
    for _ in range(100):
        context = node.__context__
        if context is None or context is old:
            break
        node = context
    try:
        node.__context__ = old
    except (AttributeError, TypeError):
        pass


class ExitStack(_BaseExitStack):
    def __enter__(self):
        return self

    def __exit__(self, *details):
        received = details[0] is not None
        suppressed = False
        pending = None
        while self._callbacks:
            _, callback = self._callbacks.pop()
            try:
                if callback(*details):
                    suppressed = True
                    pending = None
                    details = (None, None, None)
            except BaseException as new:
                _chain_context(new, details[1])
                pending = new
                details = (type(new), new, getattr(new, '__traceback__', None))
        if pending is not None:
            raise pending
        return received and suppressed

    def close(self):
        self.__exit__(None, None, None)


class AsyncExitStack(_BaseExitStack):
    async def enter_async_context(self, cm):
        cls = type(cm)
        enter = getattr(cls, '__aenter__', None)
        leave = getattr(cls, '__aexit__', None)
        if enter is None or leave is None:
            raise _protocol_error(cm, 'asynchronous context manager')
        result = await enter(cm)
        self._callbacks.append((True, lambda *details: leave(cm, *details)))
        return result

    def push_async_exit(self, exit):
        method = getattr(type(exit), '__aexit__', None)
        if method is None:
            self._callbacks.append((True, exit))
        else:
            self._callbacks.append((True, lambda *details: method(exit, *details)))
        return exit

    def push_async_callback(self, callback, /, *args, **kwds):
        async def run(exc_type, exc, traceback):
            await callback(*args, **kwds)
        self._callbacks.append((True, run))
        return callback

    async def __aenter__(self):
        return self

    async def __aexit__(self, *details):
        received = details[0] is not None
        suppressed = False
        pending = None
        while self._callbacks:
            is_async, callback = self._callbacks.pop()
            try:
                result = callback(*details)
                if is_async:
                    result = await result
                if result:
                    suppressed = True
                    pending = None
                    details = (None, None, None)
            except BaseException as new:
                _chain_context(new, details[1])
                pending = new
                details = (type(new), new, getattr(new, '__traceback__', None))
        if pending is not None:
            raise pending
        return received and suppressed

    async def aclose(self):
        await self.__aexit__(None, None, None)
