"""Memory in use, as the sandbox counts it; allocation sites are not recorded."""
import gc

__all__ = ['start', 'stop', 'is_tracing', 'get_traced_memory', 'reset_peak', 'clear_traces', 'take_snapshot',
           'get_traceback_limit', 'get_object_traceback', 'get_tracemalloc_memory', 'Snapshot', 'Filter', 'DomainFilter']

# (bytes in use at the start, the sandbox's peak then, the most seen since, frames)
_state = None


def start(nframe=1):
    global _state
    if not 1 <= nframe <= 65535:
        raise ValueError('the number of frames must be in range [1; 65535]')
    if _state is None:
        live, peak = gc._memory()
        _state = [live, peak, 0, nframe]


def stop():
    global _state
    _state = None


def is_tracing():
    return _state is not None


def get_traced_memory():
    """(current, peak) bytes allocated since `start`."""
    if _state is None:
        return (0, 0)
    live, peak = gc._memory()
    base, mark, seen, _ = _state
    current = max(live - base, 0)
    # the sandbox's peak says more than what was sampled only when it has moved
    _state[2] = seen = max(seen, current, peak - base if peak > mark else 0)
    return (current, seen)


def reset_peak():
    if _state is not None:
        live, peak = gc._memory()
        _state[1], _state[2] = peak, max(live - _state[0], 0)


def clear_traces():
    if _state is not None:
        _state[0], _state[1] = gc._memory()
        _state[2] = 0


def get_traceback_limit():
    return _state[3] if _state else 1


def get_object_traceback(obj):
    return None


def get_tracemalloc_memory():
    return 0


class Filter:
    def __init__(self, inclusive, filename_pattern, lineno=None, all_frames=False, domain=None):
        self.inclusive, self.filename_pattern, self.lineno, self.all_frames, self.domain = inclusive, filename_pattern, lineno, all_frames, domain


class DomainFilter:
    def __init__(self, inclusive, domain):
        self.inclusive, self.domain = inclusive, domain


class Snapshot:
    def __init__(self, traces=(), traceback_limit=1):
        self.traces = list(traces)
        self.traceback_limit = traceback_limit

    def statistics(self, key_type, cumulative=False):
        if key_type not in ('traceback', 'filename', 'lineno'):
            raise ValueError('unknown key_type: %r' % (key_type,))
        return []

    def compare_to(self, old_snapshot, key_type, cumulative=False):
        return self.statistics(key_type, cumulative)

    def filter_traces(self, filters):
        return Snapshot(self.traces, self.traceback_limit)


def take_snapshot():
    if _state is None:
        raise RuntimeError('the tracemalloc module must be tracing memory allocations to take a snapshot')
    return Snapshot([], _state[3])
