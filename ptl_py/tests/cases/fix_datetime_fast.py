from datetime import date, datetime, timedelta, timezone, time
import datetime as D
def t(f):
    try: print(f())
    except Exception as e: print(type(e).__name__, e)
for n in (1, 59, 60, 365, 366, 1461, 36524, 36525, 146097, 146098, 719163, 730179, 738000, 3652059):
    d = date.fromordinal(n); print(n, d, d.toordinal() == n, d.weekday())
assert all(date.fromordinal(n).toordinal() == n for n in range(1, 3652060, 997))
print(datetime(2024, 2, 28, 23, 59, 59, 999999) + timedelta(microseconds=1), datetime(1, 1, 1) + timedelta(days=3652058))
t(lambda: datetime(1, 1, 1) - timedelta(microseconds=1)); t(lambda: datetime.max + timedelta(microseconds=1))
t(lambda: date.fromordinal(0)); t(lambda: date.fromordinal(3652060))
for a in ((2023, 2, 29), (2024, 13, 1), (0, 1, 1), (10000, 1, 1), (2024, 4, 31), (2024, 1, 1, 24), (2024, 1, 1, 0, 60), (2024, 1, 1, 0, 0, 60), (2024, 1, 1, 0, 0, 0, 10**6), (2024.0, 1, 1), ("2024", 1, 1), (True, True, True)):
    t(lambda: repr(datetime(*a)))
t(lambda: datetime(2024, 1, 1, fold=2)); t(lambda: datetime(2024, 1, 1, tzinfo=5)); t(lambda: datetime(2024, 1, 1, fold=1))
print(repr(timedelta(1, 2, 3, 4, 5, 6, 7)), timedelta(-1, -1), timedelta(days=1.5, seconds=2), timedelta(True), timedelta(hours=10**6))
t(lambda: timedelta(days=10**9)); t(lambda: timedelta(days=10**30)); t(lambda: timedelta(weeks=2**62)); t(lambda: timedelta("1")); t(lambda: timedelta(seconds=10**13))
for x in ("2024-05-06", "2024-05-06T07:08", "2024-05-06 07:08:09", "2024-05-06x07:08:09.5", "2024-05-06T07:08:09.123456", "2024-05-06T07:08:09.1234567", "2024-05-06T07:08:09Z", "2024-05-06T07:08:09+05:30", "20240506T070809", "2024-W10-3", "2024-05-06T", "2024-05-06T07", "2024-05-06T07:0", "2024-05-06T25:00", "2024-02-30", "0000-01-01", "2024-05-06é07:08", "2024-05-06T07:08:09.", "2024/05/06", "", "2024-05-06T07:08:09,25"):
    t(lambda: repr(datetime.fromisoformat(x))); t(lambda: repr(date.fromisoformat(x)))
d = datetime(987, 6, 5, 4, 3, 2, 10)
print(d.isoformat(), d.isoformat(" "), d.isoformat("é"), str(d), d.isoformat(timespec="minutes"), d.isoformat(timespec="milliseconds"), d.date(), d.time())
t(lambda: d.isoformat("ab")); t(lambda: d.isoformat(timespec="x"))
z = datetime(2024, 1, 1, 12, tzinfo=timezone(timedelta(hours=-3, minutes=-30)))
print(z, z.astimezone(timezone.utc), z.timestamp(), z + timedelta(hours=20), z - datetime(2024, 1, 1, tzinfo=timezone.utc))
class Sub(datetime):
    def __new__(cls, *a, **k): return super().__new__(cls, *a, **k)
s = Sub(2024, 1, 31) + timedelta(days=30); print(type(s).__name__, s, s - Sub(2024, 1, 1), hash(s) == hash(datetime(2024, 3, 1)))
print(datetime.fromtimestamp(0, timezone.utc), datetime.fromtimestamp(1e9 + .25, timezone.utc), datetime(1969, 12, 31, 23, 59, 59, tzinfo=timezone.utc).timestamp())
