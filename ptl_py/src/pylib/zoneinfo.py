"""IANA time zones: the rules of the common zones, exact from 1970 on."""
import datetime
import re
from bisect import bisect_right

__all__ = ['ZoneInfo', 'reset_tzpath', 'available_timezones', 'TZPATH', 'ZoneInfoNotFoundError',
           'InvalidTZPathWarning']
TZPATH = ('/usr/share/zoneinfo',)
_EPOCH = 719163  # datetime.date(1970, 1, 1).toordinal()


class ZoneInfoNotFoundError(KeyError):
    pass


class InvalidTZPathWarning(RuntimeWarning):
    pass


ZoneInfoNotFoundError.__module__ = InvalidTZPathWarning.__module__ = 'zoneinfo._common'


def _seconds(text):
    sign = -1 if text.startswith('-') else 1
    parts = [int(p) for p in text.lstrip('+-').split(':')] + [0, 0]
    return sign * (parts[0] * 3600 + parts[1] * 60 + parts[2])


def _day_rule(text):
    """A POSIX rule date as a function from a year to local seconds since 1970."""
    date, _, clock = text.partition('/')
    seconds = _seconds(clock) if clock else 7200
    if date.startswith('M'):
        month, week, weekday = map(int, date[1:].split('.'))

        def ordinal(year):
            first = datetime.date(year, month, 1).toordinal()
            day = first + (weekday - first) % 7 + (week - 1) * 7
            after = datetime.date(year + month // 12, month % 12 + 1, 1).toordinal()
            return day - 7 if day >= after else day
    else:
        number = int(date.lstrip('J'))

        def ordinal(year):
            first = datetime.date(year, 1, 1).toordinal()
            if not date.startswith('J'):
                return first + number
            leap = year % 4 == 0 and (year % 100 != 0 or year % 400 == 0)
            return first + number - 1 + (leap and number >= 60)
    return lambda year: (ordinal(year) - _EPOCH) * 86400 + seconds


class _Rule:
    """A POSIX TZ string. A local time type is (offset, saving, name), in seconds."""

    def __init__(self, text):
        m = re.match(r'(<[^>]*>|[A-Za-z]+)([+-]?[0-9:]+)(?:(<[^>]*>|[A-Za-z]+)([+-]?[0-9:]+)?,([^,]+),(.+))?', text)
        name, offset, other, extra, start, end = m.groups()
        offset = -_seconds(offset)
        self.std = offset, 0, name.strip('<>')
        self.dst = None
        self._years = {}
        if other:
            saved = offset + 3600 if extra is None else -_seconds(extra)
            self.dst = saved, saved - offset, other.strip('<>')
            self._start, self._end = _day_rule(start), _day_rule(end)

    def changes(self, year):
        found = self._years.get(year)
        if found is None:
            found = self._years[year] = self._start(year), self._end(year)
        return found

    def events(self, year):
        start, end = self.changes(year)
        return sorted([(start - self.std[0], self.dst), (end - self.dst[0], self.std)])

    def find(self, local, year, fold):
        if self.dst is None:
            return self.std
        start, end = self.changes(year)
        saving = self.dst[1]
        # fold picks the side of an hour that is skipped or repeated
        if fold == (saving >= 0):
            end -= saving
        else:
            start += saving
        inside = start <= local < end if start < end else not end <= local < start
        return self.dst if inside else self.std

    def from_utc(self, moment, year):
        if self.dst is None:
            return self.std, False
        start, end = self.changes(year)
        start -= self.std[0]
        end -= self.dst[0]
        inside = start <= moment < end if start < end else not end <= moment < start
        saving = self.dst[1]
        low = end if saving > 0 else start
        return self.dst if inside else self.std, low <= moment < low + abs(saving)


def _data(key):
    from _zoneinfo_data import LINKS, SAME, ZONES
    if key in ZONES:
        return ZONES[key]
    for name, others in SAME.items():
        if key in others.split():
            return ZONES[name]
    for link in LINKS.split():
        name, _, target = link.partition('=')
        if name == key:
            return _data(target)
    raise ZoneInfoNotFoundError(f'No time zone found with key {key}')


def available_timezones():
    from _zoneinfo_data import LINKS, SAME, ZONES
    names = set(ZONES)
    for others in SAME.values():
        names.update(others.split())
    names.update(link.partition('=')[0] for link in LINKS.split())
    return names


def reset_tzpath(to=None):
    pass


def _check_key(key):
    if not isinstance(key, str):
        if isinstance(key, bytes):
            raise TypeError("Can't mix strings and bytes in path components")
        raise TypeError(f'expected str, bytes or os.PathLike object, not {type(key).__name__}')
    if key.startswith('/'):
        raise ValueError(f'ZoneInfo keys may not be absolute paths, got: {key}')
    parts = key.split('/')
    if parts[0] == '..':
        raise ValueError(f'ZoneInfo keys must refer to subdirectories of TZPATH, got: {key}')
    if any(p in ('', '.', '..') for p in parts):
        raise ValueError(f'ZoneInfo keys must be normalized relative paths, got: {key}')


class ZoneInfo(datetime.tzinfo):
    _cache = {}

    def __new__(cls, key):
        found = cls._cache.get((cls, key))
        if found is None:
            found = cls._cache.setdefault((cls, key), cls._build(key, True))
        return found

    @classmethod
    def no_cache(cls, key):
        return cls._build(key, False)

    @classmethod
    def clear_cache(cls, *, only_keys=None):
        for entry in list(cls._cache):
            if only_keys is None or entry[1] in only_keys:
                del cls._cache[entry]

    @classmethod
    def _unpickle(cls, key, cached):
        return cls(key) if cached else cls.no_cache(key)

    @classmethod
    def _build(cls, key, cached):
        _check_key(key)
        types, posix, first, history = _data(key).split(';')
        types = [(int(float(a) * 60), int(float(b) * 60), n) for a, b, n in (t.split('/') for t in types.split())]
        utc, changes, moment = [], [], 0
        for item in history.split('|'):
            if item.startswith('@'):
                for delta, letter in re.findall(r'([0-9a-z]+)([A-Z])', item):
                    moment += int(delta, 36) * 30
                    utc.append(moment)
                    changes.append(types[ord(letter) - 65])
            elif item:
                years, text = item.split('~')
                year, span = map(int, years.split('+'))
                run = _Rule(text)
                for y in range(1900 + year, 1900 + year + span):
                    for moment, kind in run.events(y):
                        utc.append(moment)
                        changes.append(kind)
        self = object.__new__(cls)
        self._key = key
        self._cached = cached
        self._utc = utc
        self._changes = changes
        self._initial = types[0]
        # skipped and repeated local times: the two folds change at different moments
        walls = self._walls = ([], [])
        offset = types[0][0]
        for moment, kind in zip(utc, changes):
            walls[0].append(moment + max(offset, kind[0]))
            walls[1].append(moment + min(offset, kind[0]))
            offset = kind[0]
        rule = self._rule = _Rule(posix)
        first = int(first)
        self._first = max(first, 0)
        self._fixed = rule.std if first < 0 else None
        self._early = rule.std[0] == types[0][0] - types[0][1]
        self._deltas = {}
        return self

    key = property(lambda self: self._key)

    def _by_rule(self, year):
        return year >= self._first or year < 1970 and self._early

    def _find(self, dt):
        if dt is None:
            return self._fixed
        local = (dt.toordinal() - _EPOCH) * 86400 + dt.hour * 3600 + dt.minute * 60 + dt.second
        if self._by_rule(dt.year):
            return self._rule.find(local, dt.year, dt.fold)
        i = bisect_right(self._walls[dt.fold], local)
        return self._changes[i - 1] if i else self._initial

    def _delta(self, seconds):
        found = self._deltas.get(seconds)
        if found is None:
            found = self._deltas[seconds] = datetime.timedelta(seconds=seconds)
        return found

    def utcoffset(self, dt):
        kind = self._find(dt)
        return None if kind is None else self._delta(kind[0])

    def dst(self, dt):
        kind = self._find(dt)
        return None if kind is None else self._delta(kind[1])

    def tzname(self, dt):
        kind = self._find(dt)
        return None if kind is None else kind[2]

    def fromutc(self, dt):
        if not isinstance(dt, datetime.datetime):
            raise TypeError('fromutc() requires a datetime argument')
        if dt.tzinfo is not self:
            raise ValueError('dt.tzinfo is not self')
        moment = (dt.toordinal() - _EPOCH) * 86400 + dt.hour * 3600 + dt.minute * 60 + dt.second
        if self._by_rule(dt.year):
            kind, fold = self._rule.from_utc(moment, dt.year)
        else:
            i = bisect_right(self._utc, moment)
            kind, fold = self._initial, False
            if i:
                kind = self._changes[i - 1]
                before = self._changes[i - 2] if i > 1 else self._initial
                fold = before[0] - kind[0] > moment - self._utc[i - 1]
        local = dt + self._delta(kind[0])
        return local.replace(fold=1) if fold else local

    def __str__(self):
        return self._key

    def __repr__(self):
        return f'{type(self).__module__}.{type(self).__qualname__}(key={self._key!r})'

    def __copy__(self):
        return self

    def __deepcopy__(self, memo):
        return self

    def __reduce__(self):
        return type(self)._unpickle, (self._key, self._cached)
