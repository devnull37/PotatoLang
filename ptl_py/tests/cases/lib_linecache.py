import linecache


def f(x):
    # a comment
    return x


print(repr(linecache.getline(__file__, 1)))
print(repr(linecache.getline(__file__, f.__code__.co_firstlineno)))
print(repr(linecache.getline(__file__, f.__code__.co_firstlineno + 1)))
print(repr(linecache.getline(__file__, 0)), repr(linecache.getline(__file__, -1)), repr(linecache.getline(__file__, 10000)))
print(len(linecache.getlines(__file__)) > 20, linecache.getlines(__file__)[:2])
with open('lc.txt', 'w') as h:
    h.write('one\ntwo\nthree')
print(linecache.getlines('lc.txt'), repr(linecache.getline('lc.txt', 2)))
with open('lc.txt', 'w') as h:
    h.write('uno\ndos, changed\n')
print(repr(linecache.getline('lc.txt', 2)))
linecache.checkcache('lc.txt')
print(repr(linecache.getline('lc.txt', 2)))
linecache.clearcache()
print(linecache.getlines('missing.txt'), repr(linecache.getline('missing.txt', 1)), linecache.getlines('<string>'), linecache.getlines(''))
linecache.checkcache()
import os
os.remove('lc.txt')
