import atexit


def bye(*args, **kwargs):
    print('bye', args, sorted(kwargs.items()))


def never():
    print('never')


print(atexit.register(bye) is bye)
atexit.register(bye, 1, 2, k='v')
atexit.register(never)
atexit.register(never)
atexit.register(lambda: print('lambda'))


@atexit.register
def decorated():
    print('decorated runs first')


atexit.unregister(never)
atexit.unregister(print)
try:
    atexit.register(5)
except TypeError as e:
    print(e)
atexit._run_exitfuncs()
atexit._run_exitfuncs()
print('end of program')
