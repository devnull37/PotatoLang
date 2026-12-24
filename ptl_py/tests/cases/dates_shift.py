# `datetime` and `timedelta` arithmetic at the limits and with subclasses
from datetime import date, datetime, time, timedelta, timezone

start = datetime(2024, 2, 28, 23, 59, 59, 999999)
for step in (timedelta(microseconds=1), timedelta(days=1), timedelta(days=-60, hours=5), timedelta(weeks=5200), timedelta(0)):
    print(start + step, step + start, start - step, repr(step))
print(datetime.min + timedelta(0), datetime.max - timedelta(0))
for wrong in (lambda: datetime.max + timedelta(microseconds=1), lambda: datetime.min - timedelta(days=1),
              lambda: start + timedelta.max, lambda: start - timedelta.min, lambda: timedelta(days=10 ** 9),
              lambda: timedelta(days=-10 ** 9), lambda: timedelta(days=2 ** 40), lambda: timedelta(days='1'),
              lambda: timedelta.max + timedelta(1), lambda: -timedelta.max - timedelta(2), lambda: start + 1):
    try:
        print(wrong())
    except (OverflowError, TypeError) as error:
        print(type(error).__name__, error)
aware = datetime(2024, 3, 1, tzinfo=timezone(timedelta(hours=4)), fold=1)
later = aware + timedelta(hours=30)
print(later, later.tzinfo is aware.tzinfo, later.fold, aware.fold, later - aware)


class Stamp(datetime):
    made = 0

    def __new__(cls, *args, **kwargs):
        cls.made += 1
        return super().__new__(cls, *args, **kwargs)


class Span(timedelta):
    def twice(self):
        return self + self


stamp = Stamp(2024, 1, 1)
print(type(stamp + timedelta(1)).__name__, stamp + timedelta(1), Stamp.made)
span = Span(hours=2)
print(type(span).__name__, span, type(span.twice()).__name__, span.twice(), start + span, span.days, span.seconds)
print(timedelta(1.5, 0.25), timedelta(True), timedelta(milliseconds=1.0005), timedelta(days=1, seconds=-1))
a, b = start + timedelta(days=3), start + timedelta(days=3)
print(a == b, hash(a) == hash(b), a is b, a > start, {a: 1}[b], a - b, sorted([a, start])[0] is start)
a_dict = timedelta(5) == timedelta(5), hash(timedelta(5)) == hash(timedelta(5)), bool(timedelta(0)), abs(timedelta(-5)), -timedelta(5)
print(a_dict)
print(date(2024, 2, 28) + timedelta(days=2, hours=20), datetime.combine(date(2024, 1, 1), time(3)) + timedelta(minutes=61))
