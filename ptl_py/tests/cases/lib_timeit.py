import timeit


class Clock:
    def __init__(self):
        self.t = 0

    def __call__(self):
        self.t += 1
        return self.t


count = []
print(timeit.timeit(lambda: count.append(1), number=5, timer=Clock()), len(count))
print(timeit.timeit('x += 1', setup='x = 0', number=10, timer=Clock()))
ns = {'data': [], 'add': count.append}
print(timeit.timeit('data.append(len(data))\nadd(2)', number=3, globals=ns, timer=Clock()), ns['data'])
print(timeit.repeat('add(3)', number=2, repeat=4, globals=ns, timer=Clock()), count.count(3))
t = timeit.Timer(stmt=lambda: count.append(4), setup=lambda: count.append(0), timer=Clock())
print(t.timeit(3), t.repeat(2, 2), count[-9:])
seen = []
ticks = iter([0, 0.01, 0, 0.05, 0, 0.1, 0, 0.3])
slow = timeit.Timer('pass', timer=lambda: next(ticks))
print(slow.autorange(lambda n, t: seen.append(n)), seen)
for bad in [dict(stmt=1), dict(setup=2)]:
    try:
        timeit.Timer(**bad)
    except ValueError as e:
        print('!', e)
try:
    timeit.Timer('def')
except SyntaxError:
    print('! SyntaxError')
elapsed = timeit.timeit('sum(range(10))', number=100)
print(isinstance(elapsed, float), elapsed >= 0, timeit.default_timer() >= 0)
