# Small differences: bool in a width, order of a constant set display, json.dumps with
# default and indent, ExceptionGroup under Exception, set order of displays.
import json
from datetime import date

print(f"{True:5}|{False:>3}|{True}|{True!s:5}|{True:d}|")
print("{:>6}|{:6}|".format(True, False))
a = {100, 1, 50, 2, 1000}
print(a, list({31, 7, 15, 23, 39, 47}))
print({-1, 9, 17, 25, 33}, {8, 16, 24, 0, 40, 48})
print({5, 13, 21, 29, 37, 45, 53, 61, 69, 77, 85, 93})


def f():
    return {100, 1, 50, 2, 1000}


print(f(), set([100, 1, 50, 2, 1000]))
print(json.dumps({"d": date(2024, 1, 2), "l": [1, 2]}, default=lambda o: {"y": o.year, "m": [o.month]}, indent=2))
print(json.dumps([{1, 2}], default=list, indent=4))
print(ExceptionGroup.__mro__[:3] == (ExceptionGroup, BaseExceptionGroup, Exception), issubclass(ExceptionGroup, Exception))
try:
    raise ExceptionGroup("two", [ValueError(1), TypeError(2)])
except Exception as e:
    print(type(e).__name__, e, isinstance(e, BaseException), len(e.exceptions))
