"""Sort and print the numbers a profiler collected."""
import enum
import os
import re
import sys
from functools import cmp_to_key

__all__ = ['Stats', 'SortKey']


class SortKey(str, enum.Enum):
    CALLS = 'calls', 'ncalls'
    CUMULATIVE = 'cumulative', 'cumtime'
    FILENAME = 'filename', 'module'
    LINE = 'line'
    NAME = 'name'
    NFL = 'nfl'
    PCALLS = 'pcalls'
    STDNAME = 'stdname'
    TIME = 'time', 'tottime'

    def __new__(cls, *values):
        value = values[0]
        obj = str.__new__(cls, value)
        obj._value_ = value
        for other in values[1:]:
            cls._value2member_map_[other] = obj
        obj._all_values = values
        return obj


# name -> (row fields (index, direction), description); a row is (file, line, name, cc, nc, tt, ct, stdname)
_ORDERS = {
    'calls': (((4, -1),), 'call count'),
    'cumulative': (((6, -1),), 'cumulative time'),
    'filename': (((0, 1),), 'file name'),
    'line': (((1, 1),), 'line number'),
    'module': (((0, 1),), 'file name'),
    'name': (((2, 1),), 'function name'),
    'nfl': (((2, 1), (0, 1), (1, 1)), 'name/file/line'),
    'pcalls': (((3, -1),), 'primitive call count'),
    'stdname': (((7, 1),), 'standard name'),
    'time': (((5, -1),), 'internal time'),
    'ncalls': (((4, -1),), 'call count'),
    'cumtime': (((6, -1),), 'cumulative time'),
    'tottime': (((5, -1),), 'internal time'),
}


def _full_name(func):
    return '%s:%d(%s)' % func


class Stats:
    def __init__(self, *args, stream=None):
        self.stream = stream or sys.stdout
        self.files = []
        self.stats = {}
        self.fcn_list = []
        self.total_calls = self.prim_calls = 0
        self.total_tt = 0.0
        self.sort_type = ''
        self.add(*args)

    def add(self, *args):
        for source in args:
            if isinstance(source, Stats):
                stats = source.stats
            elif hasattr(source, 'create_stats'):
                source.create_stats()
                stats = source.stats
            else:
                raise TypeError(f"Cannot create or construct a {type(self)!r} object from {source!r}")
            for func, (cc, nc, tt, ct, callers) in stats.items():
                old = self.stats.get(func, (0, 0, 0.0, 0.0, {}))
                self.stats[func] = (old[0] + cc, old[1] + nc, old[2] + tt, old[3] + ct, old[4])
                self.total_calls += nc
                self.prim_calls += cc
                self.total_tt += tt
        self.fcn_list = []
        return self

    def sort_stats(self, *field):
        if not field:
            self.fcn_list = []
            return self
        if len(field) == 1 and isinstance(field[0], int):
            field = [{-1: 'stdname', 0: 'calls', 1: 'time', 2: 'cumulative'}[field[0]]]
        order, described = [], []
        for word in field:
            word = getattr(word, 'value', word)
            found = [key for key in _ORDERS if key == word] or [key for key in _ORDERS if key.startswith(word)]
            if not found or len({_ORDERS[key] for key in found}) > 1:
                raise KeyError(word)
            order.extend(_ORDERS[found[0]][0])
            described.append(_ORDERS[found[0]][1])
        rows = [(func[0], func[1], func[2], cc, nc, tt, ct, _full_name(func)) for func, (cc, nc, tt, ct, _) in self.stats.items()]

        def compare(a, b):
            for index, direction in order:
                if a[index] < b[index]:
                    return -direction
                if a[index] > b[index]:
                    return direction
            return 0

        rows.sort(key=cmp_to_key(compare))
        self.sort_type = ', '.join(described)
        self.fcn_list = [row[:3] for row in rows]
        return self

    def reverse_order(self):
        self.fcn_list.reverse()
        return self

    def strip_dirs(self):
        stats = {}
        for func, value in self.stats.items():
            stats[(os.path.basename(func[0]), func[1], func[2])] = value
        self.stats = stats
        self.fcn_list = []
        return self

    def get_print_list(self, amount):
        if self.fcn_list:
            names = self.fcn_list[:]
            message = '   Ordered by: ' + self.sort_type + '\n'
        else:
            names = list(self.stats)
            message = '   Random listing order was used\n'
        for selection in amount:
            before = len(names)
            if isinstance(selection, str):
                try:
                    pattern = re.compile(selection)
                except re.PatternError:
                    message += '   <Invalid regular expression %r>\n' % selection
                    continue
                names = [f for f in names if pattern.search(_full_name(f))]
            else:
                count = before
                if isinstance(selection, float) and 0.0 <= selection < 1.0:
                    count = int(count * selection + .5)
                elif isinstance(selection, int) and 0 <= selection < count:
                    count = selection
                names = names[:count]
            if len(names) != before:
                message += '   List reduced from %r to %r due to restriction <%r>\n' % (before, len(names), selection)
        if names:
            print(message, file=self.stream)
        return names

    def print_stats(self, *amount):
        indent = ' ' * 8
        print(indent, self.total_calls, 'function calls', end=' ', file=self.stream)
        if self.total_calls != self.prim_calls:
            print('(%d primitive calls)' % self.prim_calls, end=' ', file=self.stream)
        print('in %.3f seconds' % self.total_tt, file=self.stream)
        print(file=self.stream)
        names = self.get_print_list(amount)
        if names:
            print('   ncalls  tottime  percall  cumtime  percall filename:lineno(function)', file=self.stream)
            for func in names:
                self.print_line(func)
            print(file=self.stream)
            print(file=self.stream)
        return self

    def print_line(self, func):
        cc, nc, tt, ct, _ = self.stats[func]
        calls = str(nc) if nc == cc else f'{nc}/{cc}'
        per_call = '%8.3f' % (tt / nc) if nc else ' ' * 8
        per_primitive = '%8.3f' % (ct / cc) if cc else ' ' * 8
        print(calls.rjust(9), '%8.3f' % tt, per_call, '%8.3f' % ct, per_primitive, _full_name(func), file=self.stream)

    def print_callers(self, *amount):
        print('   callers are not recorded in the sandbox', file=self.stream)
        return self

    print_callees = print_callers

    def dump_stats(self, filename):
        raise NotImplementedError('profile files are not supported in the sandbox')
