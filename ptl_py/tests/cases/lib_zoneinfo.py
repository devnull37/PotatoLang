import copy
import datetime
import zoneinfo
from datetime import timedelta, timezone
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

F = '%Y-%m-%d %H:%M:%S %Z %z'


def show(fn):
    try:
        print(fn())
    except Exception as e:
        print(type(e).__name__, e)


ny = ZoneInfo('America/New_York')
print(ny, repr(ny), ny.key, ny is ZoneInfo('America/New_York'), ZoneInfo.no_cache('UTC') is ZoneInfo('UTC'))
for key in ['/etc/passwd', 'America/../Europe/Paris', '../x', '', 'Foo/Bar', 'america/new_york', './UTC', 5, None]:
    show(lambda: ZoneInfo(key))
show(lambda: issubclass(ZoneInfoNotFoundError, KeyError))

utc = datetime.datetime(2026, 3, 8, 6, 30, tzinfo=timezone.utc)
for name in ['America/New_York', 'America/Los_Angeles', 'Europe/London', 'Europe/Paris', 'Europe/Dublin',
             'Asia/Kolkata', 'Asia/Tokyo', 'Asia/Shanghai', 'Asia/Dubai', 'Australia/Sydney', 'Australia/Lord_Howe',
             'Pacific/Auckland', 'Africa/Casablanca', 'America/Sao_Paulo', 'Asia/Kathmandu', 'America/St_Johns',
             'Europe/Moscow', 'Asia/Tehran', 'Pacific/Apia', 'UTC', 'Etc/GMT+5', 'America/Phoenix', 'Africa/Cairo']:
    z = ZoneInfo(name)
    for moment in [utc, datetime.datetime(1995, 7, 1, 12, tzinfo=timezone.utc),
                   datetime.datetime(2011, 12, 30, 12, tzinfo=timezone.utc),
                   datetime.datetime(2040, 10, 1, 0, tzinfo=timezone.utc)]:
        local = moment.astimezone(z)
        print(name, local.strftime(F), local.isoformat(), local.dst(), local.fold)

print('gap')
gap = datetime.datetime(2026, 3, 8, 2, 30, tzinfo=ny)
for fold in (0, 1):
    t = gap.replace(fold=fold)
    print(t, t.utcoffset(), t.tzname(), t.dst(), t.astimezone(timezone.utc), t.timestamp())
print('overlap')
twice = datetime.datetime(2026, 11, 1, 1, 30, tzinfo=ny)
for fold in (0, 1):
    t = twice.replace(fold=fold)
    print(t, t.tzname(), t.timestamp(), repr(t.astimezone(timezone.utc)))
    print(repr(t.astimezone(timezone.utc).astimezone(ny)))
london = ZoneInfo('Europe/London')
a = datetime.datetime(2026, 10, 25, 1, 30, tzinfo=london)
b = a.astimezone(timezone.utc)
print(a == b, a.replace(fold=1) == b, datetime.datetime(2026, 6, 1, 12, tzinfo=london) == datetime.datetime(2026, 6, 1, 11, tzinfo=timezone.utc))

start = datetime.datetime(2026, 3, 7, 12, tzinfo=ny)
print(start + timedelta(days=1), (start + timedelta(days=1)) - start,
      (start + timedelta(days=1)).astimezone(timezone.utc) - start.astimezone(timezone.utc))
meeting = datetime.datetime(2026, 7, 15, 9, 0, tzinfo=ZoneInfo('America/New_York'))
for city in ['Europe/London', 'Asia/Tokyo', 'Australia/Sydney', 'America/Los_Angeles']:
    print(city, meeting.astimezone(ZoneInfo(city)).strftime('%a %H:%M %Z'))
print(datetime.datetime.fromtimestamp(0, ZoneInfo('Asia/Kolkata')), datetime.datetime.fromtimestamp(1e9, tz=ny))
print(ZoneInfo('UTC').utcoffset(None), ZoneInfo('Asia/Tokyo').utcoffset(None), ZoneInfo('Etc/GMT+5').utcoffset(None),
      ny.utcoffset(None), ZoneInfo('UTC').tzname(None))
print(copy.deepcopy(meeting).tzinfo is ny, repr(meeting))
names = zoneinfo.available_timezones()
print(isinstance(names, set), {'UTC', 'Europe/Berlin', 'Asia/Singapore', 'America/Toronto'} <= names)
