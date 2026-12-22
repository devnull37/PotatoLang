"""Iterator helpers that keep state between steps."""

_MARK = object()


class groupby:
    def __init__(self, iterable, key=None):
        self._it = iter(iterable)
        self._key = key
        self._current_key = _MARK
        self._target_key = _MARK
        self._value = _MARK
        self._token = None

    def __iter__(self):
        return self

    def __next__(self):
        self._token = None
        while True:
            current = self._current_key
            if current is not _MARK:
                target = self._target_key
                if target is _MARK or not (target is current or target == current):
                    break
            value = next(self._it)
            self._value = value
            key = self._key
            self._current_key = value if key is None else key(value)
        self._target_key = self._current_key
        token = self._token = object()
        return (self._current_key, self._group(self._current_key, token))

    def _group(self, target, token):
        it = self._it
        keyf = self._key
        while self._token is token:
            value = self._value
            if value is _MARK:
                try:
                    value = next(it)
                except StopIteration:
                    return
                key = value if keyf is None else keyf(value)
                self._current_key = key
                if not (target is key or target == key):
                    self._value = value
                    return
            else:
                key = self._current_key
                if not (target is key or target == key):
                    return
                self._value = _MARK
            yield value


def batched(iterable, n, *, strict=False):
    if n < 1:
        raise ValueError('n must be at least one')
    return _batched(iter(iterable), n, strict)


def _batched(it, n, strict):
    batch = []
    size = 0
    for item in it:
        batch.append(item)
        size += 1
        if size == n:
            yield tuple(batch)
            batch = []
            size = 0
    if size:
        if strict:
            raise ValueError('batched(): incomplete batch')
        yield tuple(batch)


