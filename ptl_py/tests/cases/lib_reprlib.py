import reprlib
from array import array
from collections import deque, OrderedDict


def p(x):
    print(reprlib.repr(x))


p(list(range(100)))
p(tuple(range(10)))
p((1,))
p([])
p({i: str(i) * 3 for i in range(10)})
p({})
p(set(range(20)))
p(set())
p(frozenset('abcdefghij'))
p(frozenset())
p('x' * 100)
p('short')
p(10 ** 60)
p(-12)
p(deque(range(10)))
p(array('i', range(10)))
p(array('d'))
p([[[[[[[[1]]]]]]]])
p({'a': {'b': {'c': {'d': {'e': {'f': {'g': 1}}}}}}})
p(b'y' * 100)
p(3.14159)
p(None)
p(range(10))
p({1, 'a', (2, 3)})

r = reprlib.Repr()
r.maxlist = 2
r.maxstring = 10
r.maxlevel = 2
r.fillvalue = '~'
print(r.repr([1, 2, 3]), r.repr('abcdefghijklmnop'), r.repr([[1, [2, [3]]], 'abcdefghijklmnop']))
r2 = reprlib.Repr(maxdict=1, maxtuple=1, indent=2)
print(r2.repr({'k': (1, 2), 'j': 3}))
print(r2.repr([1, [2, 3], []]))
r3 = reprlib.Repr(indent='....', maxlong=10)
print(r3.repr([10 ** 20, (1,)]))


class Custom(reprlib.Repr):
    def repr_str(self, obj, level):
        return 'S:' + obj[:3]

    def repr_Widget(self, obj, level):
        return 'W'


class Widget:
    pass


class Other:
    def __repr__(self):
        return 'Other(' + 'z' * 50 + ')'


print(Custom().repr(['hello', Widget(), Other()]), aRepr_ok if False else reprlib.aRepr.maxother)


class Node:
    def __init__(self):
        self.children = [self, 1]

    @reprlib.recursive_repr()
    def __repr__(self):
        return 'Node(%r)' % self.children


print(repr(Node()), Node.__repr__.__name__)
od = OrderedDict((i, i) for i in range(3))
print(reprlib.repr(od))
