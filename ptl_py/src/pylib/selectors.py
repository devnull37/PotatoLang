"""High-level I/O multiplexing; registering a file needs the network capability."""
import select
import time
from abc import ABC, abstractmethod
from collections import namedtuple
from collections.abc import Mapping

EVENT_READ = 1
EVENT_WRITE = 2
SelectorKey = namedtuple('SelectorKey', ['fileobj', 'fd', 'events', 'data'])


class _Keys(Mapping):
    def __init__(self, selector):
        self._selector = selector

    def __len__(self):
        return 0

    def __getitem__(self, fileobj):
        raise KeyError(f'{fileobj!r} is not registered')

    def __iter__(self):
        return iter(())


class BaseSelector(ABC):
    @abstractmethod
    def register(self, fileobj, events, data=None):
        raise NotImplementedError

    @abstractmethod
    def unregister(self, fileobj):
        raise NotImplementedError

    def modify(self, fileobj, events, data=None):
        self.unregister(fileobj)
        return self.register(fileobj, events, data)

    @abstractmethod
    def select(self, timeout=None):
        raise NotImplementedError

    def close(self):
        pass

    def get_key(self, fileobj):
        mapping = self.get_map()
        if mapping is None:
            raise RuntimeError('Selector is closed')
        return mapping[fileobj]

    @abstractmethod
    def get_map(self):
        raise NotImplementedError

    def __enter__(self):
        return self

    def __exit__(self, *args):
        self.close()


class SelectSelector(BaseSelector):
    def __init__(self):
        self._map = _Keys(self)

    def register(self, fileobj, events, data=None):
        if not events or events & ~(EVENT_READ | EVENT_WRITE):
            raise ValueError(f'Invalid events: {events!r}')
        select._need_network()

    def unregister(self, fileobj):
        raise KeyError(f'{fileobj!r} is not registered')

    def select(self, timeout=None):
        if timeout is None:
            select._need_network()
        time.sleep(max(timeout, 0))
        return []

    def close(self):
        self._map = None

    def get_map(self):
        return self._map


class PollSelector(SelectSelector):
    pass


class EpollSelector(SelectSelector):
    pass


DefaultSelector = EpollSelector
