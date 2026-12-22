"""Time small pieces of code on the engine's clock (virtual in a deterministic sandbox)."""
import itertools
import time

default_number = 1000000
default_repeat = 5
default_timer = time.perf_counter

_TEMPLATE = '''def inner(_it, _timer{init}):
    {setup}
    _t0 = _timer()
    for _i in _it:
        {stmt}
        pass
    _t1 = _timer()
    return _t1 - _t0
'''


class Timer:
    def __init__(self, stmt='pass', setup='pass', timer=default_timer, globals=None):
        self.timer = timer
        namespace = {} if globals is None else globals
        local = {}
        init = ''
        sources = []
        for name, code, indent in (('stmt', stmt, 8), ('setup', setup, 4)):
            if isinstance(code, str):
                compile(code, '<timeit-src>', 'exec')
                sources.append(code.replace('\n', '\n' + ' ' * indent))
            elif callable(code):
                local['_' + name] = code
                init += f', _{name}=_{name}'
                sources.append(f'_{name}()')
            else:
                raise ValueError(f'{name} is neither a string nor callable')
        exec(_TEMPLATE.format(init=init, stmt=sources[0], setup=sources[1]), namespace, local)
        self.inner = local['inner']

    def timeit(self, number=default_number):
        return self.inner(itertools.repeat(None, number), self.timer)

    def repeat(self, repeat=default_repeat, number=default_number):
        return [self.timeit(number) for _ in range(repeat)]

    def autorange(self, callback=None):
        scale = 1
        while True:
            for step in (1, 2, 5):
                number = scale * step
                taken = self.timeit(number)
                if callback:
                    callback(number, taken)
                # a virtual clock may never advance: stop at the default count
                if taken >= 0.2 or number >= default_number:
                    return number, taken
            scale *= 10

    def print_exc(self, file=None):
        import traceback
        traceback.print_exc(file=file)


def timeit(stmt='pass', setup='pass', timer=default_timer, number=default_number, globals=None):
    return Timer(stmt, setup, timer, globals).timeit(number)


def repeat(stmt='pass', setup='pass', timer=default_timer, repeat=default_repeat, number=default_number,
           globals=None):
    return Timer(stmt, setup, timer, globals).repeat(repeat, number)
