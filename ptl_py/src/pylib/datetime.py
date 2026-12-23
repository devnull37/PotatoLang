"""Dates, times, durations and fixed-offset time zones (local time is UTC)."""
import math
import operator
import re
import time as _time
import _datetime as _fast

MINYEAR = 1
MAXYEAR = 9999

_index = operator.index
_MISSING = object()
_DBM = (0, 0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334)
_DIM = (0, 31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31)
_MONTHS = ("", "January", "February", "March", "April", "May", "June", "July",
           "August", "September", "October", "November", "December")
_DAYS = ("Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday")
_US = 1000000
_US_DAY = 86400 * _US
_MAXORD = 3652059
_EPOCH_ORD = 719163


def _isleap(y):
    return y % 4 == 0 and (y % 100 != 0 or y % 400 == 0)


def _days_before_year(y):
    y -= 1
    return y * 365 + y // 4 - y // 100 + y // 400


def _ymd2ord(y, m, d):
    n = _fast.ymd2ord(y, m, d)
    return _days_before_year(y) + _DBM[m] + (m > 2 and _isleap(y)) + d if n is None else n


def _ord2ymd(n):
    found = _fast.ord2ymd(n)
    if found is not None:
        return found
    y = (n - 1) * 400 // 146097 + 1
    while _days_before_year(y + 1) < n:
        y += 1
    while _days_before_year(y) >= n:
        y -= 1
    rest = n - _days_before_year(y)
    leap = _isleap(y)
    m = 12
    while _DBM[m] + (leap and m > 2) >= rest:
        m -= 1
    return y, m, rest - _DBM[m] - (leap and m > 2)


def _check_date(y, m, d):
    y, m, d = _index(y), _index(m), _index(d)
    if not 1 <= y <= 9999:
        raise ValueError(f"year {y} is out of range")
    if not 1 <= m <= 12:
        raise ValueError("month must be in 1..12")
    if not 1 <= d <= (29 if m == 2 and _isleap(y) else _DIM[m]):
        raise ValueError("day is out of range for month")
    return y, m, d


def _check_time(h, m, s, us, fold):
    h, m, s, us = _index(h), _index(m), _index(s), _index(us)
    if not 0 <= h <= 23:
        raise ValueError("hour must be in 0..23")
    if not 0 <= m <= 59:
        raise ValueError("minute must be in 0..59")
    if not 0 <= s <= 59:
        raise ValueError("second must be in 0..59")
    if not 0 <= us <= 999999:
        raise ValueError("microsecond must be in 0..999999")
    if fold not in (0, 1):
        raise ValueError("fold must be either 0 or 1")
    return h, m, s, us


def _check_tz(tz):
    if tz is not None and not isinstance(tz, tzinfo):
        raise TypeError(f"tzinfo argument must be None or of a tzinfo subclass, not type '{type(tz).__name__}'")


def _qual(obj):
    cls = type(obj)
    if cls in (date, datetime, time, timedelta, timezone):
        return "datetime." + cls.__name__
    return cls.__name__


def _div_round(a, b):
    q, r = divmod(a, b)
    r *= 2
    if (r > b if b > 0 else r < b) or (r == b and q % 2 == 1):
        q += 1
    return q


def _eq(self, other):
    c = self._cmp(other, True)
    return c if c is NotImplemented else c == 0


def _lt(self, other):
    c = self._cmp(other, False)
    return c if c is NotImplemented else c < 0


def _le(self, other):
    c = self._cmp(other, False)
    return c if c is NotImplemented else c <= 0


def _gt(self, other):
    c = self._cmp(other, False)
    return c if c is NotImplemented else c > 0


def _ge(self, other):
    c = self._cmp(other, False)
    return c if c is NotImplemented else c >= 0


def _sign(a, b):
    return 0 if a == b else (1 if a > b else -1)


class timedelta:
    def __new__(cls, days=0, seconds=0, microseconds=0, milliseconds=0, minutes=0, hours=0, weeks=0):
        if cls is not timedelta and not issubclass(cls, timedelta):
            raise TypeError(f"datetime.timedelta.__new__({cls.__name__}): {cls.__name__} is not a subtype of datetime.timedelta")
        self = _fast.delta(cls, days, seconds, microseconds, milliseconds, minutes, hours, weeks)
        if self is not None:
            return self
        us = 0
        rest = 0.0
        for value, factor, name in (
                (microseconds, 1, "microseconds"), (milliseconds, 1000, "milliseconds"),
                (seconds, _US, "seconds"), (minutes, 60 * _US, "minutes"),
                (hours, 3600 * _US, "hours"), (days, _US_DAY, "days"), (weeks, 7 * _US_DAY, "weeks")):
            if isinstance(value, int):
                us += value * factor
            elif isinstance(value, float):
                frac, whole = math.modf(value)
                us += int(whole) * factor
                if frac:
                    frac, whole = math.modf(frac * factor)
                    us += int(whole)
                    rest += frac
            else:
                raise TypeError(f"unsupported type for timedelta {name} component: {type(value).__name__}")
        if rest:
            whole = math.floor(rest)
            rest -= whole
            us += whole
            if rest > 0.5 or (rest == 0.5 and us % 2):
                us += 1
        return cls._from_us(us)

    @classmethod
    def _from_us(cls, us):
        self = _fast.span(cls, us)
        if self is not None:
            return self
        days = us // _US_DAY
        if not -999999999 <= days <= 999999999:
            if not -2**31 <= days < 2**31:
                raise OverflowError("Python int too large to convert to C int")
            raise OverflowError(f"days={days}; must have magnitude <= 999999999")
        self = object.__new__(cls)
        self._us = us
        return self

    @property
    def days(self):
        return self._us // _US_DAY

    @property
    def seconds(self):
        return self._us % _US_DAY // _US

    @property
    def microseconds(self):
        return self._us % _US

    def total_seconds(self):
        return self._us / _US

    def __repr__(self):
        args = []
        for name, value in (("days", self.days), ("seconds", self.seconds), ("microseconds", self.microseconds)):
            if value:
                args.append(f"{name}={value}")
        return f"{_qual(self)}({', '.join(args) or '0'})"

    def __str__(self):
        minutes, seconds = divmod(self.seconds, 60)
        hours, minutes = divmod(minutes, 60)
        text = "%d:%02d:%02d" % (hours, minutes, seconds)
        days = self.days
        if days:
            text = "%d day%s, " % (days, "" if days in (1, -1) else "s") + text
        if self.microseconds:
            text += ".%06d" % self.microseconds
        return text

    def __add__(self, other):
        if isinstance(other, timedelta):
            return timedelta._from_us(self._us + other._us)
        return NotImplemented

    __radd__ = __add__

    def __sub__(self, other):
        if isinstance(other, timedelta):
            return timedelta._from_us(self._us - other._us)
        return NotImplemented

    def __rsub__(self, other):
        if isinstance(other, timedelta):
            return timedelta._from_us(other._us - self._us)
        return NotImplemented

    def __neg__(self):
        return timedelta._from_us(-self._us)

    def __pos__(self):
        return timedelta._from_us(self._us)

    def __abs__(self):
        return timedelta._from_us(abs(self._us))

    def __mul__(self, other):
        if isinstance(other, int):
            return timedelta._from_us(self._us * other)
        if isinstance(other, float):
            a, b = other.as_integer_ratio()
            return timedelta._from_us(_div_round(self._us * a, b))
        return NotImplemented

    __rmul__ = __mul__

    def __truediv__(self, other):
        if isinstance(other, timedelta):
            return self._us / other._us
        if isinstance(other, int):
            return timedelta._from_us(_div_round(self._us, other))
        if isinstance(other, float):
            a, b = other.as_integer_ratio()
            return timedelta._from_us(_div_round(self._us * b, a))
        return NotImplemented

    def __floordiv__(self, other):
        if isinstance(other, timedelta):
            return self._us // other._us
        if isinstance(other, int):
            return timedelta._from_us(self._us // other)
        return NotImplemented

    def __mod__(self, other):
        if isinstance(other, timedelta):
            return timedelta._from_us(self._us % other._us)
        return NotImplemented

    def __divmod__(self, other):
        if isinstance(other, timedelta):
            q, r = divmod(self._us, other._us)
            return q, timedelta._from_us(r)
        return NotImplemented

    def _cmp(self, other, eq):
        if isinstance(other, timedelta):
            return _sign(self._us, other._us)
        return NotImplemented

    __eq__, __lt__, __le__, __gt__, __ge__ = _eq, _lt, _le, _gt, _ge

    def __hash__(self):
        return hash((self.days, self.seconds, self.microseconds))

    def __bool__(self):
        return self._us != 0

    def __reduce__(self):
        return type(self), (self.days, self.seconds, self.microseconds)


timedelta.min = timedelta(-999999999)
timedelta.max = timedelta(days=999999999, hours=23, minutes=59, seconds=59, microseconds=999999)
timedelta.resolution = timedelta(microseconds=1)


def _check_offset(off):
    if not -_US_DAY < off._us < _US_DAY:
        raise ValueError("offset must be a timedelta strictly between -timedelta(hours=24) and "
                         f"timedelta(hours=24), not {off!r}.")


def _from_tz(tz, name, arg):
    if tz is None:
        return None
    value = getattr(tz, name)(arg)
    if value is None:
        return None
    if name == "tzname":
        if not isinstance(value, str):
            raise TypeError(f"tzinfo.tzname() must return None or a string, not '{type(value).__name__}'")
        return value
    if not isinstance(value, timedelta):
        raise TypeError(f"tzinfo.{name}() must return None or timedelta, not '{type(value).__name__}'")
    _check_offset(value)
    return value


def _offset_text(off, sep=":"):
    us = off._us
    sign = "+"
    if us < 0:
        sign, us = "-", -us
    hours, us = divmod(us, 3600 * _US)
    minutes, us = divmod(us, 60 * _US)
    seconds, us = divmod(us, _US)
    text = "%s%02d%s%02d" % (sign, hours, sep, minutes)
    if seconds or us:
        text += "%s%02d" % (sep, seconds)
        if us:
            text += ".%06d" % us
    return text


class tzinfo:
    def tzname(self, dt):
        raise NotImplementedError("a tzinfo subclass must implement tzname()")

    def utcoffset(self, dt):
        raise NotImplementedError("a tzinfo subclass must implement utcoffset()")

    def dst(self, dt):
        raise NotImplementedError("a tzinfo subclass must implement dst()")

    def fromutc(self, dt):
        if not isinstance(dt, datetime):
            raise TypeError("fromutc() requires a datetime argument")
        if dt.tzinfo is not self:
            raise ValueError("fromutc: dt.tzinfo is not self")
        off, dst = dt.utcoffset(), dt.dst()
        if off is None:
            raise ValueError("fromutc: non-None utcoffset() result required")
        if dst is None:
            raise ValueError("fromutc: non-None dst() result required")
        delta = off - dst
        if delta:
            dt += delta
            dst = dt.dst()
            if dst is None:
                raise ValueError("fromutc: tz.dst() gave inconsistent results; cannot convert")
        return dt + dst


class timezone(tzinfo):
    def __new__(cls, offset, name=_MISSING):
        if not isinstance(offset, timedelta):
            raise TypeError(f"timezone() argument 1 must be datetime.timedelta, not {type(offset).__name__}")
        if name is _MISSING:
            if not offset:
                return cls.utc
            name = None
        elif not isinstance(name, str):
            raise TypeError(f"timezone() argument 2 must be str, not {type(name).__name__}")
        _check_offset(offset)
        return cls._make(offset, name)

    @classmethod
    def _make(cls, offset, name):
        self = object.__new__(cls)
        self._offset = offset
        self._name = name
        return self

    def _check(self, dt, method):
        if dt is not None and not isinstance(dt, datetime):
            raise TypeError(f"{method}(dt) argument must be a datetime instance or None, not {type(dt).__name__}")

    def utcoffset(self, dt):
        self._check(dt, "utcoffset")
        return self._offset

    def dst(self, dt):
        self._check(dt, "dst")
        return None

    def tzname(self, dt):
        self._check(dt, "tzname")
        if self._name is not None:
            return self._name
        return "UTC" + _offset_text(self._offset) if self._offset else "UTC"

    def fromutc(self, dt):
        if not isinstance(dt, datetime):
            raise TypeError("fromutc() argument must be a datetime instance or None")
        if dt.tzinfo is not self:
            raise ValueError("fromutc: dt.tzinfo is not self")
        return dt + self._offset

    def __eq__(self, other):
        if isinstance(other, timezone):
            return self._offset == other._offset
        return NotImplemented

    def __hash__(self):
        return hash(self._offset)

    def __str__(self):
        return self.tzname(None)

    def __repr__(self):
        if self is timezone.utc:
            return "datetime.timezone.utc"
        tail = "" if self._name is None else f", {self._name!r}"
        return f"{_qual(self)}({self._offset!r}{tail})"

    def __reduce__(self):
        if self._name is None:
            return type(self), (self._offset,)
        return type(self), (self._offset, self._name)


timezone.utc = UTC = timezone._make(timedelta(0), None)
timezone.min = timezone._make(timedelta(hours=-23, minutes=-59), None)
timezone.max = timezone._make(timedelta(hours=23, minutes=59), None)

_TM = ("tm_year", "tm_mon", "tm_mday", "tm_hour", "tm_min", "tm_sec", "tm_wday", "tm_yday", "tm_isdst")


class struct_time(tuple):
    def __repr__(self):
        return "time.struct_time(" + ", ".join(f"{n}={v}" for n, v in zip(_TM, self)) + ")"


for _i, _n in enumerate(_TM):
    setattr(struct_time, _n, property(lambda self, i=_i: self[i]))


class IsoCalendarDate(tuple):
    def __new__(cls, year, week, weekday):
        return tuple.__new__(cls, (year, week, weekday))

    @property
    def year(self):
        return self[0]

    @property
    def week(self):
        return self[1]

    @property
    def weekday(self):
        return self[2]

    def __repr__(self):
        return f"datetime.IsoCalendarDate(year={self[0]}, week={self[1]}, weekday={self[2]})"


def _week1_monday(year):
    first = _ymd2ord(year, 1, 1)
    weekday = (first + 6) % 7
    return first - weekday + (7 if weekday > 3 else 0)


def _iso(y, m, d):
    today = _ymd2ord(y, m, d)
    week, day = divmod(today - _week1_monday(y), 7)
    if week < 0:
        y -= 1
        week, day = divmod(today - _week1_monday(y), 7)
    elif week >= 52 and today >= _week1_monday(y + 1):
        y += 1
        week = 0
    return y, week + 1, day + 1


_DIRECTIVE = re.compile(r"%([-_0^#]*)([0-9]*)([EO]?)(:z|[\s\S])?")


def _directive(obj, c, f):
    """Value of one strftime directive: text, or (number, width, padding)."""
    y, mo, d, h, mi, s, us = f
    if c in "aAuwUWj":
        yday = _DBM[mo] + (mo > 2 and _isleap(y)) + d
        wd = (_ymd2ord(y, mo, d) + 6) % 7
        if c == "a":
            return _DAYS[wd][:3]
        if c == "A":
            return _DAYS[wd]
        if c == "j":
            return yday, 3, "0"
        if c == "u":
            return wd + 1, 1, "0"
        if c == "w":
            return (wd + 1) % 7, 1, "0"
        return (yday + 6 - ((wd + 1) % 7 if c == "U" else wd)) // 7, 2, "0"
    if c == "d" or c == "e":
        return d, 2, "0" if c == "d" else " "
    if c == "m":
        return mo, 2, "0"
    if c == "Y":
        return y, 1, "0"
    if c == "y":
        return y % 100, 2, "0"
    if c == "H" or c == "k":
        return h, 2, "0" if c == "H" else " "
    if c == "I" or c == "l":
        return h % 12 or 12, 2, "0" if c == "I" else " "
    if c == "M":
        return mi, 2, "0"
    if c == "S":
        return s, 2, "0"
    if c == "f":
        return "%06d" % us
    if c == "b" or c == "h":
        return _MONTHS[mo][:3]
    if c == "B":
        return _MONTHS[mo]
    if c == "p" or c == "P":
        text = "PM" if h >= 12 else "AM"
        return text if c == "p" else text.lower()
    if c == "c":
        wd = (_ymd2ord(y, mo, d) + 6) % 7
        return "%s %s %2d %02d:%02d:%02d %d" % (_DAYS[wd][:3], _MONTHS[mo][:3], d, h, mi, s, y)
    if c == "x" or c == "D":
        return "%02d/%02d/%02d" % (mo, d, y % 100)
    if c == "X" or c == "T":
        return "%02d:%02d:%02d" % (h, mi, s)
    if c == "F":
        return "%d-%02d-%02d" % (y, mo, d)
    if c == "R":
        return "%02d:%02d" % (h, mi)
    if c == "r":
        return "%02d:%02d:%02d %s" % (h % 12 or 12, mi, s, "PM" if h >= 12 else "AM")
    if c in "GgV":
        year, week, _ = _iso(y, mo, d)
        if c == "V":
            return week, 2, "0"
        return (year, 1, "0") if c == "G" else (year % 100, 2, "0")
    if c == "C":
        return y // 100, 1, "0"
    if c == "s":
        return (_ymd2ord(y, mo, d) - _EPOCH_ORD) * 86400 + h * 3600 + mi * 60 + s, 1, "0"
    if c == "z" or c == ":z":
        off = None if type(obj) is date or not isinstance(obj, (time, datetime)) else obj.utcoffset()
        return "" if off is None else _offset_text(off, "" if c == "z" else ":")
    if c == "Z":
        name = obj.tzname() if isinstance(obj, (time, datetime)) else None
        return name or ""
    if c == "%" or c == "n" or c == "t":
        return "%" if c == "%" else ("\n" if c == "n" else "\t")
    return None


def _strftime(obj, fmt):
    if not isinstance(fmt, str):
        raise TypeError(f"strftime() argument 1 must be str, not {type(fmt).__name__}")
    y, mo, d = (obj._y, obj._m, obj._d) if isinstance(obj, date) else (1900, 1, 1)
    if isinstance(obj, (time, datetime)):
        fields = (y, mo, d, obj._H, obj._M, obj._S, obj._f)
    else:
        fields = (y, mo, d, 0, 0, 0, 0)

    def replace(match):
        flags, width, modifier, c = match.groups()
        if c is None or (c == "f" and (flags or width or modifier)):
            return match.group()
        value = _directive(obj, c, fields)
        if value is None:
            return match.group()
        pad = " "
        size = 0
        if isinstance(value, tuple):
            value, size, pad = value
            value = str(value)
        if "-" in flags:
            size = 0
        else:
            if width:
                size = int(width[:6])
            if "_" in flags:
                pad = " "
            elif "0" in flags:
                pad = "0"
        if "#" in flags and c == "p":
            value = value.lower()
        elif "^" in flags or "#" in flags:
            value = value.upper()
        return value.rjust(size, pad) if size else value

    return _DIRECTIVE.sub(replace, fmt)


def _time_text(h, m, s, us, timespec):
    if timespec == "auto":
        timespec = "microseconds" if us else "seconds"
    if timespec == "hours":
        return "%02d" % h
    if timespec == "minutes":
        return "%02d:%02d" % (h, m)
    if timespec == "seconds":
        return "%02d:%02d:%02d" % (h, m, s)
    if timespec == "milliseconds":
        return "%02d:%02d:%02d.%03d" % (h, m, s, us // 1000)
    if timespec == "microseconds":
        return "%02d:%02d:%02d.%06d" % (h, m, s, us)
    raise ValueError("Unknown timespec value")


_DATE_FORMS = (r"([0-9]{4})-([0-9]{2})-([0-9]{2})", r"([0-9]{4})([0-9]{2})([0-9]{2})",
               r"([0-9]{4})-W([0-9]{2})(?:-([0-9]))?", r"([0-9]{4})W([0-9]{2})([0-9])?")
_TIME_FORM = r"([0-9]{2})(?::([0-9]{2})(?::([0-9]{2}))?|([0-9]{2})([0-9]{2})?)?(?:[.,]([0-9]+))?"


def _parse_date(text):
    for i, form in enumerate(_DATE_FORMS):
        m = re.fullmatch(form, text)
        if m:
            a, b, c = m.groups()
            if i < 2:
                return int(a), int(b), int(c)
            d = date.fromisocalendar(int(a), int(b), int(c or 1))
            return d.year, d.month, d.day
    return None


def _time_fields(text):
    m = re.fullmatch(_TIME_FORM, text)
    if not m:
        return None
    h, m1, s1, m2, s2, frac = m.groups()
    return int(h), int(m1 or m2 or 0), int(s1 or s2 or 0), int(frac[:6].ljust(6, "0")) if frac else 0


def _parse_time(text):
    m = re.fullmatch(r"([0-9:.,]+)(?:(Z)|([+-])([0-9:.,]+))?", text)
    if not m:
        return None
    body, zulu, sign, offset = m.groups()
    fields = _time_fields(body)
    if fields is None:
        return None
    tz = timezone.utc if zulu else None
    if sign:
        off = _time_fields(offset)
        if off is None:
            return None
        delta = timedelta(hours=off[0], minutes=off[1], seconds=off[2], microseconds=off[3])
        if sign == "-":
            delta = -delta
        tz = timezone(delta)
    return fields + (tz,)


def _date_length(s):
    n = len(s)
    if n <= 7:
        return n
    if s[4] == "-":
        if s[5] != "W":
            return 10
        return 10 if n >= 10 and s[8] == "-" and not (n > 10 and s[10] in "0123456789") else 8
    if s[4] == "W":
        i = 7
        while i < n and s[i] in "0123456789":
            i += 1
        if i < 9:
            return i
        return 7 if i % 2 == 0 else 8
    return 8


class date:
    def __new__(cls, year=_MISSING, month=_MISSING, day=_MISSING):
        if day is _MISSING or year is _MISSING or month is _MISSING:
            name, pos = ("year", 1) if year is _MISSING else (("month", 2) if month is _MISSING else ("day", 3))
            raise TypeError(f"function missing required argument '{name}' (pos {pos})")
        self = object.__new__(cls)
        if not _fast.valid(year, month, day, 0, 0, 0, 0):
            year, month, day = _check_date(year, month, day)
        self._y = year
        self._m = month
        self._d = day
        return self

    year = property(lambda self: self._y)
    month = property(lambda self: self._m)
    day = property(lambda self: self._d)

    @classmethod
    def fromtimestamp(cls, timestamp):
        ordinal = _EPOCH_ORD + _timestamp_us(timestamp) // _US_DAY
        if not -10**13 < ordinal < 10**13:
            raise OverflowError("timestamp out of range for platform time_t")
        if not 1 <= ordinal <= _MAXORD:
            raise ValueError(f"year {_ord2ymd(ordinal)[0]} is out of range")
        return cls(*_ord2ymd(ordinal))

    @classmethod
    def today(cls):
        return cls.fromtimestamp(_time.time())

    @classmethod
    def fromordinal(cls, n):
        n = _index(n)
        if n < 1:
            raise ValueError("ordinal must be >= 1")
        return cls(*_ord2ymd(n))

    @classmethod
    def fromisoformat(cls, date_string):
        if not isinstance(date_string, str):
            raise TypeError("fromisoformat: argument must be str")
        fields = _fast.parse(date_string)
        if fields is not None and len(date_string) == 10:
            return cls(*fields[:3])
        try:
            fields = _parse_date(date_string)
        except ValueError:
            fields = None
        if fields is None:
            raise ValueError(f"Invalid isoformat string: {date_string!r}")
        return cls(*fields)

    @classmethod
    def fromisocalendar(cls, year, week, day):
        year, week, day = _index(year), _index(week), _index(day)
        if not 1 <= year <= 9999:
            raise ValueError(f"Year is out of range: {year}")
        if not 0 < week < 53:
            first = _ymd2ord(year, 1, 1) % 7
            if not (week == 53 and (first == 4 or (first == 3 and _isleap(year)))):
                raise ValueError(f"Invalid week: {week}")
        if not 0 < day < 8:
            raise ValueError(f"Invalid day: {day} (range is [1, 7])")
        return cls(*_ord2ymd(_week1_monday(year) + (week - 1) * 7 + day - 1))

    def toordinal(self):
        return _ymd2ord(self._y, self._m, self._d)

    def weekday(self):
        return (self.toordinal() + 6) % 7

    def isoweekday(self):
        return self.weekday() + 1

    def isocalendar(self):
        return IsoCalendarDate(*_iso(self._y, self._m, self._d))

    def timetuple(self):
        yday = _DBM[self._m] + (self._m > 2 and _isleap(self._y)) + self._d
        return struct_time((self._y, self._m, self._d, 0, 0, 0, self.weekday(), yday, -1))

    def replace(self, year=None, month=None, day=None):
        return type(self)(self._y if year is None else year, self._m if month is None else month,
                          self._d if day is None else day)

    __replace__ = replace

    def isoformat(self):
        return "%04d-%02d-%02d" % (self._y, self._m, self._d)

    def __str__(self):
        return self.isoformat()

    def __repr__(self):
        return f"{_qual(self)}({self._y}, {self._m}, {self._d})"

    def ctime(self):
        return "%s %s %2d 00:00:00 %04d" % (_DAYS[self.weekday()][:3], _MONTHS[self._m][:3], self._d, self._y)

    def strftime(self, format):
        return _strftime(self, format)

    def __format__(self, fmt):
        if not isinstance(fmt, str):
            raise TypeError(f"__format__() argument 1 must be str, not {type(fmt).__name__}")
        return self.strftime(fmt) if fmt else str(self)

    def _cmp(self, other, eq):
        if isinstance(other, date) and not isinstance(other, datetime):
            return _sign((self._y, self._m, self._d), (other._y, other._m, other._d))
        return NotImplemented

    __eq__, __lt__, __le__, __gt__, __ge__ = _eq, _lt, _le, _gt, _ge

    def __hash__(self):
        return hash((self._y, self._m, self._d))

    def _shift(self, days):
        n = self.toordinal() + days
        if not 0 < n <= _MAXORD:
            raise OverflowError("date value out of range")
        return type(self)(*_ord2ymd(n))

    def __add__(self, other):
        if isinstance(other, timedelta):
            return self._shift(other.days)
        return NotImplemented

    __radd__ = __add__

    def __sub__(self, other):
        if isinstance(other, timedelta):
            return self._shift(-other.days)
        if isinstance(other, date) and not isinstance(other, datetime):
            return timedelta(self.toordinal() - other.toordinal())
        return NotImplemented

    def __reduce__(self):
        return type(self), (self._y, self._m, self._d)


date.min = date(1, 1, 1)
date.max = date(9999, 12, 31)
date.resolution = timedelta(days=1)


class time:
    def __new__(cls, hour=0, minute=0, second=0, microsecond=0, tzinfo=None, *, fold=0):
        self = object.__new__(cls)
        self._H, self._M, self._S, self._f = _check_time(hour, minute, second, microsecond, fold)
        _check_tz(tzinfo)
        self._tz = tzinfo
        self._fold = fold
        return self

    hour = property(lambda self: self._H)
    minute = property(lambda self: self._M)
    second = property(lambda self: self._S)
    microsecond = property(lambda self: self._f)
    tzinfo = property(lambda self: self._tz)
    fold = property(lambda self: self._fold)

    @classmethod
    def fromisoformat(cls, time_string):
        if not isinstance(time_string, str):
            raise TypeError("fromisoformat: argument must be str")
        fields = _parse_time(time_string[1:] if time_string.startswith("T") else time_string)
        if fields is None:
            raise ValueError(f"Invalid isoformat string: {time_string!r}")
        return cls(*fields)

    def utcoffset(self):
        return _from_tz(self._tz, "utcoffset", None)

    def dst(self):
        return _from_tz(self._tz, "dst", None)

    def tzname(self):
        return _from_tz(self._tz, "tzname", None)

    def replace(self, hour=None, minute=None, second=None, microsecond=None, tzinfo=True, *, fold=None):
        return type(self)(self._H if hour is None else hour, self._M if minute is None else minute,
                          self._S if second is None else second,
                          self._f if microsecond is None else microsecond,
                          self._tz if tzinfo is True else tzinfo, fold=self._fold if fold is None else fold)

    __replace__ = replace

    def isoformat(self, timespec="auto"):
        text = _time_text(self._H, self._M, self._S, self._f, timespec)
        off = self.utcoffset()
        return text if off is None else text + _offset_text(off)

    def __str__(self):
        return self.isoformat()

    def __repr__(self):
        tail = f", {self._S}, {self._f}" if self._f else (f", {self._S}" if self._S else "")
        if self._tz is not None:
            tail += f", tzinfo={self._tz!r}"
        if self._fold:
            tail += ", fold=1"
        return f"{_qual(self)}({self._H}, {self._M}{tail})"

    def strftime(self, format):
        return _strftime(self, format)

    def __format__(self, fmt):
        if not isinstance(fmt, str):
            raise TypeError(f"__format__() argument 1 must be str, not {type(fmt).__name__}")
        return self.strftime(fmt) if fmt else str(self)

    def _micros(self):
        return (self._H * 3600 + self._M * 60 + self._S) * _US + self._f

    def _cmp(self, other, eq):
        if not isinstance(other, time):
            return NotImplemented
        a, b = self._micros(), other._micros()
        if self._tz is not other._tz:
            x, y = self.utcoffset(), other.utcoffset()
            # PEP 495: a skipped or repeated time equals nothing in another zone
            if eq and (self._depends_on_fold(x) or other._depends_on_fold(y)):
                return 2
            if x != y:
                if x is None or y is None:
                    if eq:
                        return 2
                    raise TypeError("can't compare offset-naive and offset-aware times")
                a, b = a - x._us, b - y._us
        return _sign(a, b)

    def _depends_on_fold(self, offset):
        return self._tz is not None and self.replace(fold=1 - self._fold).utcoffset() != offset

    __eq__, __lt__, __le__, __gt__, __ge__ = _eq, _lt, _le, _gt, _ge

    def __hash__(self):
        off = self.utcoffset()
        return hash(self._micros() if off is None else self._micros() - off._us)

    def __reduce__(self):
        return type(self), (self._H, self._M, self._S, self._f, self._tz)


time.min = time(0, 0, 0)
time.max = time(23, 59, 59, 999999)
time.resolution = timedelta(microseconds=1)


def _timestamp_us(t):
    if isinstance(t, float):
        frac, whole = math.modf(t)
        if t != t:
            raise ValueError("Invalid value NaN (not a number)")
        return int(whole) * _US + round(frac * 1e6)
    return _index(t) * _US


class datetime(date):
    def __new__(cls, year=_MISSING, month=_MISSING, day=_MISSING, hour=0, minute=0, second=0,
                microsecond=0, tzinfo=None, *, fold=0):
        if day is _MISSING or year is _MISSING or month is _MISSING:
            name, pos = ("year", 1) if year is _MISSING else (("month", 2) if month is _MISSING else ("day", 3))
            raise TypeError(f"function missing required argument '{name}' (pos {pos})")
        self = object.__new__(cls)
        if fold != 0 or not _fast.valid(year, month, day, hour, minute, second, microsecond):
            year, month, day = _check_date(year, month, day)
            hour, minute, second, microsecond = _check_time(hour, minute, second, microsecond, fold)
        if tzinfo is not None:
            _check_tz(tzinfo)
        self._y = year
        self._m = month
        self._d = day
        self._H = hour
        self._M = minute
        self._S = second
        self._f = microsecond
        self._tz = tzinfo
        self._fold = fold
        return self

    hour = property(lambda self: self._H)
    minute = property(lambda self: self._M)
    second = property(lambda self: self._S)
    microsecond = property(lambda self: self._f)
    tzinfo = property(lambda self: self._tz)
    fold = property(lambda self: self._fold)

    @classmethod
    def _from_micros(cls, micros, tz):
        """Build from microseconds since 0001-01-01 00:00."""
        fields = _fast.split(micros)
        if fields is not None:
            return cls(*fields, tz)
        days, rest = divmod(micros, _US_DAY)
        if not 0 <= days < _MAXORD:
            raise OverflowError("date value out of range")
        y, m, d = _ord2ymd(days + 1)
        seconds, us = divmod(rest, _US)
        hours, seconds = divmod(seconds, 3600)
        minutes, seconds = divmod(seconds, 60)
        return cls(y, m, d, hours, minutes, seconds, us, tzinfo=tz)

    @classmethod
    def _from_epoch(cls, t, tz):
        micros = (_EPOCH_ORD - 1) * _US_DAY + _timestamp_us(t)
        if not -10**24 < micros < 10**24:
            raise OverflowError("timestamp out of range for platform time_t")
        if not 0 <= micros < _MAXORD * _US_DAY:
            raise ValueError(f"year {_ord2ymd(micros // _US_DAY + 1)[0]} is out of range")
        return cls._from_micros(micros, tz)

    @classmethod
    def fromtimestamp(cls, timestamp, tz=None):
        _check_tz(tz)
        result = cls._from_epoch(timestamp, tz)
        return result if tz is None else tz.fromutc(result)

    @classmethod
    def utcfromtimestamp(cls, t):
        return cls._from_epoch(t, None)

    @classmethod
    def now(cls, tz=None):
        return cls.fromtimestamp(_time.time(), tz)

    @classmethod
    def utcnow(cls):
        return cls._from_epoch(_time.time(), None)

    @classmethod
    def combine(cls, date, time, tzinfo=True):
        if not isinstance(date, _date):
            raise TypeError(f"combine() argument 1 must be datetime.date, not {type(date).__name__}")
        if not isinstance(time, _time_class):
            raise TypeError(f"combine() argument 2 must be datetime.time, not {type(time).__name__}")
        return cls(date.year, date.month, date.day, time.hour, time.minute, time.second, time.microsecond,
                   time.tzinfo if tzinfo is True else tzinfo, fold=time.fold)

    @classmethod
    def fromisoformat(cls, date_string):
        if not isinstance(date_string, str):
            raise TypeError("fromisoformat: argument must be str")
        fields = _fast.parse(date_string)
        if fields is not None:
            return cls(*fields)
        cut = _date_length(date_string)
        try:
            day = _parse_date(date_string[:cut])
        except ValueError:
            day = None
        clock = (0, 0, 0, 0, None)
        if len(date_string) > cut:
            clock = _parse_time(date_string[cut + 1:])
        if day is None or clock is None:
            raise ValueError(f"Invalid isoformat string: {date_string!r}")
        return cls(*(day + clock))

    @classmethod
    def strptime(cls, date_string, format):
        for i, arg in enumerate((date_string, format)):
            if not isinstance(arg, str):
                raise TypeError(f"strptime() argument {i + 1} must be str, not {type(arg).__name__}")
        fields, tz = _strptime(date_string, format)
        result = cls(*fields)
        return result if tz is None else result.replace(tzinfo=tz)

    def date(self):
        return _date(self._y, self._m, self._d)

    def time(self):
        return _time_class(self._H, self._M, self._S, self._f, fold=self._fold)

    def timetz(self):
        return _time_class(self._H, self._M, self._S, self._f, self._tz, fold=self._fold)

    def utcoffset(self):
        return _from_tz(self._tz, "utcoffset", self)

    def dst(self):
        return _from_tz(self._tz, "dst", self)

    def tzname(self):
        return _from_tz(self._tz, "tzname", self)

    def replace(self, year=None, month=None, day=None, hour=None, minute=None, second=None,
                microsecond=None, tzinfo=True, *, fold=None):
        return type(self)(self._y if year is None else year, self._m if month is None else month,
                          self._d if day is None else day, self._H if hour is None else hour,
                          self._M if minute is None else minute, self._S if second is None else second,
                          self._f if microsecond is None else microsecond,
                          self._tz if tzinfo is True else tzinfo, fold=self._fold if fold is None else fold)

    __replace__ = replace

    def _micros(self):
        return _fast.micros(self._y, self._m, self._d, self._H, self._M, self._S, self._f)

    def astimezone(self, tz=None):
        _check_tz(tz)
        mine = self._tz
        if tz is mine and tz is not None:
            return self
        off = self.utcoffset()
        micros = self._micros() - (0 if off is None else off._us)
        if tz is None:
            tz = timezone(timedelta(0), "UTC")
        return tz.fromutc(type(self)._from_micros(micros, tz))

    def timestamp(self):
        off = self.utcoffset()
        micros = self._micros() - (_EPOCH_ORD - 1) * _US_DAY
        if off is None:
            return float(micros // _US) + self._f / 1e6
        return (micros - off._us) / _US

    def _tuple(self, value, isdst):
        yday = _DBM[value._m] + (value._m > 2 and _isleap(value._y)) + value._d
        return struct_time((value._y, value._m, value._d, value._H, value._M, value._S,
                            value.weekday(), yday, isdst))

    def timetuple(self):
        dst = self.dst()
        return self._tuple(self, -1 if dst is None else (1 if dst else 0))

    def utctimetuple(self):
        off = self.utcoffset()
        return self._tuple(self - off if off else self, 0)

    def isoformat(self, sep="T", timespec="auto"):
        if not isinstance(sep, str) or len(sep) != 1:
            raise TypeError(f"isoformat() argument 1 must be a unicode character, not {type(sep).__name__}")
        if timespec == "auto":
            text = _fast.text(self._y, self._m, self._d, self._H, self._M, self._S, self._f, sep)
        else:
            text = "%04d-%02d-%02d%s" % (self._y, self._m, self._d, sep)
            text += _time_text(self._H, self._M, self._S, self._f, timespec)
        if self._tz is None:
            return text
        off = self.utcoffset()
        return text if off is None else text + _offset_text(off)

    def __str__(self):
        return self.isoformat(" ")

    def __repr__(self):
        tail = f", {self._S}, {self._f}" if self._f else (f", {self._S}" if self._S else "")
        if self._fold:
            tail += ", fold=1"
        if self._tz is not None:
            tail += f", tzinfo={self._tz!r}"
        return f"{_qual(self)}({self._y}, {self._m}, {self._d}, {self._H}, {self._M}{tail})"

    def ctime(self):
        return "%s %s %2d %02d:%02d:%02d %04d" % (
            _DAYS[self.weekday()][:3], _MONTHS[self._m][:3], self._d, self._H, self._M, self._S, self._y)

    def _cmp(self, other, eq):
        if not isinstance(other, datetime):
            return NotImplemented
        if self._tz is not other._tz:
            x, y = self.utcoffset(), other.utcoffset()
            # PEP 495: a skipped or repeated time equals nothing in another zone
            if eq and (self._depends_on_fold(x) or other._depends_on_fold(y)):
                return 2
            if x != y:
                if x is None or y is None:
                    if eq:
                        return 2
                    raise TypeError("can't compare offset-naive and offset-aware datetimes")
                return _sign(self._micros() - x._us, other._micros() - y._us)
        return _sign((self._y, self._m, self._d, self._H, self._M, self._S, self._f),
                     (other._y, other._m, other._d, other._H, other._M, other._S, other._f))

    def _depends_on_fold(self, offset):
        return self._tz is not None and self.replace(fold=1 - self._fold).utcoffset() != offset

    __eq__, __lt__, __le__, __gt__, __ge__ = _eq, _lt, _le, _gt, _ge

    def __hash__(self):
        off = self.utcoffset()
        return hash(self._micros() if off is None else self._micros() - off._us)

    def __add__(self, other):
        if isinstance(other, timedelta):
            new = _fast.shift(self, other._us) if type(self) is datetime else None
            return new or type(self)._from_micros(self._micros() + other._us, self._tz)
        return NotImplemented

    __radd__ = __add__

    def __sub__(self, other):
        if isinstance(other, timedelta):
            new = _fast.shift(self, -other._us) if type(self) is datetime else None
            return new or type(self)._from_micros(self._micros() - other._us, self._tz)
        if not isinstance(other, datetime):
            return NotImplemented
        micros = self._micros() - other._micros()
        if self._tz is not other._tz:
            x, y = self.utcoffset(), other.utcoffset()
            if x != y:
                if x is None or y is None:
                    raise TypeError("can't subtract offset-naive and offset-aware datetimes")
                micros += y._us - x._us
        return timedelta._from_us(micros)

    def __reduce__(self):
        return type(self), (self._y, self._m, self._d, self._H, self._M, self._S, self._f, self._tz)


_date = date
_time_class = time
datetime.min = datetime(1, 1, 1)
datetime.max = datetime(9999, 12, 31, 23, 59, 59, 999999)
datetime.resolution = timedelta(microseconds=1)


_PATTERNS = {
    "d": r"3[01]|[12]\d|0[1-9]|[1-9]| [1-9]", "f": r"[0-9]{1,6}", "H": r"2[0-3]|[01]\d|\d",
    "j": r"36[0-6]|3[0-5]\d|[12]\d\d|0[1-9]\d|00[1-9]|[1-9]\d|0[1-9]|[1-9]", "m": r"1[0-2]|0[1-9]|[1-9]",
    "M": r"[0-5]\d|\d", "S": r"6[01]|[0-5]\d|\d", "y": r"\d\d", "Y": r"\d\d\d\d",
    "z": r"[+-]\d\d:?[0-5]\d(?::?[0-5]\d(?:\.\d{1,6})?)?|Z", "I": r"1[0-2]|0[1-9]|[1-9]",
    "G": r"\d\d\d\d", "u": r"[1-7]", "V": r"5[0-3]|0[1-9]|[1-4]\d|\d", "U": r"5[0-3]|[0-4]\d|\d",
    "W": r"5[0-3]|[0-4]\d|\d", "w": r"[0-6]", "p": r"am|pm", "Z": r"utc|gmt",
    "A": "|".join(_DAYS), "a": "|".join(n[:3] for n in _DAYS),
    "B": "September|February|November|December|January|October|August|March|April|June|July|May",
    "b": "|".join(n[:3] for n in _MONTHS[1:]),
}
_SHORTHAND = {"c": "%a %b %d %H:%M:%S %Y", "x": "%m/%d/%y", "X": "%H:%M:%S"}
_cache = {}


def _pattern(fmt):
    text = re.sub(r"%([\s\S])", lambda m: _SHORTHAND.get(m.group(1), m.group()), fmt)
    out = []
    used = set()
    for token in re.findall(r"%[\s\S]?|\s+|[^%\s]+", text):
        if token[0] == "%":
            code = token[1:]
            if not code:
                raise ValueError(f"stray % in format '{fmt}'")
            if code == "%":
                out.append("%")
                continue
            if code not in _PATTERNS:
                raise ValueError(f"'{code}' is a bad directive in format '{fmt}'")
            if code in used:
                raise re.error(f"redefinition of group name {code!r}")
            used.add(code)
            out.append(f"(?P<{code}>{_PATTERNS[code]})")
        elif token.isspace():
            out.append(r"\s+")
        else:
            out.append(re.escape(token))
    return re.compile("".join(out), re.IGNORECASE)


def _strptime(data, fmt):
    pattern = _cache.get(fmt)
    if pattern is None:
        if len(_cache) > 32:
            _cache.clear()
        pattern = _cache[fmt] = _pattern(fmt)
    m = pattern.match(data)
    if not m:
        raise ValueError(f"time data {data!r} does not match format {fmt!r}")
    if m.end() != len(data):
        raise ValueError(f"unconverted data remains: {data[m.end():]}")
    year = julian = weekday = week = iso_year = iso_week = gmtoff = tzname = None
    month = day = 1
    hour = minute = second = fraction = gmtoff_us = 0
    week_start = 0
    found = m.groupdict()
    for key, value in found.items():
        if key == "Y":
            year = int(value)
        elif key == "y":
            year = int(value)
            year += 2000 if year <= 68 else 1900
        elif key == "G":
            iso_year = int(value)
        elif key == "m":
            month = int(value)
        elif key in ("B", "b"):
            names = [n.lower() if key == "B" else n[:3].lower() for n in _MONTHS]
            month = names.index(value.lower())
        elif key == "d":
            day = int(value)
        elif key == "H":
            hour = int(value)
        elif key == "I":
            hour = int(value) % 12
            if found.get("p", "").lower() == "pm":
                hour += 12
        elif key == "M":
            minute = int(value)
        elif key == "S":
            second = int(value)
        elif key == "f":
            fraction = int(value.ljust(6, "0"))
        elif key in ("A", "a"):
            names = [n.lower() if key == "A" else n[:3].lower() for n in _DAYS]
            weekday = names.index(value.lower())
        elif key == "w":
            weekday = (int(value) - 1) % 7
        elif key == "u":
            weekday = int(value) - 1
        elif key == "j":
            julian = int(value)
        elif key in ("U", "W"):
            week = int(value)
            week_start = 6 if key == "U" else 0
        elif key == "V":
            iso_week = int(value)
        elif key == "Z":
            tzname = value
        elif key == "z":
            if value == "z":
                raise ValueError(f"time data {data!r} does not match format {fmt!r}")
            if value == "Z":
                gmtoff = 0
                continue
            z = value
            if z[3] == ":":
                z = z[:3] + z[4:]
                if len(z) > 5:
                    if z[5] != ":":
                        raise ValueError(f"Inconsistent use of : in {value}")
                    z = z[:5] + z[6:]
            gmtoff = int(z[1:3]) * 3600 + int(z[3:5]) * 60 + int(z[5:7] or 0)
            gmtoff_us = int(z[8:].ljust(6, "0"))
            if z[0] == "-":
                gmtoff, gmtoff_us = -gmtoff, -gmtoff_us
    weekday_forms = "a weekday directive ('%A', '%a', '%w', or '%u')."
    if iso_year is not None:
        if julian is not None:
            raise ValueError("Day of the year directive '%j' is not compatible with ISO year "
                             "directive '%G'. Use '%Y' instead.")
        if iso_week is None or weekday is None:
            raise ValueError("ISO year directive '%G' must be used with the ISO week directive '%V' and "
                             + weekday_forms)
    elif iso_week is not None:
        if year is None or weekday is None:
            raise ValueError("ISO week directive '%V' must be used with the ISO year directive '%G' and "
                             + weekday_forms)
        raise ValueError("ISO week directive '%V' is incompatible with the year directive '%Y'. "
                         "Use the ISO year '%G' instead.")
    leap_fix = False
    if year is None:
        leap_fix = month == 2 and day == 29
        year = 1904 if leap_fix else 1900
    ordinal = None
    if iso_year is not None:
        ordinal = date.fromisocalendar(iso_year, iso_week, weekday + 1).toordinal()
    elif julian is None and weekday is not None and week is not None:
        first = date(year, 1, 1).weekday()
        offset = weekday
        if week_start == 6:
            first, offset = (first + 1) % 7, (weekday + 1) % 7
        if week == 0:
            julian = 1 + offset - first
        else:
            julian = 1 + (7 - first) % 7 + 7 * (week - 1) + offset
    if julian is not None:
        ordinal = _ymd2ord(year, 1, 1) + julian - 1
    if ordinal is not None:
        year, month, day = _ord2ymd(ordinal)
    if leap_fix:
        year = 1900
    tz = None
    if gmtoff is not None:
        delta = timedelta(seconds=gmtoff, microseconds=gmtoff_us)
        tz = timezone(delta, tzname) if tzname else timezone(delta)
    return (year, month, day, hour, minute, second, fraction), tz
