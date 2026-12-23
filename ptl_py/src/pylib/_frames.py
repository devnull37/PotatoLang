"""Frame objects of tracebacks, and what else the engine keeps in Python."""


class code:
    def __init__(self, name, filename, line):
        self.co_name = self.co_qualname = name
        self.co_filename = filename
        self.co_firstlineno = line

    def __repr__(self):
        return '<code object %s, file "%s">' % (self.co_name, self.co_filename)


class frame:
    f_back = None
    f_lasti = 0
    f_trace = None

    def __init__(self, name, filename, line):
        self.f_code = code(name, filename, line)
        self.f_lineno = line
        self.f_locals = {}
        self.f_globals = {'__name__': '__main__', '__file__': filename}
        self.f_builtins = {}

    def clear(self):
        pass

    def __repr__(self):
        return '<frame, file %r, line %d, code %s>' % (self.f_code.co_filename, self.f_lineno, self.f_code.co_name)


async def next_or(iterator, default):
    try:
        return await type(iterator).__anext__(iterator)
    except StopAsyncIteration:
        return default
