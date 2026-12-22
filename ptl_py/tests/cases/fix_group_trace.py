import traceback


def show(make):
    try:
        make()
    except BaseException as e:
        print(''.join(traceback.format_exception(e)).replace(__file__, 'main.py'))


def flat():
    raise ExceptionGroup('two', [ValueError(1), TypeError('x\ny')])


def chained():
    try:
        1 / 0
    except ZeroDivisionError as e:
        raise ExceptionGroup('outer', [ExceptionGroup('inner', [KeyError('k')]), OSError('z')]) from e


def many():
    raise BaseExceptionGroup('many', [ValueError(i) for i in range(18)])


def inside():
    xs = []
    for i in range(2):
        try:
            try:
                int('q')
            except ValueError:
                raise RuntimeError(i)
        except RuntimeError as e:
            xs.append(e)
    raise ExceptionGroup('kept', xs)


for f in (flat, chained, many, inside):
    show(f)

for make in (lambda: BaseExceptionGroup('a', [ValueError()]), lambda: BaseExceptionGroup('a', [KeyboardInterrupt()]),
             lambda: ExceptionGroup('a', [KeyboardInterrupt()]), lambda: ExceptionGroup('a', [])):
    try:
        print(type(make()).__name__)
    except Exception as e:
        print(type(e).__name__, e)
