"""   Tool that reads data.

    Usage notes:
\tindented with a tab
"""
import argparse
import os


def f():
    """First.

    Second line
    """


def g():
    """
        a
          b
    """


class C:
    """  Summary

    Details."""

    def m(self):
        """one line   """


print(repr(__doc__))
for x in (f, g, C, C.m, C().m):
    print(repr(x.__doc__))
print(__file__.endswith(".py"), os.path.dirname(os.path.abspath(__file__)) != "", __name__)
print(argparse.ArgumentParser(description=__doc__).description.splitlines()[0])
print("__doc__" in globals(), globals()["__doc__"][:4])


def h():
    pass


print(h.__doc__, C.__name__)
