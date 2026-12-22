"""There are no real threads: Thread.start() runs the target to completion at once."""
import sys
import time

TIMEOUT_MAX = 9223372036.0

_counter = [0]
_idents = [140000000000000]
_running = []
_timers = []
_hooked = []


def _deadlock(what):
    return RuntimeError(f'deadlock: {what} can never return (threads run one at a time, inside start())')


def _next_ident():
    _idents[0] += 4096
    return _idents[0]


class Thread:
    _initialized = False

    def __init__(self, group=None, target=None, name=None, args=(), kwargs=None, *, daemon=None, context=None):
        assert group is None, 'group argument must be None for now'
        if name is None:
            _counter[0] += 1
            name = f'Thread-{_counter[0]}'
            if target is not None and hasattr(target, '__name__'):
                name += f' ({target.__name__})'
        self._name = str(name)
        self._target = target
        self._args = args
        self._kwargs = {} if kwargs is None else kwargs
        self._daemonic = current_thread().daemon if daemon is None else daemon
        self._ident = None
        self._started = False
        self._alive = False
        self._initialized = True

    def start(self):
        if not self._initialized:
            raise RuntimeError('thread.__init__() not called')
        if self._started:
            raise RuntimeError('threads can only be started once')
        self._started = True
        self._ident = _next_ident()
        self._bootstrap()

    def _bootstrap(self):
        self._alive = True
        _running.append(self)
        # a new thread starts with an empty context
        contextvars = sys.modules.get('contextvars')
        try:
            if contextvars is None:
                self.run()
            else:
                contextvars.Context().run(self.run)
        except SystemExit:
            pass
        except BaseException as e:
            excepthook(ExceptHookArgs(type(e), e, e.__traceback__, self))
        finally:
            _running.pop()
            self._alive = False

    def run(self):
        try:
            if self._target is not None:
                self._target(*self._args, **self._kwargs)
        finally:
            self._target = self._args = self._kwargs = None

    def join(self, timeout=None):
        if not self._initialized:
            raise RuntimeError('Thread.__init__() not called')
        if not self._started:
            raise RuntimeError('cannot join thread before it is started')
        if self is current_thread():
            raise RuntimeError('cannot join current thread')
        if self._alive and timeout is None:
            raise _deadlock('join() of a running thread')

    def is_alive(self):
        return self._alive

    @property
    def name(self):
        return self._name

    @name.setter
    def name(self, value):
        self._name = str(value)

    @property
    def daemon(self):
        return self._daemonic

    @daemon.setter
    def daemon(self, value):
        if not self._initialized:
            raise RuntimeError('Thread.__init__() not called')
        if self._started:
            raise RuntimeError('cannot set daemon status of active thread')
        self._daemonic = value

    @property
    def ident(self):
        return self._ident

    native_id = ident

    def isDaemon(self):
        return self.daemon

    def setDaemon(self, daemonic):
        self.daemon = daemonic

    def getName(self):
        return self.name

    def setName(self, name):
        self.name = name

    def __repr__(self):
        status = 'initial'
        if self._started:
            status = 'started' if self._alive else 'stopped'
        if self._daemonic:
            status += ' daemon'
        if self._ident is not None:
            status += f' {self._ident}'
        return f'<{type(self).__name__}({self._name}, {status})>'


class _MainThread(Thread):
    def __init__(self):
        self._name = 'MainThread'
        self._daemonic = False
        self._ident = 140000000000000
        self._started = self._alive = self._initialized = True


_main = _MainThread()


def current_thread():
    return _running[-1] if _running else _main


currentThread = current_thread


def main_thread():
    return _main


def get_ident():
    return current_thread()._ident


get_native_id = get_ident


def enumerate():
    seen = [_main]
    for t in _running + [x[2] for x in _timers]:
        if t not in seen:
            seen.append(t)
    return seen


def active_count():
    return len(enumerate())


activeCount = active_count


class ExceptHookArgs(tuple):
    def __new__(cls, exc_type, exc_value, exc_traceback, thread):
        self = tuple.__new__(cls, (exc_type, exc_value, exc_traceback, thread))
        self.exc_type, self.exc_value, self.exc_traceback, self.thread = self
        return self


def excepthook(args):
    if args.exc_type is SystemExit:
        return
    import traceback
    name = args.thread.name if args.thread is not None else get_ident()
    print(f'Exception in thread {name}:', file=sys.stderr, flush=True)
    traceback.print_exception(args.exc_type, args.exc_value, args.exc_traceback, file=sys.stderr)


__excepthook__ = excepthook


class lock:
    def __init__(self):
        self._locked = False

    def acquire(self, blocking=True, timeout=-1):
        if timeout != -1:
            if not blocking:
                raise ValueError("can't specify a timeout for a non-blocking call")
            if timeout < 0:
                raise ValueError('timeout value must be a non-negative number')
        if not self._locked:
            self._locked = True
            return True
        if blocking and timeout == -1:
            raise _deadlock('acquire() of a held Lock')
        return False

    def release(self):
        if not self._locked:
            raise RuntimeError('release unlocked lock')
        self._locked = False

    def locked(self):
        return self._locked

    acquire_lock = acquire
    release_lock = release
    locked_lock = locked

    def __enter__(self):
        return self.acquire()

    def __exit__(self, *exc):
        self.release()

    def __repr__(self):
        state = 'locked' if self._locked else 'unlocked'
        return f'<{state} _thread.lock object at {id(self):#x}>'


Lock = lock
allocate_lock = lock


class RLock:
    def __init__(self):
        self._owner = None
        self._count = 0

    def acquire(self, blocking=True, timeout=-1):
        me = get_ident()
        if self._owner is None or self._owner == me:
            self._owner = me
            self._count += 1
            return True
        if blocking and timeout == -1:
            raise _deadlock('acquire() of an RLock owned by another thread')
        return False

    def release(self):
        if self._owner != get_ident():
            raise RuntimeError('cannot release un-acquired lock')
        self._count -= 1
        if not self._count:
            self._owner = None

    def _is_owned(self):
        return self._owner == get_ident()

    def __enter__(self):
        return self.acquire()

    def __exit__(self, *exc):
        self.release()

    def __repr__(self):
        state = 'unlocked' if self._owner is None else 'locked'
        return f'<{state} _thread.RLock object owner={self._owner or 0} count={self._count} at {id(self):#x}>'


class Condition:
    def __init__(self, lock=None):
        self._lock = RLock() if lock is None else lock
        self.acquire = self._lock.acquire
        self.release = self._lock.release

    def __enter__(self):
        return self._lock.__enter__()

    def __exit__(self, *exc):
        return self._lock.__exit__(*exc)

    def _is_owned(self):
        check = getattr(self._lock, '_is_owned', None)
        return check() if check is not None else self._lock.locked()

    def wait(self, timeout=None):
        if not self._is_owned():
            raise RuntimeError('cannot wait on un-acquired lock')
        if timeout is None:
            raise _deadlock('Condition.wait()')
        return False

    def wait_for(self, predicate, timeout=None):
        result = predicate()
        if not result:
            self.wait(timeout)
            result = predicate()
        return result

    def notify(self, n=1):
        if not self._is_owned():
            raise RuntimeError('cannot notify on un-acquired lock')

    def notify_all(self):
        self.notify()

    notifyAll = notify_all


class Event:
    def __init__(self):
        self._flag = False

    def is_set(self):
        return self._flag

    isSet = is_set

    def set(self):
        self._flag = True

    def clear(self):
        self._flag = False

    def wait(self, timeout=None):
        if not self._flag and timeout is None:
            raise _deadlock('Event.wait() on an unset event')
        return self._flag

    def __repr__(self):
        state = 'set' if self._flag else 'unset'
        return f'<threading.Event at {id(self):#x}: {state}>'


class Semaphore:
    def __init__(self, value=1):
        if value < 0:
            raise ValueError('semaphore initial value must be >= 0')
        self._value = value

    def acquire(self, blocking=True, timeout=None):
        if not blocking and timeout is not None:
            raise ValueError("can't specify timeout for non-blocking acquire")
        if self._value > 0:
            self._value -= 1
            return True
        if blocking and timeout is None:
            raise _deadlock('acquire() of an exhausted Semaphore')
        return False

    def release(self, n=1):
        if n < 1:
            raise ValueError('n must be one or more')
        self._value += n

    def __enter__(self):
        return self.acquire()

    def __exit__(self, *exc):
        self.release()


class BoundedSemaphore(Semaphore):
    def __init__(self, value=1):
        super().__init__(value)
        self._initial_value = value

    def release(self, n=1):
        if n < 1:
            raise ValueError('n must be one or more')
        if self._value + n > self._initial_value:
            raise ValueError('Semaphore released too many times')
        self._value += n


class BrokenBarrierError(RuntimeError):
    pass


class Barrier:
    def __init__(self, parties, action=None, timeout=None):
        if parties < 1:
            raise ValueError('parties must be >= 1')
        self._parties = parties
        self._action = action
        self._timeout = timeout
        self._broken = False

    def wait(self, timeout=None):
        if self._broken:
            raise BrokenBarrierError
        if self._parties == 1:
            if self._action:
                self._action()
            return 0
        if timeout is None and self._timeout is None:
            raise _deadlock('Barrier.wait()')
        self._broken = True
        raise BrokenBarrierError

    def reset(self):
        self._broken = False

    def abort(self):
        self._broken = True

    @property
    def parties(self):
        return self._parties

    @property
    def n_waiting(self):
        return 0

    @property
    def broken(self):
        return self._broken


class local:
    def __new__(cls, *args, **kwargs):
        if (args or kwargs) and cls.__init__ is object.__init__:
            raise TypeError('Initialization arguments are not supported')
        self = object.__new__(cls)
        object.__setattr__(self, '_local__args', (args, kwargs))
        object.__setattr__(self, '_local__data', {get_ident(): {}})
        return self

    def _local__dict(self):
        data = object.__getattribute__(self, '_local__data')
        ident = get_ident()
        d = data.get(ident)
        if d is None:
            d = data[ident] = {}
            args, kwargs = object.__getattribute__(self, '_local__args')
            type(self).__init__(self, *args, **kwargs)
        return d

    def __getattribute__(self, name):
        if name.startswith('_local__'):
            return object.__getattribute__(self, name)
        d = self._local__dict()
        if name == '__dict__':
            return d
        if name in d:
            return d[name]
        return object.__getattribute__(self, name)

    def __setattr__(self, name, value):
        for klass in type(self).__mro__:
            found = klass.__dict__.get(name)
            if found is not None and hasattr(found, '__set__'):
                found.__set__(self, value)
                return
        self._local__dict()[name] = value

    def __delattr__(self, name):
        d = self._local__dict()
        if name not in d:
            raise AttributeError(name)
        del d[name]


def _fire_timers(until):
    """Run the pending timers due by `until`, earliest first."""
    while _timers:
        due = min(_timers, key=lambda x: x[:2])
        if due[0] > until:
            return
        due[2]._fire()


def _at_exit():
    while True:
        waiting = [x for x in _timers if not x[2].daemon]
        if not waiting:
            return
        min(waiting, key=lambda x: x[:2])[2]._fire()


def _hook():
    """Let time.sleep() and the end of the program run pending timers."""
    if _hooked:
        return
    import atexit
    atexit.register(_at_exit)
    real = time.sleep

    def sleep(secs):
        if secs < 0 or not _timers:
            return real(secs)
        end = time.monotonic() + secs
        _fire_timers(end)
        rest = end - time.monotonic()
        real(rest if rest > 0 else 0)

    time.sleep = sleep
    _hooked.append(True)


class Timer(Thread):
    def __init__(self, interval, function, args=None, kwargs=None):
        super().__init__()
        self.interval = interval
        self.function = function
        self.args = args if args is not None else []
        self.kwargs = kwargs if kwargs is not None else {}
        self.finished = Event()

    def start(self):
        if self._started:
            raise RuntimeError('threads can only be started once')
        self._started = True
        self._ident = _next_ident()
        if self.finished.is_set():
            return
        _hook()
        self._alive = True
        _counter.append(None)
        _timers.append((time.monotonic() + self.interval, len(_counter), self))

    def _fire(self):
        _timers[:] = [x for x in _timers if x[2] is not self]
        self._bootstrap()

    def run(self):
        if not self.finished.is_set():
            self.function(*self.args, **self.kwargs)
        self.finished.set()

    def cancel(self):
        self.finished.set()
        if self._started:
            _timers[:] = [x for x in _timers if x[2] is not self]
            self._alive = False

    def join(self, timeout=None):
        if not self._started:
            raise RuntimeError('cannot join thread before it is started')
        if self is current_thread():
            raise RuntimeError('cannot join current thread')
        if self._alive and (timeout is None or timeout >= self.interval):
            _fire_timers(time.monotonic() + self.interval)


def settrace(func):
    pass


setprofile = settrace
settrace_all_threads = setprofile_all_threads = settrace


def gettrace():
    return None


getprofile = gettrace


def stack_size(size=0):
    return 0
