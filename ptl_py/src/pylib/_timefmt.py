"""Calendar time (the sandbox lives in UTC)."""
import time as _time

tzname = ('UTC', 'UTC')
timezone = altzone = daylight = 0
_DAYS = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday']
_MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December']
_FIELDS = ('tm_year', 'tm_mon', 'tm_mday', 'tm_hour', 'tm_min', 'tm_sec', 'tm_wday', 'tm_yday', 'tm_isdst')


class struct_time(tuple):
    __module__ = 'time'
    n_fields = 11
    n_sequence_fields = 9

    def __new__(cls, values):
        values = tuple(values)
        if len(values) < 9:
            raise TypeError(f'time.struct_time() takes an at least 9-sequence ({len(values)}-sequence given)')
        self = tuple.__new__(cls, values[:9])
        self.tm_zone = 'UTC'
        self.tm_gmtoff = 0
        return self

    tm_year = property(lambda self: self[0])
    tm_mon = property(lambda self: self[1])
    tm_mday = property(lambda self: self[2])
    tm_hour = property(lambda self: self[3])
    tm_min = property(lambda self: self[4])
    tm_sec = property(lambda self: self[5])
    tm_wday = property(lambda self: self[6])
    tm_yday = property(lambda self: self[7])
    tm_isdst = property(lambda self: self[8])

    def __repr__(self):
        return 'time.struct_time(' + ', '.join([f'{n}={v}' for n, v in zip(_FIELDS, self)]) + ')'


def _days(year, month, day):
    year -= month <= 2
    era = year // 400
    yoe = year - era * 400
    doy = (153 * (month + (-3 if month > 2 else 9)) + 2) // 5 + day - 1
    return era * 146097 + yoe * 365 + yoe // 4 - yoe // 100 + doy - 719468


def _civil(z):
    z += 719468
    era = z // 146097
    doe = z - era * 146097
    yoe = (doe - doe // 1460 + doe // 36524 - doe // 146096) // 365
    doy = doe - (365 * yoe + yoe // 4 - yoe // 100)
    mp = (5 * doy + 2) // 153
    month = mp + 3 if mp < 10 else mp - 9
    return yoe + era * 400 + (month <= 2), month, doy - (153 * mp + 2) // 5 + 1


def gmtime(secs=None):
    t = int(_time.time() if secs is None else secs // 1)
    days, rest = divmod(t, 86400)
    y, m, d = _civil(days)
    return struct_time((y, m, d, rest // 3600, rest % 3600 // 60, rest % 60, (days + 3) % 7, days - _days(y, 1, 1) + 1, 0))


localtime = gmtime


def mktime(t):
    y, m, d, H, M, S = t[:6]
    y += (m - 1) // 12
    m = (m - 1) % 12 + 1
    return float((_days(y, m, 1) + d - 1) * 86400 + H * 3600 + M * 60 + S)


def _date(t, micro=0):
    from datetime import datetime
    return datetime(t[0], t[1] or 1, t[2] or 1, t[3], t[4], min(t[5], 59), micro)


def strftime(format, t=None):
    if t is None:
        t = gmtime()
    return _date(t).strftime(format.replace('%Z', 'UTC').replace('%z', '+0000'))


def strptime(string, format='%a %b %d %H:%M:%S %Y'):
    from datetime import datetime
    d = datetime.strptime(string, format)
    days = _days(d.year, d.month, d.day)
    return struct_time((d.year, d.month, d.day, d.hour, d.minute, d.second, (days + 3) % 7, days - _days(d.year, 1, 1) + 1, -1))


def asctime(t=None):
    if t is None:
        t = gmtime()
    return '%s %s %2d %02d:%02d:%02d %d' % (_DAYS[t[6]][:3], _MONTHS[t[1] - 1][:3], t[2], t[3], t[4], t[5], t[0])


def ctime(secs=None):
    return asctime(gmtime(secs))


def get_clock_info(name):
    class info:
        implementation = 'virtual'
        monotonic = name != 'time'
        adjustable = name == 'time'
        resolution = 1e-09
    return info
