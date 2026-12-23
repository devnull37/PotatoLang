"""Property tests, contracts and model checks for plain Python (`potato verify`).

`check(f)` calls `f` with inputs made from its annotations. When it fails, the inputs are made
as small as possible. A finite set of inputs that is small enough is run completely.
The file is plain Python: it runs in CPython too (which has one order of async tasks only)."""
import enum
import random
import sys
import types
import typing
import zlib
from inspect import isasyncgen, iscoroutine, iscoroutinefunction, isgenerator, signature

__all__ = ['assume', 'requires', 'ensures', 'ContractError', 'Between', 'Len', 'Where', 'From',
           'Model', 'Report', 'check', 'needs', 'prove', 'verify']

RUNS = 200
CASES = 5000
ORDERS = 1000         # orders of async tasks that are tried one after the other
STATES = 20000
REAL = 20000          # steps of the real code beside a model
SHRINKS = 1500
_DEPTH = 5
_DRAWS = 5000


class _Discard(BaseException):
    pass


class ContractError(AssertionError):
    pass


def assume(condition):
    """Skip the inputs for which `condition` is false."""
    if not condition:
        raise _Discard


# ---- limits for `Annotated[T, ...]`; `range(...)` and any function that returns a bool work too

class Between:
    def __init__(self, low=None, high=None):
        self.ge, self.le = low, high

    def __repr__(self):
        return 'Between(%r, %r)' % (self.ge, self.le)


class Len:
    def __init__(self, low=0, high=None):
        self.min_length, self.max_length = low, high

    def __repr__(self):
        return 'Len(%r, %r)' % (self.min_length, self.max_length)


class Where:
    def __init__(self, test):
        self.func = test


class From:
    """Make values with `build(...)`; its annotated parameters are the inputs."""

    def __init__(self, build):
        self.build = build


# ---- the tape: every choice of a test case is one whole number, and 0 is the simplest choice

class _Tape:
    proof = False                       # `ptl_prove` has a tape with unknown numbers

    def __init__(self, rng=None, given=(), size=0, consts=None):
        self.rng, self.given, self.size = rng, given, size
        self.consts = consts or {}
        self.made = []
        self.easier = []
        self.bounds = []
        self.ints = []
        self.open = False
        self.depth = 0

    def draw(self, bound, pick, easier=None):
        at = len(self.made)
        if at >= _DRAWS:
            raise _Discard
        if self.rng is None:
            value = max(self.given[at], 0) if at < len(self.given) else 0
            if bound is not None and value >= bound:
                value = bound - 1
        else:
            value = pick(self.rng)
        if bound is None:
            self.open = True
        self.made.append(value)
        self.easier.append(easier)
        self.bounds.append(bound)
        return value

    def below(self, n):
        return self.draw(n, lambda rng: rng.randrange(n)) if n > 1 else 0

    def forget(self, at):
        del self.made[at:], self.easier[at:], self.bounds[at:]


class _Gen:
    """Makes values of one type. `size` is the number of different tapes, or None. `loops`: the
    type contains itself. `ends`: the simplest value has no parts."""

    def __init__(self, make, size=None, parts=(), ends=False):
        self.make, self.size, self.ends = make, size, ends
        self.loops = any([part.loops for part in parts])


def _count(sizes, limit=1 << 40):
    total = 1
    for size in sizes:
        if size is None:
            return None
        total *= size
        if total > limit:
            return None
    return total


# ---- whole numbers: the entry is the distance from the simplest value, then the sign

def _int_gen(low, high):
    if low is not None and high is not None and low > high:
        raise TypeError('no whole number is between %d and %d' % (low, high))
    base = low if low is not None and low > 0 else high if high is not None and high < 0 else 0
    if base == 0:
        both = min(-low if low is not None else 1 << 4096, high if high is not None else 1 << 4096)
        down = high is not None and (low is None or -low > high)
    bound = None if low is None or high is None else high - low + 1

    def decode(entry):
        if base > 0 or low == 0:
            return base + entry
        if base < 0 or high == 0:
            return base - entry
        if entry > 2 * both:
            return both - entry if down else entry - both
        return -(entry // 2) if entry % 2 == 0 else entry // 2 + 1

    def encode(value):
        if base > 0 or low == 0:
            return value - base
        if base < 0 or high == 0:
            return base - value
        if abs(value) > both:
            return abs(value) + both
        return 2 * value - 1 if value > 0 else -2 * value

    def fits(value):
        return (low is None or value >= low) and (high is None or value <= high)

    def pick(tape, rng):
        roll = rng.random()
        if roll < 0.12:
            value = rng.choice((0, 1, -1, 2, low, high, low, high))
        elif roll < 0.27:
            known = tape.consts.get('int')
            value = rng.choice(known) + rng.choice((0, 0, -1, 1)) if known else None
        elif roll < 0.37:
            value = rng.choice(tape.ints) if tape.ints else None
        elif roll < 0.42 and bound is None:
            value = rng.getrandbits(rng.choice((31, 32, 63, 64, 80)))
            value = -value if rng.random() < 0.5 else value
        else:
            value = None
        if value is not None and fits(value):
            return encode(value)
        wide = 4 + 3 * tape.size
        if bound is not None:
            return rng.randrange(bound) if rng.random() < 0.6 else rng.randrange(min(bound, wide))
        return rng.randrange(wide * wide if rng.random() < 0.3 else wide)

    def make(tape):
        if tape.proof:
            return tape.whole(low, high, encode)
        value = decode(tape.draw(bound, lambda rng: pick(tape, rng)))
        tape.ints.append(value)
        return value

    return _Gen(make, bound)


# ---- floats: entry % 3 is the form: whole number, hundredths, or the 64 bits of the number

def _float_gen(low, high, above=None, below=None):
    import struct
    if low is not None and high is not None and low > high:
        raise TypeError('no number is between %r and %r' % (low, high))

    def signed(n):
        return -(n // 2) if n % 2 == 0 else n // 2 + 1

    def zigzag(n):
        return 2 * n - 1 if n > 0 else -2 * n

    def decode(entry):
        kind, n = entry % 3, entry // 3
        if kind == 0:
            return float(signed(n)) if n < 1 << 1000 else 0.0
        if kind == 1:
            return signed(n) / 100 if n < 1 << 1000 else 0.0
        value = struct.unpack('<d', (n & 0xffffffffffffffff).to_bytes(8, 'little'))[0]
        return value if value - value == 0 else 0.0

    def encode(value):
        if value == int(value) and abs(value) < 1e15:
            return 3 * zigzag(int(value))
        if abs(value) < 1e12 and round(value * 100) / 100 == value:
            return 3 * zigzag(round(value * 100)) + 1
        return 3 * int.from_bytes(struct.pack('<d', value), 'little') + 2

    def fits(value):
        return ((low is None or value >= low) and (high is None or value <= high)
                and (above is None or value > above) and (below is None or value < below))

    def clamp(value):
        if fits(value):
            return value
        raise _Discard

    def pick(tape, rng):
        roll = rng.random()
        value = None
        if roll < 0.15:
            value = rng.choice((0.0, 1.0, -1.0, 0.1, 0.5, low, high, low, high))
        elif roll < 0.3:
            known = tape.consts.get('float') or tape.consts.get('int')
            value = float(rng.choice(known)) if known and max(map(abs, known)) < 1e300 else None
        if value is None or not fits(value):
            span = 10.0 ** rng.choice((0, 1, 2, 3, 6)) if rng.random() < 0.9 else 1e18
            a = low if low is not None else above if above is not None else -span
            b = high if high is not None else below if below is not None else span
            if a > b:
                a, b = (a, a + span) if low is not None or above is not None else (b - span, b)
            value = a + (b - a) * rng.random()
            if rng.random() < 0.6:
                near = round(value, rng.choice((0, 1, 2)))
                value = near if fits(near) else value
            if not fits(value):
                value = a if fits(a) else b if fits(b) else (a + b) / 2
        return encode(float(value))

    def easier(entry):
        value = decode(entry)
        found = [encode(float(int(value)))] if abs(value) < 1e300 else [0]
        if abs(value) < 1e12:
            found += [encode(round(value, 1)), encode(round(value, 2))]
        found += [encode(value / 2)]
        step = abs(value) // 2 if abs(value) < 1e15 else 0
        while step >= 1:
            found.append(encode(value - step if value > 0 else value + step))
            step //= 2
        for end in (low, high):
            if end is not None:
                found.append(encode(float(end)))
        return found

    simple = 0.0 if fits(0.0) else next((float(x) for x in (low, high, 1.0) if x is not None and fits(x)), None)
    if simple is None:
        a = above if above is not None else low if low is not None else below - 1
        b = below if below is not None else high if high is not None else a + 1
        simple = (a + b) / 2

    def make(tape):
        entry = tape.draw(None, lambda rng: pick(tape, rng), easier)
        value = decode(entry)
        if entry == 0 and not fits(value):
            return simple
        return clamp(value)

    return _Gen(make)


# ---- text and containers

_LETTERS = 'abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ _-.,:;/\\\'"!?@#$%^&*()+=<>[]{}|~`\n\t\r'
_RARE = '\x00\x7f\u00e9\u00df\u0130\u0660\u200b\u4e2d\U0001f600'


def _char(entry):
    if entry < len(_LETTERS):
        return _LETTERS[entry]
    code = entry - len(_LETTERS)
    return chr(code) if code < 0xd800 or 0xe000 <= code < 0x110000 else 'a'


def _char_entry(char):
    at = _LETTERS.find(char)
    return at if at >= 0 else len(_LETTERS) + ord(char)


def _pick_char(rng):
    roll = rng.random()
    if roll < 0.35:
        return rng.randrange(4)
    if roll < 0.93:
        return rng.randrange(len(_LETTERS))
    return _char_entry(rng.choice(_RARE))


def _items(tape, low, high, add):
    """Call `add()` for each item: a 1 on the tape before an item, a 0 at the end."""
    count = 0
    mean = low + 1 + tape.size * 0.12
    stop = 1.0 / (1.0 + mean)
    while high is None or count < high:
        if tape.proof and count >= max(low, tape.length):
            tape.cut(count)
            break
        if count >= low and not tape.draw(2, lambda rng: int(rng.random() > stop)):
            break
        add()
        count += 1


def _text_gen(low, high, binary=False):
    def make(tape):
        known = tape.consts.get('bytes' if binary else 'str')
        whole = None
        if known and tape.rng is not None and tape.rng.random() < 0.12:
            whole = tape.rng.choice(known)
            if len(whole) < low or (high is not None and len(whole) > high):
                whole = None
        out = []

        if whole is not None:
            for at, char in enumerate(whole):
                if at >= low:
                    tape.draw(2, lambda rng: 1)
                entry = char if binary else _char_entry(char)
                tape.draw(256 if binary else None, lambda rng: entry)
                out.append(entry if binary else _char(entry))
            if len(whole) >= low and (high is None or len(whole) < high):
                tape.draw(2, lambda rng: 0)
            return bytes(out) if binary else ''.join(out)

        def add():
            if binary:
                out.append(tape.below(256))
            else:
                out.append(_char(tape.draw(None, _pick_char)))
        _items(tape, low, high, add)
        return bytes(out) if binary else ''.join(out)
    return _Gen(make)


def _list_gen(item, low, high, build=list, distinct=False):
    size = None
    if item.size is not None and high is not None:
        size = 0
        for n in range(low, high + 1):
            part = _count([item.size] * n)
            if part is None:
                size = None
                break
            size += part

    def make(tape):
        out = []
        if size is None and tape.depth > _DEPTH and low == 0:
            if tape.proof:
                tape.cut()
            return build(out)
        tape.depth += 1

        def add():
            out.append(item.make(tape))
        _items(tape, low, high, add)
        tape.depth -= 1
        value = build(out)
        if distinct and len(value) < low:
            raise _Discard
        return value
    return _Gen(make, size, [item], low == 0)


def _pick_one(arms):
    sizes = [arm.size for arm in arms]
    size = None if None in sizes else sum(sizes)
    plain = [arm for arm in arms if not arm.loops] or [arm for arm in arms if arm.ends] or arms

    def make(tape):
        if size is None and tape.depth > _DEPTH:
            if tape.proof:
                tape.cut()
            return plain[0].make(tape)
        tape.depth += 1
        try:
            return arms[tape.below(len(arms))].make(tape)
        finally:
            tape.depth -= 1
    return _Gen(make, size, arms, any([arm.ends for arm in arms]))


def _choice(values):
    values = list(values)
    if not values:
        raise TypeError('there are no values to choose from')
    return _Gen(lambda tape: values[tape.below(len(values))], len(values))


def _retry(tape, one):
    """The first value of `one()` that no limit and no constructor refuses."""
    for _ in range(50 if tape.rng is not None else 1):
        at, depth = len(tape.made), tape.depth
        try:
            return one()
        except _Discard:
            if tape.rng is None or len(tape.made) >= _DRAWS:
                raise
            tape.forget(at)
            tape.depth = depth
    raise _Discard


def _filtered(gen, test):
    def make(tape):
        def one():
            value = gen.make(tape)
            if not test(value):
                raise _Discard
            return value
        return _retry(tape, one)
    return _Gen(make, gen.size, [gen], gen.ends)


def _shape(func):
    """How to call `func`: the names that go by position, `*args`, `**kwargs` and the defaults."""
    first, star, more, defaults, plain = [], None, None, {}, []
    try:
        params = signature(func).parameters
    except (TypeError, ValueError):
        params = {}
    for name, param in params.items():
        if param.default is not param.empty:
            defaults[name] = param.default
        if param.kind is param.POSITIONAL_ONLY:
            first.append(name)
        elif param.kind is param.VAR_POSITIONAL:
            star, first = name, first + plain
        elif param.kind is param.VAR_KEYWORD:
            more = name
        elif param.kind is not param.KEYWORD_ONLY:
            plain.append(name)
    return first, star, more, defaults


def _call(func, values, shape):
    first, star, more, defaults = shape
    if not first and star is None and more is None:
        return func(**values)
    values = dict(values)
    extra, items = values.pop(more, {}), values.pop(star, ())
    args = [values.pop(name) if name in values else defaults[name] for name in first if name in values or name in defaults]
    return func(*args, *items, **values, **extra)


def _call_gen(build, hints, names, optional=()):
    gens = [(name, _gen(hints[name])) for name in names]
    shape = _shape(build) if build is not dict else ([], None, None, {})
    label = getattr(build, '__name__', 'value')

    def make(tape):
        def one():
            tape.depth += 1
            values = {name: gen.make(tape) for name, gen in gens if name not in optional or tape.below(2)}
            tape.depth -= 1
            try:
                return _call(build, values, shape)
            except (ValueError, ContractError):     # it does not accept these values
                raise _Discard from None
            except Exception as error:
                error._ptl_made = '%s(%s)' % (label, ', '.join(['%s=%s' % (n, _repr(v)) for n, v in values.items()]))
                raise
        return _retry(tape, one)
    sizes = [gen.size if name not in optional or gen.size is None else gen.size + 1 for name, gen in gens]
    return _Gen(make, _count(sizes), [gen for _, gen in gens])


# ---- from an annotation to a generator

_open_types = {}


_ORDER = ('ge', 'gt', 'le', 'lt')
_LENGTH = ('min_length', 'max_length')
_NUMBER = _ORDER + ('multiple_of', 'one_of')


def _join(a, b):
    """Both limits together."""
    out = dict(a)
    for key, value in b.items():
        if key not in out:
            out[key] = value
        elif key in ('ge', 'gt', 'min_length'):
            out[key] = max(out[key], value)
        elif key in ('le', 'lt', 'max_length'):
            out[key] = min(out[key], value)
        else:                       # keep both of these
            out['also'] = out.get('also', []) + [{key: value}]
    return out


def _within(value, limits):
    """Whether `value` agrees with the limits. None has no limits."""
    if value is None or not limits:
        return True
    try:
        size = len(value) if ('min_length' in limits or 'max_length' in limits) and hasattr(value, '__len__') else None
        return (('ge' not in limits or value >= limits['ge']) and ('le' not in limits or value <= limits['le'])
                and ('gt' not in limits or value > limits['gt']) and ('lt' not in limits or value < limits['lt'])
                and ('one_of' not in limits or value in limits['one_of'])
                and ('multiple_of' not in limits or value % limits['multiple_of'] == 0)
                and (size is None or size >= limits.get('min_length', 0))
                and (size is None or 'max_length' not in limits or size <= limits['max_length'])
                and all([_within(value, more) for more in limits.get('also', ())]))
    except TypeError:
        return False


def _limits(metadata):
    """The limits in `Annotated` metadata, by the attribute names that most libraries use."""
    found, tests, build = {}, [], None
    for item in metadata:
        if isinstance(item, range):
            if item.step == 1:
                found = _join(found, {'ge': item.start, 'le': item.stop - 1})
            else:
                found = _join(found, {'one_of': item})
            continue
        if isinstance(item, From):
            build = item.build
            continue
        known = False
        for key in _ORDER + _LENGTH + ('multiple_of',):
            value = getattr(item, key, None)
            if value is not None and not callable(value):
                known = True
                if value not in (float('inf'), float('-inf')):
                    found = _join(found, {key: value})
        if known or isinstance(item, (Between, Len)):
            continue
        test = item if callable(item) else getattr(item, 'func', item)
        if callable(test):
            tests.append(test)
        elif not isinstance(item, str):
            raise TypeError('cannot use %r as a limit' % (item,))
    return found, tests, build


def _useful(kind):
    """The limits that have a meaning for a type; None: ask its parts."""
    while isinstance(kind, (typing.TypeAliasType, typing.NewType)):
        kind = kind.__value__ if isinstance(kind, typing.TypeAliasType) else kind.__supertype__
    origin = typing.get_origin(kind)
    if origin in (typing.Annotated, typing.Union, types.UnionType) or type(kind).__name__ == 'TypeVar':
        return None
    if origin is typing.Literal:
        return _NUMBER + _LENGTH
    base = origin or kind
    where = (getattr(base, '__module__', ''), getattr(base, '__name__', ''))
    if base in (int, float) or where in (('decimal', 'Decimal'), ('fractions', 'Fraction')):
        return _NUMBER
    if where[0] == 'datetime':
        return _ORDER
    if base in (str, bytes, bytearray, list, set, frozenset, dict) or where[0] in ('collections.abc', 'collections', 'typing'):
        return _LENGTH
    if base is tuple:
        args = typing.get_args(kind)
        return _LENGTH if not args or Ellipsis in args else ()
    return ()


def _only(limits, kind):
    """The part of `limits` that has a meaning for `kind`."""
    useful = _useful(kind)
    if useful is None:
        return limits
    out = {key: value for key, value in limits.items() if key in useful}
    also = [more for more in limits.get('also', ()) if all([key in useful for key in more])]
    return {**out, 'also': also} if also else out


def _params(func):
    """The annotated parameters of `func`: [(name, annotation)]; a default makes one optional."""
    inner, given = func, set()
    while type(inner).__name__ == 'partial':
        given.update(inner.keywords)        # these have their value
        inner = inner.func
    try:
        hints = typing.get_type_hints(inner if hasattr(inner, '__code__') else type(inner).__call__, include_extras=True)
    except NameError as error:
        raise TypeError('cannot read the annotations: %s' % error) from None
    out = []
    for name, param in signature(func).parameters.items():
        if name in given:
            continue
        if param.kind in (param.VAR_POSITIONAL, param.VAR_KEYWORD):
            kind = hints.get(name)
            if name not in hints or type(kind).__name__ in ('ParamSpecArgs', 'ParamSpecKwargs'):
                continue                # stays empty
            if param.kind is param.VAR_POSITIONAL:
                out.append((name, tuple[kind, ...]))
            else:
                out.append((name, _named_gen(kind, set(signature(func).parameters))))
            continue
        if name not in hints:
            if param.default is not param.empty:
                continue
            raise TypeError('parameter `%s` needs an annotation, like `%s: int`' % (name, name))
        out.append((name, hints[name]))
    return out


def _named_gen(kind, taken):
    """Values for `**kwargs`: short names that are not parameters."""
    if typing.get_origin(kind) is typing.Unpack:
        return _gen(typing.get_args(kind)[0])
    names = _list_gen(_choice('abcdefghijklmnopqrstuvwxyz_'), 1, 6, ''.join)
    value = _gen(kind)
    item = _Gen(lambda tape: (names.make(tape), value.make(tape)), None, [value])
    return _list_gen(item, 0, None, lambda pairs: {name: x for name, x in pairs if name not in taken})


def _gen(kind):
    if isinstance(kind, _Gen):
        return kind
    try:
        known = _open_types.get(kind)
    except TypeError:
        known = None
    if known is not None:
        return known
    cell = _Gen(None, None)          # a type that contains itself finds this one
    cell.loops = True
    cell.make = lambda tape: cell.real.make(tape)
    try:
        _open_types[kind] = cell
    except TypeError:
        return _make_gen(kind)
    try:
        real = cell.real = _make_gen(kind)
    finally:
        del _open_types[kind]
    return real


def _make_gen(kind, limits=None):
    limits = limits or {}
    if isinstance(kind, typing.TypeAliasType):
        return _make_gen(kind.__value__, limits)
    if isinstance(kind, typing.NewType):
        return _make_gen(kind.__supertype__, limits)
    if type(kind).__name__ == 'TypeVar':
        gen = _make_gen(kind.__bound__ or (kind.__constraints__ or (int,))[0], limits)
        gen = _Gen(gen.make, None, [gen], gen.ends)        # one of the types that it stands for
        return gen if kind.__bound__ else _one_type(gen, 'the type `%s` can be %s' % (kind.__name__, 'one of %d types' % len(kind.__constraints__) if kind.__constraints__ else 'any type'))
    origin, args = typing.get_origin(kind), typing.get_args(kind)
    if origin is typing.Annotated:
        found, tests, build = _limits(kind.__metadata__)
        if build is not None:
            gen = _call_gen(build, dict(_params(build)), [name for name, _ in _params(build)])
        else:
            gen = _make_gen(kind.__origin__, _join(limits, found))
        for test in tests:
            gen = _filtered(gen, test)
        return gen
    if limits:
        lost = [key for key in limits if key not in _only(limits, kind)]
        if lost:
            raise TypeError('the limit `%s` has no meaning for %s; use Where(...)' % (lost[0], _kind_name(kind)))
        if 'also' in limits or 'one_of' in limits or (kind is not int and origin not in (typing.Union, types.UnionType)):
            # what the type cannot make directly works as a filter
            return _filtered(_base_gen(kind, origin, args, limits), lambda value: _within(value, limits))
    return _base_gen(kind, origin, args, limits)


def _one_type(gen, why):
    """Values of one type for something that can have others: enough for tests, but a proof says so."""
    def make(tape):
        if tape.proof:
            tape.way.stop(why)
        return gen.make(tape)
    return _Gen(make, gen.size, [gen], gen.ends)


def _any_item(args, kind, usual=int):
    return _gen(args[0]) if args else _one_type(_gen(usual), 'the items of `%s` can have any type' % kind)


def _whole(x):
    return None if x is None else int(x // 1)


def _whole_limits(limits, scale=1):
    """The lowest and the highest whole number `n` for which `n / scale` agrees with the limits."""
    low = [-_whole(-limits['ge'] * scale)] if 'ge' in limits else []
    high = [_whole(limits['le'] * scale)] if 'le' in limits else []
    if 'gt' in limits:
        low.append(_whole(limits['gt'] * scale) + 1)
    if 'lt' in limits:
        high.append(-_whole(-limits['lt'] * scale) - 1)
    return max(low) if low else None, min(high) if high else None


def _base_gen(kind, origin, args, limits):
    low, high = limits.get('ge'), limits.get('le')
    above, below = limits.get('gt'), limits.get('lt')
    least, most = limits.get('min_length') or 0, limits.get('max_length')
    if kind is None or kind is type(None):
        return _Gen(lambda tape: None, 1)
    if kind is bool:
        return _Gen(lambda tape: bool(tape.below(2)), 2)
    if kind is int:
        if 'one_of' in limits:
            some = limits['one_of']
            if not len(some):
                raise TypeError('there are no values to choose from')
            inner = _int_gen(0, len(some) - 1)
            return _Gen(lambda tape: some[inner.make(tape)], inner.size)
        low, high = _whole_limits(limits)
        step = limits.get('multiple_of')
        if step:
            inner = _int_gen(None if low is None else -(-low // step), None if high is None else high // step)
            return _Gen(lambda tape: inner.make(tape) * step, inner.size)
        return _int_gen(low, high)
    if kind is float:
        step = limits.get('multiple_of')
        if step:
            inner = _int_gen(*_whole_limits({key: limits[key] / step for key in _ORDER if key in limits}))
            return _Gen(lambda tape: inner.make(tape) * float(step), inner.size)
        return _float_gen(low, high, above, below)
    if kind is complex:
        part = _float_gen(None, None)
        return _Gen(lambda tape: complex(part.make(tape), part.make(tape)))
    if kind is str:
        return _text_gen(least, most)
    if kind in (bytes, bytearray):
        inner = _text_gen(least, most, True)
        return inner if kind is bytes else _Gen(lambda tape: bytearray(inner.make(tape)))
    if kind is typing.Any or kind is object:
        return _pick_one([_gen(None), _gen(bool), _gen(int), _gen(str), _gen(float)])
    if origin is typing.Literal:
        return _choice(args)
    if origin is typing.Union or origin is types.UnionType:
        arms = sorted(args, key=lambda arm: arm is not type(None))
        for key in limits:
            if key != 'also' and not any([key in _only(limits, arm) for arm in arms]):
                raise TypeError('the limit `%s` has no meaning for %s; use Where(...)' % (key, _kind_name(kind)))
        return _pick_one([_make_gen(arm, _only(limits, arm)) if limits else _gen(arm) for arm in arms])
    base = origin or kind
    if base is tuple:
        if not args and kind is not tuple:
            return _Gen(lambda tape: (), 1)
        if not args or (len(args) == 2 and args[1] is Ellipsis):
            return _list_gen(_any_item(args, 'tuple'), least, most, tuple)
        gens = [_gen(arg) for arg in args]
        return _Gen(lambda tape: tuple([gen.make(tape) for gen in gens]), _count([gen.size for gen in gens]), gens)
    name = getattr(base, '__name__', '')
    module = getattr(base, '__module__', '')
    if base in (list, set, frozenset) or (module in ('collections.abc', 'collections', 'typing') and name in _LISTS):
        build = base if base in (list, set, frozenset) else _LISTS[name]
        if name == 'deque':
            from collections import deque as build
        gen = _list_gen(_any_item(args, name), least, most, build, build in (set, frozenset))
        return gen if build is base or name == 'deque' else _one_type(gen, 'a value of type `%s` can have other classes' % name)
    if base is dict or (module in ('collections.abc', 'typing') and name in ('Mapping', 'MutableMapping')):
        pair = [_any_item(args, 'dict', str), _any_item(args[1:], 'dict')]
        item = _Gen(lambda tape: (pair[0].make(tape), pair[1].make(tape)), _count([pair[0].size, pair[1].size]), pair)
        gen = _list_gen(item, least, most, dict, True)
        return gen if base is dict else _one_type(gen, 'a value of type `%s` can have other classes' % name)
    if isinstance(kind, type):
        found = _class_gen(kind, limits)
        if found is not None:
            return found
    raise TypeError('cannot make values for the annotation %s; use Annotated[..., From(build)]' % (name or kind,))


_LISTS = {'Sequence': list, 'MutableSequence': list, 'Iterable': list, 'Collection': list, 'Iterator': iter,
          'Set': frozenset, 'AbstractSet': frozenset, 'MutableSet': set, 'deque': list}


_MARKS = [getattr(typing, mark) for mark in ('Required', 'NotRequired', 'ReadOnly') if hasattr(typing, mark)]


def _bare(hint):
    while typing.get_origin(hint) in _MARKS:
        hint = typing.get_args(hint)[0]
    return hint


def _class_gen(kind, limits):
    if issubclass(kind, enum.Flag):
        parts = list(kind)

        def flags(tape):
            value = kind(0)
            for part in parts:
                if tape.below(2):
                    value |= part
            return value
        return _Gen(flags, _count([2] * len(parts)))
    if issubclass(kind, enum.Enum):
        return _choice(kind)
    if typing.is_typeddict(kind):
        hints = typing.get_type_hints(kind, include_extras=True)
        return _call_gen(dict, {name: _bare(hint) for name, hint in hints.items()}, list(hints),
                         [name for name in hints if name not in kind.__required_keys__])
    if hasattr(kind, '_fields') and issubclass(kind, tuple):
        hints = typing.get_type_hints(kind, include_extras=True)
        return _call_gen(kind, {name: hints[name] if name in hints else _one_type(_gen(int), 'the field `%s` can have any type' % name) for name in kind._fields}, kind._fields)
    if hasattr(kind, '__dataclass_fields__'):
        from dataclasses import InitVar
        hints = typing.get_type_hints(kind, include_extras=True)
        names = [f.name for f in kind.__dataclass_fields__.values() if f.init
                 and hints[f.name] is not typing.ClassVar and typing.get_origin(hints[f.name]) is not typing.ClassVar]
        return _call_gen(kind, {name: hints[name].type if isinstance(hints[name], InitVar) else hints[name]
                                for name in names}, names)
    where = (kind.__module__, kind.__name__)
    if where == ('decimal', 'Decimal'):
        some = []
        for scale in (100, 1, 10 ** 4, 10 ** 9):        # mostly like money, some with more digits
            try:
                some.append((scale, _int_gen(*_whole_limits(limits, scale))))
            except TypeError:
                if scale == 10 ** 9 and not some:
                    raise

        def decimal(tape):
            scale, whole = some[tape.below(len(some))]
            return kind(whole.make(tape)) / scale
        return _Gen(decimal)
    if where == ('fractions', 'Fraction'):
        ends = [limits.get('ge', limits.get('gt')), limits.get('le', limits.get('lt'))]
        top, bottom, part = _int_gen(None, None), _int_gen(1, None), _int_gen(0, None)
        if None in ends:                # a distance from the one limit, or any number
            if ends == [None, None]:
                return _Gen(lambda tape: kind(top.make(tape), bottom.make(tape)))
            sign = 1 if ends[1] is None else -1
            start = kind(ends[0] if ends[1] is None else ends[1])
            return _Gen(lambda tape: start + sign * kind(part.make(tape), bottom.make(tape)))

        def between(tape):
            whole = bottom.make(tape)
            return ends[0] + (kind(ends[1]) - ends[0]) * kind(part.make(tape) % (whole + 1), whole)
        return _Gen(between)
    if where[0] == 'datetime':
        import datetime
        start = datetime.date(2000, 1, 1).toordinal()       # the simplest day
        first, last = -10957, 36524                         # 1970 to 2099
        ends = [limits.get('ge', limits.get('gt')), limits.get('le', limits.get('lt'))]
        if where[1] in ('date', 'datetime'):
            if ends[0] is not None:
                first = ends[0].toordinal() - start
                last = max(last, first + 3650) if ends[1] is None else last
            if ends[1] is not None:
                last = ends[1].toordinal() - start
                first = min(first, last - 3650) if ends[0] is None else first
        day = _int_gen(max(first, 1 - start), min(last, datetime.date.max.toordinal() - start))
        seconds = [0, 86399]
        if where[1] == 'time':
            for at, end in enumerate(ends):
                if end is not None:
                    seconds[at] = end.hour * 3600 + end.minute * 60 + end.second
        second, micro = _int_gen(*seconds), _int_gen(0, 999999)
        part = lambda tape: datetime.timedelta(microseconds=micro.make(tape) if tape.below(2) else 0)
        date = lambda tape: datetime.date.fromordinal(start + day.make(tape))
        time = lambda tape: (datetime.datetime.min + datetime.timedelta(seconds=second.make(tape)) + part(tape)).time()
        if where[1] == 'date':
            return _Gen(date, day.size if None not in ends else None)
        if where[1] == 'time':
            return _Gen(time)
        if where[1] == 'datetime':
            zone = next((end.tzinfo for end in ends if end is not None), None)
            return _Gen(lambda tape: datetime.datetime.combine(date(tape), time(tape), zone))
        if where[1] == 'timedelta':
            most = 86400 * 10000
            near = [None if end is None else end // datetime.timedelta(seconds=1) for end in ends]
            if near == [None, None]:
                near = [-most, most]
            seconds = _int_gen(near[0] if near[0] is not None else near[1] - most,
                               near[1] if near[1] is not None else near[0] + most)
            return _Gen(lambda tape: kind(seconds=seconds.make(tape)) + part(tape))
    init = kind.__init__
    if isinstance(init, types.FunctionType):
        hints = dict(_params_of_init(init))
        gen = _call_gen(kind, hints, list(hints))
        lost = [name for at, name in enumerate(signature(init).parameters) if at and name not in hints]
        return _one_type(gen, 'the parameter `%s` of `%s` has no annotation' % (lost[0], kind.__name__)) if lost else gen
    return None


def _params_of_init(init):
    hints = typing.get_type_hints(init, include_extras=True)
    for at, (name, param) in enumerate(signature(init).parameters.items()):
        if at == 0 or param.kind in (param.VAR_POSITIONAL, param.VAR_KEYWORD):
            continue
        if name in hints:
            yield name, hints[name]
        elif param.default is param.empty:
            raise TypeError('parameter `%s` of `__init__` needs an annotation' % name)


# ---- contracts

class _Contract:
    def __init__(self, func):
        self.func = func
        self.before, self.after = [], []
        params = signature(func).parameters
        self.names = list(params)
        self.defaults = {name: param.default for name, param in params.items() if param.default is not param.empty}
        self.rest = {name: () if param.kind is param.VAR_POSITIONAL else {} for name, param in params.items()
                     if param.kind in (param.VAR_POSITIONAL, param.VAR_KEYWORD)}
        self.plain = not self.rest and not any([param.kind in (param.POSITIONAL_ONLY, param.KEYWORD_ONLY)
                                                for param in params.values()])

    def bind(self, args, kwargs):
        if self.plain and len(args) <= len(self.names):
            found = dict(self.defaults)
            found.update(zip(self.names, args))
            found.update(kwargs)
            if len(found) == len(self.names):
                return found
        bound = signature(self.func).bind(*args, **kwargs)      # a wrong call gives its TypeError here
        bound.apply_defaults()
        return dict(bound.arguments)

    def rule(self, test, message, result=False):
        """A condition with the names of the values that it takes; `None` for all of them."""
        names, known = [], self.names + ['result'] * result
        for name, param in signature(test).parameters.items():
            if param.kind is param.VAR_KEYWORD:
                if name not in known:
                    names = None
                    break
            elif name not in known:
                if param.default is not param.empty or param.kind is param.VAR_POSITIONAL:
                    continue
                raise TypeError('`%s` in a condition of %s is not a parameter of it' % (name, self.func.__name__))
            names.append(name)
        return test, names, message

    def holds(self, rule, values):
        test, names, _ = rule
        return test(**values) if names is None else test(**{name: values[name] for name in names})

    def test(self, kind, rules, values):
        for rule in rules:
            if not self.holds(rule, values):
                test, _, text = rule
                what = text or getattr(test, '__name__', '<lambda>')
                line = getattr(getattr(test, '__code__', None), 'co_firstlineno', 0)
                if what == '<lambda>':
                    what = 'the condition in line %d is false' % line
                raise ContractError('%s of %s: %s' % (kind, self.func.__name__, what))


def _contract(func):
    known = getattr(func, '__contract__', None)
    if known is not None:
        return func, known
    contract = _Contract(func)
    if iscoroutinefunction(func):
        async def wrapper(*args, **kwargs):
            values = contract.bind(args, kwargs)
            contract.test('requires', contract.before, values)
            values['result'] = result = await func(*args, **kwargs)
            contract.test('ensures', contract.after, values)
            return result
    else:
        def wrapper(*args, **kwargs):
            values = contract.bind(args, kwargs)
            contract.test('requires', contract.before, values)
            values['result'] = result = func(*args, **kwargs)
            contract.test('ensures', contract.after, values)
            return result
    from functools import update_wrapper
    update_wrapper(wrapper, func)
    wrapper.__contract__ = contract
    return wrapper, contract


def requires(test, message=None):
    """The caller must make `test(...)` true. Its parameters are parameters of the function, by name."""
    def add(func):
        func, contract = _contract(func)
        contract.before.insert(0, contract.rule(test, message))
        return func
    return add


def ensures(test, message=None):
    """The function must make `test(result, ...)` true. Parameters are found by name."""
    def add(func):
        func, contract = _contract(func)
        contract.after.insert(0, contract.rule(test, message, True))
        return func
    return add


def needs(*things):
    """What a function and all that it calls can touch at most, such as 'files' or 'network'. `potato effects`
    reads the code and says where it does more; a run does not look at it."""
    if things and not all([isinstance(thing, str) for thing in things]):
        raise TypeError("write `@needs()` or `@needs('files')`")

    def add(func):
        func.__needs__ = things
        return func
    return add


def _fits(value, kind, limits=None):
    """Whether `value` agrees with an annotation. An annotation that is not known agrees."""
    if isinstance(kind, typing.TypeAliasType):
        return _fits(value, kind.__value__, limits)
    if isinstance(kind, typing.NewType):
        return _fits(value, kind.__supertype__, limits)
    if kind is None:
        return value is None
    origin, args = typing.get_origin(kind), typing.get_args(kind)
    if origin is typing.Annotated:
        found, tests, _ = _limits(kind.__metadata__)
        return _fits(value, kind.__origin__, _join(limits or {}, found)) and all([test(value) for test in tests])
    if origin is typing.Union or origin is types.UnionType:
        return any([_fits(value, arg, limits) for arg in args])
    if limits and not _within(value, limits):
        return False
    if origin is typing.Literal:
        return any(value == arg and type(value) is type(arg) for arg in args)
    if origin is tuple:
        if len(args) == 2 and args[1] is Ellipsis:
            return isinstance(value, tuple) and all(_fits(x, args[0]) for x in value)
        return isinstance(value, tuple) and len(value) == len(args) and all(map(_fits, value, args))
    if origin in (list, set, frozenset):
        return isinstance(value, origin) and all(_fits(x, args[0]) for x in value)
    if origin is dict:
        return isinstance(value, dict) and all(_fits(k, args[0]) and _fits(v, args[1]) for k, v in value.items())
    if kind is float:
        return isinstance(value, (int, float))
    if kind is complex:
        return isinstance(value, (int, float, complex))
    if kind is typing.Any or not isinstance(kind, type) or typing.is_typeddict(kind) or getattr(kind, '_is_protocol', False):
        return True
    return isinstance(value, kind)


# ---- one test: run cases, then make the failing one small

class Report:
    """The result of one check. `bool(report)` is True when nothing failed."""

    def __init__(self, name, kind):
        self.name, self.kind = name, kind
        self.status = 'passed'       # passed, exhaustive, failed or error; from `prove`: proved, bounded, unproved or failed
        self.cases = self.skipped = self.shrinks = self.states = self.moves = self.ordered = self.real = 0
        self.inputs, self.error, self.where = [], None, None
        self.replay = self.output = self.note = None
        self.trace = []
        self.proof = None            # what a proof showed, or why there is none
        self.ends = True             # False: the proof does not know that every loop ends

    def __bool__(self):
        return self.status in ('passed', 'exhaustive', 'proved')

    def count(self):
        if self.status == 'proved':
            return 'proved for every input' + ('' if self.ends else ', if the loops end')
        if self.status == 'bounded':
            return 'proved for ' + self.proof
        if self.status == 'unproved':
            return 'not proved: ' + self.proof
        if self.states:
            text = '%d states, %d moves' % (self.states, self.moves)
            text += ', the real code agrees' if self.real else ''
            return 'all ' + text if self.status == 'exhaustive' else text
        if self.kind == 'test' and self.cases <= 1:
            return '1 run'
        what = 'schedules' if self.kind == 'schedule' else 'cases'
        if self.ordered and self.status != 'exhaustive':
            return '%d %s in order and %d random' % (self.ordered, what, self.cases - self.ordered)
        if self.status == 'exhaustive':
            return 'all %d %s' % (self.cases, what if self.cases != 1 else what[:-1])
        return '%d %s' % (self.cases, 'random ' + what)

    def __str__(self):
        if self.status in ('bounded', 'unproved'):
            return '%s: %s' % (self.name, self.count())
        if self:
            return '%s: ok, %s%s' % (self.name, self.count(), '; ' + self.note if self.note else '')
        lines = ['%s: %s' % (self.name, self.status)]
        if self.trace:
            lines += ['  %s' % step for step in self.trace]
        lines += ['  %s = %s' % pair for pair in self.inputs]
        if self.error:
            lines.append('  %s%s' % (self.error, ' (%s)' % self.where if self.where else ''))
        if self.note:
            lines.append('  ' + self.note)
        return '\n'.join(lines)

    __repr__ = __str__

    def json(self):
        out = {'name': self.name, 'kind': self.kind, 'status': self.status, 'cases': self.cases}
        for key in ('skipped', 'shrinks', 'states', 'moves', 'real', 'error', 'where', 'replay', 'output', 'note', 'trace', 'proof'):
            if getattr(self, key):
                out[key] = getattr(self, key)
        if self.inputs:
            out['inputs'] = [list(pair) for pair in self.inputs]
        out['count'] = self.count()
        return out


class _Quiet:
    """Takes the output of a test case and keeps the start of it."""

    def __init__(self):
        self.parts, self.room = [], 2000
        self.encoding, self.closed = 'utf-8', False

    def write(self, text):
        if self.room > 0:
            self.parts.append(text[:self.room])
            self.room -= len(text)
        return len(text)

    def writelines(self, lines):
        for line in lines:
            self.write(line)

    def flush(self):
        pass

    def isatty(self):
        return False

    def readable(self):
        return False

    def writable(self):
        return True


def _place(error):
    """`file:line` of the last frame outside this file."""
    found = None
    walk = error.__traceback__
    while walk is not None:
        name = walk.tb_frame.f_code.co_filename
        if 'ptl_verify' not in name and not name.startswith('<frozen'):
            found = '%s:%d' % (name.replace('\\', '/').rsplit('/', 1)[-1], walk.tb_lineno)
        walk = walk.tb_next
    return found


class _False(Exception):
    pass


def _is_false(value):
    """False, and the False of NumPy. A property can give None or any other value."""
    return value is False or (type(value).__name__ in ('bool', 'bool_') and not value)


async def _drain(items):
    async for _ in items:
        pass


class _Case:
    """Runs `func` with the values of a tape."""

    def __init__(self, func, name=''):
        self.func = func
        self.shape = _shape(func)
        self.contract = getattr(func, '__contract__', None)
        self.no_false = self.contract is None or name.startswith('prop_')
        self.is_async = iscoroutinefunction(func)
        self.params = [(name, _gen(kind)) for name, kind in _params(func)]
        self.result = None
        self.fits_result = False
        if self.contract is not None:
            hints = typing.get_type_hints(self.contract.func, include_extras=True)
            self.fits_result = 'return' in hints
            self.result = hints.get('return')
        self.order = None

    def size(self):
        return _count([gen.size for _, gen in self.params])

    def empty(self):
        """A note about a parameter without an annotation that keeps its default or stays empty, or None."""
        made = [name for name, _ in self.params]
        lost = ['`%s%s` stays empty' % (mark, name) for mark, name in zip(('*', '**'), self.shape[1:3]) if name and name not in made]
        lost += ['`%s` keeps its default' % name for name in self.shape[3] if name not in made]
        return lost[0] + ': it has no annotation' if lost and self.kind() != 'test' else None

    def kind(self):
        if self.contract is not None:
            return 'contract'
        return 'property' if self.params else 'schedule' if self.is_async and self.has_orders() else 'test'

    def has_orders(self):
        """Whether this Python lets us choose the order of tasks. CPython has only one."""
        import asyncio
        return hasattr(asyncio, '_choose')

    def values(self, tape, out=None):
        out = {} if out is None else out
        for name, gen in self.params:
            tape.depth = 0
            try:
                out[name] = gen.make(tape)
            except Exception as error:
                out[name] = _Text(getattr(error, '_ptl_made', '(not made)'))
                raise
        return out

    def run(self, tape, show=None):
        """The exception of this case, or None. `_Discard` goes to the caller."""
        random.seed(0)
        values = {}
        try:
            try:
                self.values(tape, values)
            finally:
                if show is not None:
                    show.extend((name, _repr(value)) for name, value in values.items())
            if self.contract is not None:
                full = {**self.contract.rest, **self.contract.defaults, **values}
                for rule in self.contract.before:
                    if not self.contract.holds(rule, full):
                        raise _Discard
            result = _call(self.func, values, self.shape)
            if iscoroutine(result):
                self.is_async = True
                result = self.run_async(tape, result)
            if isgenerator(result) or isasyncgen(result):
                if self.contract is None:
                    raise TypeError('the test gives a generator, so its body did not run: use no `yield` in a test')
                if isgenerator(result):
                    for _ in result:
                        pass
                else:
                    self.run_async(tape, _drain(result))
            if self.no_false and _is_false(result):
                raise _False
            if self.fits_result and not _fits(result, self.result):
                raise ContractError('the result %s does not agree with the annotation %s'
                                    % (_repr(result), _kind_name(self.result)))
        except _Discard:
            raise
        except BaseExceptionGroup as group:
            if group.split(_Discard)[1] is None:
                raise _Discard from None
            return group
        except (Exception, SystemExit, KeyboardInterrupt) as error:
            return error
        return None

    def run_async(self, tape, coroutine):
        import asyncio
        self.order = order = []

        def choose(names):
            at = tape.below(len(names))
            order.append(names[at])
            return at
        if not self.has_orders():
            return asyncio.run(coroutine)
        before = asyncio._choose
        asyncio._choose, asyncio._task_count = choose, 0
        try:
            return asyncio.run(coroutine)
        finally:
            asyncio._choose = before


class _Text:
    def __init__(self, text):
        self.text = text

    def __repr__(self):
        return self.text


def _repr(value):
    try:
        text = repr(value)
    except Exception as error:
        return '<repr failed: %s>' % type(error).__name__
    return text if len(text) <= 1000 else text[:1000] + '...'


def _kind_name(kind):
    return kind.__name__ if isinstance(kind, type) and not typing.get_args(kind) else str(kind).replace('typing.', '')


def _message(error):
    if isinstance(error, _False):
        return 'returned False'
    text = str(error)
    return '%s: %s' % (type(error).__name__, text) if text else type(error).__name__


def _same(a, b):
    return type(a) is type(b) and _place(a) == _place(b)


def _shrink(case, tape, error, report, found_one=None):
    """A shorter or smaller tape that fails in the same way."""
    best, easier = tape.made, tape.easier
    tried = set()
    probes = 0

    def attempt(entries):
        nonlocal best, easier, error, probes
        key = tuple(entries)
        if key in tried or probes >= SHRINKS:
            return False
        tried.add(key)
        probes += 1
        trial = _Tape(given=entries)
        try:
            found = case.run(trial)
        except _Discard:
            return False
        made = trial.made
        if found is None or not _same(found, error):
            return False
        if (len(made), made) >= (len(best), best):
            return False
        best, easier, error = made, trial.easier, found
        if found_one is not None:
            found_one(best)
        report.shrinks += 1
        return True

    while probes < SHRINKS:
        before = best
        for size in (16, 8, 4, 3, 2, 1):
            at = len(best) - size
            while at >= 0:
                if not attempt(best[:at] + best[at + size:]):
                    at -= 1
                else:
                    at = min(at, len(best) - size)
        for size in (8, 4, 2):
            for at in range(0, len(best) - size + 1):
                if any(best[at:at + size]):
                    attempt(best[:at] + [0] * size + best[at + size:])
        at = 0
        while at < len(best):
            _smaller(best[at], lambda n: at < len(best) and attempt(best[:at] + [n] + best[at + 1:]),
                     easier[at])
            at += 1
        for value in sorted(set(best)):
            if value and best.count(value) > 1:
                same = [at for at, x in enumerate(best) if x == value]
                _smaller(value, lambda n: attempt([n if at in same else x for at, x in enumerate(best)]), None)
        at = 0
        while at < len(best) - 3:           # two numbers of a list become their sum
            head, a, b, tail = best[:at + 1], best[at + 1], best[at + 3], best[at + 4:]
            if not (best[at] == best[at + 2] == 1
                    and (attempt(head + [a + b + 1] + tail) or attempt(head + [a + b] + tail))):
                at += 1
        for at in range(len(best) - 1):
            for other in range(at + 1, min(at + 4, len(best))):
                if best[at] > best[other]:
                    moved = list(best)
                    moved[at], moved[other] = moved[other], moved[at]
                    attempt(moved)
        if best == before:
            break
    return best, error


def _smaller(value, attempt, easier):
    """Lower one entry: first the simple values, then by halves; keep the sign bit when that helps."""
    if value <= 0:
        return
    again = easier is not None
    while again:
        again = False
        for simple in easier(value):
            if simple < value and attempt(simple):
                value, again = simple, True
                break
    for simple in (0, 1, 2, 3):
        if simple < value and attempt(simple):
            return
    step = value // 2
    while step > 0:
        lower = value - step
        if lower >= 0 and attempt(lower):
            value = lower
            step = min(step, value)
        elif step % 2 and step > 1 and lower >= -1 and attempt(lower + 1):
            value = lower + 1
            step = min(step, value)
        else:
            step //= 2


_DIGITS = '0123456789abcdefghijklmnopqrstuvwxyz'


def _token(entries):
    """A tape as short text: base 36, `.` between the entries."""
    out = []
    for value in entries:
        text = ''
        while value >= 36:
            text = _DIGITS[value % 36] + text
            value //= 36
        out.append(_DIGITS[value] + text)
    return '.'.join(out) or '0'


def _entries(token):
    try:
        return [int(part, 36) for part in token.split('.')]
    except ValueError:
        raise ValueError('the replay text %r is not correct' % token) from None


def _finish(case, report, entries, error):
    show, tape = [], _Tape(given=entries)
    quiet, before = _Quiet(), sys.stdout
    sys.stdout = quiet
    try:
        again = case.run(tape, show)
    except _Discard:
        again = None
    finally:
        sys.stdout = before
    report.status = 'failed'
    report.inputs = show
    report.replay = _token(tape.made)
    report.output = ''.join(quiet.parts)
    if case.order:
        report.trace = ['order: ' + ', '.join(case.order[:60])]
    if again is None:
        report.note = 'the case does not fail each time: the code keeps state between calls'
    error = again or error
    report.error, report.where = _message(error), _place(error)
    return report


def _next_tape(made, bounds):
    """The next tape in order, or None after the last one."""
    for at in range(len(made) - 1, -1, -1):
        if made[at] + 1 < bounds[at]:
            return made[:at] + [made[at] + 1]
    return None


def check(func, *, name=None, runs=None, seed=0, cases=None, replay=None, consts=None, watch=None, shrink=True):
    """Test `func` with many inputs and give a `Report`."""
    if isinstance(func, type) and issubclass(func, Model):
        return _check_model(func, name)
    name = name or getattr(func, '__name__', 'test')
    runs = RUNS if runs is None else runs
    cases = CASES if cases is None else cases
    report = Report(name, 'property')
    try:
        case = _Case(func, name)
    except (TypeError, ValueError, OverflowError) as error:
        report.status, report.error = 'error', str(error)
        return report
    report.kind = case.kind()
    report.note = case.empty()
    if consts is None:
        whole = case.contract.func if case.contract is not None else func
        consts = _near_constants(getattr(whole, '__globals__', {}), getattr(whole, '__module__', None))
    if replay is not None:
        entries = _entries(replay)
        try:
            error = case.run(_Tape(given=entries))
            report.cases = 1
        except _Discard:
            error = None
            report.skipped = 1
        report.kind = case.kind()
        return _enough(report) if error is None else _finish(case, report, entries, error)
    quiet, before = _Quiet(), sys.stdout
    sys.stdout = quiet

    def one(tape):
        if watch is not None:
            watch(report.cases, tape)
        try:
            error = case.run(tape)
        except _Discard:
            report.skipped += 1
            return None
        report.cases += 1
        if watch is not None:
            watch(-2, tape)
        report.kind = case.kind()       # the first run can show that the test is async
        return error

    def failed(tape, error):
        entries, found_one = tape.made, None
        if watch is not None:
            found_one = lambda best: watch(-1, best)
            found_one(entries)
        if shrink:
            entries, error = _shrink(case, tape, error, report, found_one)
        sys.stdout = before
        return _finish(case, report, entries, error)

    try:
        size = case.size()
        if size is not None and size <= cases:
            entries = []
            while entries is not None and report.cases + report.skipped < (min(cases, ORDERS) if case.is_async else cases):
                tape = _Tape(given=entries)
                error = one(tape)
                if error is not None:
                    return failed(tape, error)
                if tape.open:
                    break
                entries = _next_tape(tape.made, tape.bounds)
            if entries is None:
                report.status = 'exhaustive'
                if report.kind == 'test':
                    report.status = 'passed'
                return _enough(report)
            report.ordered = report.cases
        rng = random.Random(zlib.crc32(name.encode()) ^ seed)
        most = runs * 10
        done, tried = 0, 0
        while done < runs and tried < most:
            tape = _Tape(rng, size=min(done * 100 // max(runs, 1), 100), consts=consts)
            tried += 1
            skipped = report.skipped
            error = one(tape)
            if error is not None:
                return failed(tape, error)
            done += report.skipped == skipped
        return _enough(report)
    finally:
        sys.stdout = before


def _own_text(ptl_prove, func):
    """The program itself, up to its first `check` or `prove`, for a proof. None when nobody has its text."""
    import ast
    text = sys._source()
    if not text or getattr(func, '__code__', None) is None or func.__code__.co_filename != 'main.py':
        return None
    tools, tests = {}, []

    def uses(node):
        return any([isinstance(x, ast.Name) and x.id in tools for x in ast.walk(node)])
    body = ast.parse(text).body
    for at, node in enumerate(body):
        if isinstance(node, ast.ImportFrom) and node.module == 'ptl_verify':
            tools.update({a.asname or a.name: 1 for a in node.names if a.name in ('check', 'prove', 'verify')})
        elif isinstance(node, ast.Import):
            tools.update({a.asname or a.name: 1 for a in node.names if a.name == 'ptl_verify'})
        elif not isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)) and uses(node):
            tests.append(at)
    if not tests or tests[-1] - tests[0] != len(tests) - 1:
        raise ptl_prove.NotProved('the program goes on between its tests; put them at the end')
    return '\n'.join(text.split('\n')[:body[tests[0]].lineno - 1])


def prove(func, *, name=None, effort=1.0, report=None, read=None):
    """Try to prove that no input makes the property `func` fail, and give a `Report`: `proved`, `failed`
    with an input that fails, `bounded` (only for the short lists in `proof`), or `unproved` with the reason
    in `proof`. The proof knows whole numbers, conditions, loops and short lists. It runs the code of the
    file again with unknown numbers. Only `proved` is true."""
    import ptl_prove
    name, live = name or getattr(func, '__name__', 'test'), read is None
    report = report or Report(name, 'property')
    case = _Case(func, name)
    report.kind = case.kind()
    whole = case.contract.func if case.contract is not None else func
    module = getattr(whole, '__module__', None)
    # the proof reads the text of the file, so it must find the same function there
    space = vars(sys.modules[module]) if module in sys.modules else {}
    named = [n for n in (name, getattr(func, '__name__', None)) if n in space and space[n] is func]
    if read is None:
        import os
        home = getattr(sys.modules.get(module), '__file__', None) or ''

        def read(other):
            if other == '__main__' and hasattr(sys, '_source'):
                return _own_text(ptl_prove, whole)
            try:
                with open(home if other == module else os.path.join(os.path.dirname(home), other.replace('.', '/') + '.py')) as file:
                    return file.read()
            except OSError:
                return None
    if not case.params or case.is_async:
        report.status, report.proof = 'unproved', 'it is async' if case.is_async else 'it has no inputs'
        return report
    if not named:
        report.status, report.proof = 'unproved', 'it is not a function at the top of its file'
        return report

    def again(copy):
        inner = getattr(getattr(copy, '__contract__', None), 'func', copy)
        if getattr(inner, '__qualname__', None) != getattr(whole, '__qualname__', None):
            raise ptl_prove.NotProved('the file has another function with this name')
        return _Case(copy, name)

    def real(tape):
        try:
            return case.run(_Tape(given=tape)) is not None
        except _Discard:
            return False
    quiet, before = _Quiet(), sys.stdout
    sys.stdout = quiet
    try:
        found = ptl_prove.prove(module, named[0], again, read, effort, real, live)
        if found.tape is not None:
            tape = _Tape(given=found.tape)
            try:
                error = case.run(tape)
            except _Discard:
                error = None
            if error is not None:           # the real code fails too
                entries, error = _shrink(case, tape, error, report)
                sys.stdout = before
                report.note = 'the proof found this input'
                return _finish(case, report, entries, error)
    finally:
        sys.stdout = before
    report.ends = found.ends
    if not found.proved:
        report.status, report.proof = 'unproved', found.why or 'the proof found an input that does not fail'
    elif found.length is None and not found.deep:
        report.status, report.proof = 'proved', 'every input'
    else:
        parts = ['lists of up to %d item%s' % (found.length, 's' * (found.length > 1))] if found.length is not None else []
        parts += ['values of up to %d levels' % _DEPTH] if found.deep else []
        report.status, report.proof = 'bounded', ' and '.join(parts) + ('' if found.ends else ', if the loops end')
    return report


def _enough(report):
    if report.cases == 0:
        report.status = 'error'
        report.error = 'no input is allowed: all %d were skipped by `assume`, `requires`, a limit or a constructor' % report.skipped
    return report


# ---- model checks

class Model:
    """A small machine: `init` gives the first state (or `inits` some of them), `actions(state)` the possible actions and
    `step(state, action)` the next state (None: not possible). `check(state)` must hold in each
    state. `done(state)` tells which states may have no next state. With `goal(state)`, each
    state must have a way to a goal.

    With `eventually(state)`, each run must come to such a state, whatever happens; with `waits(state)`
    too, each run from a state that waits. `fair(action)` tells which actions do not wait forever while
    they are possible.

    With `real(state)`, `do(real, action)` and `view(real)` the real code runs beside the model: `real`
    makes the real thing for a first state, `do` does an action with it, and `view` gives its state,
    which must be equal to the state of the model."""

    def init(self):
        raise NotImplementedError('a model needs `init`')

    def inits(self):
        return [self.init()]

    def actions(self, state):
        raise NotImplementedError('a model needs `actions`')

    def step(self, state, action):
        raise NotImplementedError('a model needs `step`')

    def check(self, state):
        return True


_SIMPLE = {int, bool, str, float, bytes, type(None)}


def _key(state, exact=False):
    """A value that is equal for equal states: the state, or its parts when it can change. The
    order of a dict counts, because a model can read it. `exact`: for an object with its own `==`
    the parts too, to see that the code changed it."""
    kind = type(state)
    if kind in _SIMPLE or (kind is tuple and all([type(x) in _SIMPLE for x in state])):
        return state
    if isinstance(state, dict):
        key = kind, tuple([(_key(k, exact), _key(v, exact)) for k, v in state.items()])
    elif isinstance(state, (list, tuple)) or (kind.__name__ == 'deque' and kind.__module__ == 'collections'):
        key = kind, tuple([_key(x, exact) for x in state])
    elif isinstance(state, (set, frozenset)):
        key = kind, frozenset([_key(x, exact) for x in state])
    elif isinstance(state, (type, types.FunctionType, types.ModuleType, enum.Enum)):
        return state
    elif exact or kind.__hash__ is None or kind.__hash__ is object.__hash__:
        parts = _parts(state, exact)
        return (kind, parts) if parts or hasattr(state, '__dict__') else (kind, repr(state)) if kind.__hash__ is None else state
    else:
        return state
    return key if kind in (list, tuple, dict, set, frozenset) else (key, _parts(state, exact))


def _parts(state, exact=False):
    """The attributes of an object, from `__dict__` and from `__slots__` of all its classes."""
    found = dict(getattr(state, '__dict__', ()))
    for base in type(state).__mro__:
        slots = vars(base).get('__slots__', ())
        for name in (slots,) if isinstance(slots, str) else slots:
            if name.startswith('__') and not name.endswith('__'):
                name = '_%s%s' % (base.__name__.lstrip('_'), name)
            if name not in ('__dict__', '__weakref__') and hasattr(state, name):
                found[name] = getattr(state, name)
    return tuple([(name, _key(value, exact)) for name, value in sorted(found.items())])


def _check_model(kind, name=None, limit=None):
    report = Report(name or kind.__name__, 'model')
    limit = STATES if limit is None else limit
    model = kind()
    done, goal = getattr(model, 'done', None), getattr(model, 'goal', None)
    finally_, real = getattr(model, 'eventually', None), getattr(model, 'real', None)
    seen, states, keys, came, back = {}, [], [], [], []
    moves = []                          # for each state: [(action, next state)]

    def way(at):
        """The moves from a first state to this one: [(action, state)]."""
        steps = []
        while at is not None:
            before, action = came[at]
            steps.append((action, at))
            at = before
        return steps[::-1]

    def fail(at, message, error=None, more=()):
        steps = way(at)
        report.trace = ['start: %s' % _repr(states[steps[0][1]])]
        report.trace += ['%s -> %s' % (_repr(action), _repr(states[to])) for action, to in steps[1:]]
        report.trace += more
        report.status, report.error = 'failed', message
        report.where = _place(error) if error is not None else None
        return report

    def add(state, before, action):
        key = _key(state)
        at = seen.get(key)
        if at is None:
            at = seen[key] = len(states)
            states.append(state)
            keys.append(key)
            came.append((before, action))
            back.append([])
            moves.append([])
        if before is not None:
            back[at].append(before)
            moves[before].append((action, at))
        return at

    try:
        for state in model.inits():
            add(state, None, None)
        if not states:
            raise ValueError('`inits` gave no state')
        first = len(states)
        at = 0
        while at < len(states):
            state = states[at]
            before = _key(state, True)
            report.states = at + 1
            try:
                holds = model.check(state)
                if holds is not None and not holds:
                    return fail(at, 'check returned %s' % _repr(holds))
                moved = False
                for action in model.actions(state):
                    after = model.step(state, action)
                    if _key(state, True) != before:
                        return fail(at, '`step` or `actions` changed the state that it was given; make a new one')
                    if after is None:
                        continue
                    moved = True
                    report.moves += 1
                    if len(states) < limit or _key(after) in seen:
                        add(after, at, action)
                    else:
                        report.note = 'stopped at %d states' % limit
                if done is not None and not moved and not done(state):
                    return fail(at, 'deadlock: no action is possible and `done` is false')
            except (Exception, SystemExit, KeyboardInterrupt) as error:
                return fail(at, _message(error), error)
            at += 1
        if goal is not None and report.note is None:
            near = [at for at, state in enumerate(states) if goal(state)]
            found = set(near)
            while near:
                for before in back[near.pop()]:
                    if before not in found:
                        found.add(before)
                        near.append(before)
            for at in range(len(states)):
                if at not in found:
                    return fail(at, 'from here no way leads to a goal')
        if finally_ is not None and report.note is None:
            bad = _never(model, states, moves, first)
            if bad is not None:
                start, steps, loop = bad
                text = lambda steps: ['%s -> %s' % (_repr(action), _repr(states[to])) for action, to in steps]
                more = text(steps) + (['again and again:'] + ['  ' + line for line in text(loop)] if loop else [])
                return fail(start, '`eventually` is never true: ' + ('the run goes round forever' if loop else 'the run ends here'),
                            more=more)
        if real is not None:
            bad = _beside(model, states, moves, first, way, report)
            if bad is not None:
                steps, message, error = bad
                report.trace = ['start: %s' % _repr(states[steps[0][1]])]
                report.trace += ['%s -> %s' % (_repr(action), _repr(states[to])) for action, to in steps[1:]]
                report.status, report.error = 'failed', message
                report.where = _place(error) if error is not None else None
                return report
    except (Exception, SystemExit, KeyboardInterrupt) as error:
        report.status, report.error, report.where = 'error', _message(error), _place(error)
        return report
    if report.note is not None:
        lost = [name for name, rule in (('goal', goal), ('eventually', finally_)) if rule is not None]
        if lost:
            report.note += '; `%s` was not checked' % '` and `'.join(lost)
    report.status = 'exhaustive' if report.note is None else 'passed'
    every = sum([len({(_key(action), to) for action, to in some}) for some in moves]) if real is not None else 0
    if report.real < every:
        report.note = (report.note + '; ' if report.note else '') + 'the real code did %d of the %d moves' % (report.real, every)
    return report


def _never(model, states, moves, first):
    """A run in which `eventually` stays false: (first state, moves, moves that repeat), or None."""
    from collections import deque
    waits, fair = getattr(model, 'waits', None), getattr(model, 'fair', None)
    reached = [bool(model.eventually(state)) for state in states]
    if waits is None:
        starts = [at for at in range(first) if not reached[at]]
    else:
        starts = [at for at, state in enumerate(states) if not reached[at] and waits(state)]
    before = dict.fromkeys(starts)      # state: (state before, action)
    todo = deque(starts)

    def steps(at):
        out = []
        while before[at] is not None:
            last, action = before[at]
            out.append((action, at))
            at = last
        return at, out[::-1]
    while todo:
        at = todo.popleft()
        if not moves[at]:
            return *steps(at), []
        for action, to in moves[at]:
            if not reached[to] and to not in before:
                before[to] = at, action
                todo.append(to)
    # groups of states that all lead to each other, inside the states where it stays false
    number, low, stack, on, groups = {}, {}, [], set(), []
    for root in before:
        if root in number:
            continue
        work = [(root, iter(moves[root]))]
        number[root] = low[root] = len(number)
        stack.append(root)
        on.add(root)
        while work:
            at, rest = work[-1]
            for _, to in rest:
                if reached[to]:
                    continue
                if to not in number:
                    number[to] = low[to] = len(number)
                    stack.append(to)
                    on.add(to)
                    work.append((to, iter(moves[to])))
                    break
                if to in on:
                    low[at] = min(low[at], number[to])
            else:
                work.pop()
                if work:
                    low[work[-1][0]] = min(low[work[-1][0]], low[at])
                if low[at] == number[at]:
                    group = set()
                    while at not in group:
                        group.add(stack.pop())
                    on -= group
                    groups.append(group)
    order = {at: n for n, at in enumerate(before)}
    for group in sorted(groups, key=lambda group: min([order[at] for at in group])):
        inside = {at: [(action, to) for action, to in moves[at] if to in group] for at in sorted(group, key=order.get)}
        if not any(inside.values()):
            continue
        visits = []                     # what a run must do so that no fair action waits forever
        named = {}
        for at in inside if fair is not None else ():
            for action, _ in moves[at]:
                named.setdefault(_key(action), action)
        good = True
        for key, action in named.items():
            if not fair(action):
                continue
            taken = [(at, move) for at in inside for move in inside[at] if _key(move[0]) == key]
            idle = [at for at in inside if all([_key(move[0]) != key for move in moves[at]])]
            if idle:
                visits.append((idle[0], None))
            elif taken:
                visits.append(taken[0])
            else:
                good = False            # possible in each state, and never done: not a fair run
                break
        if not good:
            continue
        start = next(iter(inside))
        at, loop = start, []
        for to, move in visits + [(start, None)]:
            if to != at:
                loop += _between(inside, at, to)
            at = to
            if move is not None:
                loop.append(move)
                at = move[1]
        if not loop:
            loop = _between(inside, start, start)
        return *steps(start), loop
    return None


def _between(inside, start, end):
    """The shortest moves from one state to another, one move at least."""
    from collections import deque
    before, todo = {}, deque([start])
    while todo:
        at = todo.popleft()
        for action, to in inside[at]:
            if to not in before:
                before[to] = at, action
                if to == end:
                    out = []
                    while True:
                        at, action = before[to]
                        out.append((action, to))
                        to = at
                        if to == start:
                            return out[::-1]
                todo.append(to)
    return []


def _beside(model, states, moves, first, way, report):
    """Do the moves of the model with the real code too: (moves, message, error) of the first difference."""
    import copy
    done = set()

    def run(steps):
        at, n = steps[0][1], 0
        try:
            real = model.real(copy.deepcopy(states[at]))       # the real code can keep it and change it
            for n, (action, to) in enumerate(steps):
                if n:
                    model.do(real, action)
                    done.add((at, _key(action), to))
                    at = to
                shown = model.view(real)
                if not shown == states[to]:
                    return steps[:n + 1], 'the real code gives another state: %s' % _repr(shown), None
        except (Exception, SystemExit, KeyboardInterrupt) as error:
            return steps[:n + 1], 'the real code: ' + _message(error), error
        return None
    budget = REAL
    for at, some in enumerate(moves):       # each move, after the shortest way to it
        before = None
        for action, to in some:
            if (at, _key(action), to) in done:
                continue
            before = before or way(at)
            budget -= len(before) + 1
            if budget < 0:
                break
            bad = run(before + [(action, to)])
            if bad:
                return bad
        if budget < 0:
            break
    rng = random.Random(0)                  # long runs: the real code can remember more than the model
    for _ in range(100):
        at = rng.randrange(first)
        steps = [(None, at)]
        while len(steps) < 40 and moves[at]:
            steps.append(rng.choice(moves[at]))
            at = steps[-1][1]
        bad = run(steps)
        if bad:
            return bad
    if not any(moves):
        for at in range(len(states)):
            bad = run([(None, at)])
            if bad:
                return bad
    report.real = len(done)
    return None


# ---- a whole module

def _targets(module):
    """The tests of a module, in the order of the file: [(name, object)]."""
    found = []
    for name, value in list(vars(module).items()):
        home = getattr(value, '__module__', None)
        if isinstance(value, type):
            if issubclass(value, Model) and value is not Model and home == module.__name__:
                found.append((name, value))
        elif not callable(value):
            continue
        elif name.startswith(('test_', 'prop_')):
            # not an import; the wrapper of a decorator can come from another module
            if home == module.__name__ or getattr(sys.modules.get(home), name, None) is not value:
                found.append((name, value))
        elif home == module.__name__ and hasattr(value, '__contract__'):
            found.append((name, value))
    return found


def _constants(values):
    """The numbers and short texts of a program, by type: good inputs for its tests."""
    found = {'int': set(), 'float': set(), 'str': set(), 'bytes': set()}
    for value in values:
        kind = type(value).__name__
        if kind == 'tuple':
            for name, more in _constants(value).items():
                found[name].update(more)
        elif kind == 'int' and -20 <= value <= 20:
            continue                # the random numbers find these
        elif kind in found and (kind in ('int', 'float') or len(value) <= 20):
            found[kind].add(value)
    return {kind: sorted(values)[:200] for kind, values in found.items()}


def _near_constants(space, module, unused=()):
    """The constants of a module: its values, and those in its functions, methods and conditions.
    `unused`: the names that a test cannot reach, so that a change in another function does not change its cases."""
    values = []

    def add(value, deep=True):
        contract = getattr(value, '__contract__', None)
        if contract is not None:
            values.extend([const for rule in contract.before + contract.after
                           for const in getattr(getattr(rule[0], '__code__', None), 'co_consts', ())])
            value = contract.func
        code = getattr(value, '__code__', None)
        if code is not None:
            values.extend(code.co_consts)
        elif isinstance(value, type):
            if deep and value.__module__ == module:
                for part in list(vars(value).values()):
                    add(getattr(part, '__func__', part), False)
        else:
            values.append(value)
    for name, value in list(space.items()):
        if not name.startswith('__') and name not in unused and getattr(value, '__module__', module) == module:
            add(value)
    return _constants(values)


def verify(module=None, *, runs=None, seed=0):
    """Check each `test_*` and `prop_*` function, contract and `Model` of a module."""
    if module is None or isinstance(module, str):
        module = sys.modules[module or '__main__']
    return [check(value, name=name, runs=runs, seed=seed) for name, value in _targets(module)]


_loaded = {}


def _load(module):
    """Import a module for `_job` and list its tests: the host copies this state for each test."""
    import importlib
    import json                     # `_job` needs it in each copy
    try:
        loaded = importlib.import_module(module)
    except (SystemExit, KeyboardInterrupt) as error:
        raise RuntimeError('%s.py ends the program when it loads (%s); put that under `if __name__ == \'__main__\':`'
                           % (module, type(error).__name__)) from None
    targets = _targets(loaded)
    _loaded[module] = dict(targets), loaded
    return [{'name': name, 'line': _line(value, name, module)} for name, value in targets]


def _job(module, job):
    """One step of `potato verify`; the host gives `job` as JSON and reads the result."""
    import json
    job = json.loads(job)
    targets, loaded = _loaded[module]
    consts = _near_constants(vars(loaded), module, job.get('unused', ()))
    if job['op'] == 'first':         # the name of the first test that fails, for `--mutants`
        for name, runs in job['names']:
            if name in targets and not check(targets[name], name=name, runs=runs, seed=job['seed'],
                                             cases=job['cases'], consts=consts, shrink=False):
                return name
        return ''
    func = targets[job['name']]
    if job['op'] == 'prove':
        def read(module):
            if 'files' in job:           # only the lines that the test needs
                return job['files'].get(module)
            try:
                with open(module.replace('.', '/') + '.py') as file:
                    return file.read()
            except OSError:
                return None
        return prove(func, name=job['name'], effort=job['effort'], read=read).json()
    watch = None
    if job.get('watch'):
        out = sys.stdout

        def watch(at, tape):
            if at == -2:             # the case ran to its end
                out.write('\n+')
                return
            if at < 0:               # a case that failed, all of it
                out.write('\n!%s\n' % _token(tape))
                return
            wanted = tape.draw

            def draw(bound, pick, easier=None):
                value = wanted(bound, pick, easier)
                out.write('%s.' % _token([value]))
                return value
            tape.draw = draw
            out.write('\n:')
    if job.get('show'):
        case, values = _Case(func), {}
        try:
            case.values(_Tape(given=_entries(job['show'])), values)
        except Exception:
            pass
        return [[name, _repr(value)] for name, value in values.items()]
    return check(func, name=job['name'], runs=job['runs'], seed=job['seed'], cases=job['cases'],
                 replay=job.get('replay'), consts=consts, watch=watch).json()


def _line(value, name, module):
    contract = getattr(value, '__contract__', None)
    code = getattr(contract.func if contract is not None else value, '__code__', None)
    if code is not None and code.co_filename.replace('\\', '/').endswith(module.replace('.', '/') + '.py'):
        return code.co_firstlineno
    import re                       # a class, or what a decorator of another file made
    text = open(module.replace('.', '/') + '.py').read()
    found = re.search(r'^(?:class\s+|(?:async\s+)?def\s+|)%s\b' % name, text, re.M)
    return text.count('\n', 0, found.start()) + 1 if found else 0


# ---- small changes to a source, to see if its tests find them

_SWAPS = {'<': '<=', '<=': '<', '>': '>=', '>=': '>', '==': '!=', '!=': '==', '+': '-', '-': '+', '*': '+',
          '/': '*', '//': '*', '%': '*', 'and': 'or', 'or': 'and', 'True': 'False', 'False': 'True',
          'not': '', '+=': '-=', '-=': '+=', '*=': '+=', 'break': 'continue', 'min': 'max', 'max': 'min',
          'any': 'all', 'all': 'any', '&': '|', '|': '&', '<<': '>>', '>>': '<<'}


def _mutants(text, limit, skip):
    """[line, column, old, new] for small changes in the code that is tested. `skip` has the names
    of the tests; their code, decorators, annotations and top-level constants stay as they are."""
    import re
    token = re.compile(
        r'''(?P<f>\b(?:[fFtT][rR]?|[rR][fFtT])(?="|\'))|(?P<text>(?:\b[rbfuRBFU]{1,2})?(?:"""(?:\\.|[^\\])*?"""|\'\'\'(?:\\.|[^\\])*?\'\'\''''
        r'''|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'))|(?P<note>\#[^\n]*)|(?P<line>\n)'''
        r'''|(?P<other>0[xXoObB][\da-fA-F_]+)|(?P<number>\d[\d_]*(?:\.\d+)?(?:[eE][+-]?\d+)?)|(?P<name>[^\W\d]\w*)'''
        r'''|(?P<op>\*\*=?|//=?|>>=?|<<=?|[<>=!+\-*/%&|^@:]=|->|\S)''', re.S)
    noted, main = re.compile(r'\w+(?:\.\w+)*\s*:(?!=)'), re.compile(r'if\s+__name__\s*==')
    named, not_in = re.compile(r'(?:async\s+)?(?:def|class)\s+(\w+)'), re.compile(r'not\s+in\b')
    skip = set(skip)
    found = []
    line, start, depth = 1, 0, 0
    first = True            # at the start of a logical line
    before = None           # the token before this one
    header = off = False    # in a `def`/`class`/decorator/import line; in a test
    off_indent = 0
    place = 0
    while True:
        m = token.search(text, place)
        if m is None:
            break
        place = m.end()
        kind, value = m.lastgroup, m.group()
        if kind == 'f':              # the text inside an f-string stays
            place = _text_end(text, place)
            kind, value = 'text', text[m.start():place]
        column = m.start() - start
        if kind == 'line':
            line += 1
            start = m.end()
            if depth == 0 and before != '\\':
                first, header = True, False
            continue
        if kind == 'note':
            continue
        if first:
            first = False
            if off and column <= off_indent and value not in (')', ']', '}'):
                off = False
            header = value in ('def', 'class', 'async', '@', 'import', 'from', 'type', 'assert', 'global', 'nonlocal')
            block = value in ('def', 'class', 'async')
            note = False
            if kind == 'name' and noted.match(text, m.start()) and value not in (
                    'else', 'try', 'finally', 'lambda'):
                note = header = True           # `name: annotation = value`
            if value == 'if' and main.match(text, m.start()) and not off:
                off, off_indent = True, column
            if value in ('def', 'class', 'async') and not off:
                name = named.match(text, m.start())
                if name and name.group(1) in skip:
                    off, off_indent = True, column
            top = column == 0
            before = None
        if value in '([{' and kind == 'op':
            depth += 1
        elif value in ')]}' and kind == 'op':
            depth -= 1
        elif header and depth == 0 and ((block and value == ':') or (note and value == '=')):
            header = False                     # the body of a one-line function, or the value
            top = top and note
            before = value
            continue
        new = None
        if not (off or header or top):
            if kind == 'number' and re.fullmatch(r'\d+', value):
                new = str(int(value) + 1)
            elif kind in ('op', 'name') and value in _SWAPS and before not in ('.', 'is'):
                binary = before is not None and (before[-1].isalnum() or before[-1] in '_)]}"\'') and before not in (
                    'return', 'and', 'or', 'not', 'in', 'if', 'else', 'elif', 'while', 'yield', 'lambda', 'is')
                if kind == 'name' or value not in '+-*' or binary:
                    new = _SWAPS[value]
                if value == 'not' and not_in.match(text, m.start()):
                    new = None
        if new is not None:
            found.append([line, column, value, new])
        before = value
        if kind == 'text' and '\n' in value:
            line += value.count('\n')
            start = m.start() + value.rindex('\n') + 1
    if len(found) > limit:
        found = [found[at * len(found) // limit] for at in range(limit)]
    return found


def _text_end(text, at):
    """The end of an f-string whose first quote is at `at`."""
    quote = text[at] * 3 if text.startswith(text[at] * 3, at) else text[at]
    at += len(quote)
    depth = 0
    while at < len(text):
        char = text[at]
        if depth == 0 and text.startswith(quote, at):
            return at + len(quote)
        if char == '\\':
            at += 2
        elif text[at:at + 2] in ('{{', '}}') and depth == 0:
            at += 2
        elif char in '"\'' and depth > 0:
            at = _text_end(text, at)
        else:
            depth += (char in '([{' and (depth > 0 or char == '{')) - (char in ')]}' and depth > 0)
            at += 1
    return at
