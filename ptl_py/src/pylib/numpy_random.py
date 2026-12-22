"""numpy.random: the legacy RandomState and the PCG64 Generator."""
import _np
import numpy as np
import time
from _numpy_dist import _Dist


def _count(shape):
    n = 1
    for d in shape:
        if d < 0:
            raise ValueError("negative dimensions are not allowed")
        n *= d
    return n


def _shape(size, *params):
    if size is None:
        shapes = [np.asarray(p).shape for p in params]
        return np.broadcast_shapes(*shapes)
    if isinstance(size, (int, np.integer)):
        return (int(size),)
    return tuple(int(d) for d in size)


class _Common(_Dist):
    def _draw(self, kind, shape, a=None, b=None):
        return _np.draw(self._state, kind, _count(shape), a, b).reshape(shape)

    def _out(self, r, scalar):
        return r.item() if scalar else r

    def _integers(self, size, low, high, dtype):
        dtype = np.dtype(dtype)
        kind = "int"
        if dtype.kind in "iub":
            if dtype.kind == "b":
                least, most = 0, 1
            else:
                info = np.iinfo(dtype)
                least, most = info.min, info.max
            if low < least:
                raise ValueError(f"low is out of bounds for {dtype.name}")
            if high > most + 1:
                raise ValueError(f"high is out of bounds for {dtype.name}")
            kind = {"bool": "int1", "int8": "int8", "uint8": "int8", "int16": "int16", "uint16": "int16"}.get(dtype.name, "int")
        elif dtype.kind != "O":
            raise TypeError(f"Unsupported dtype dtype('{dtype.name}') for " + ("randint" if isinstance(self, RandomState) else "integers"))
        return self._draw(kind, _shape(size), low, high).astype(dtype)

    def _doubles(self, size):
        shape = _shape(size)
        return self._out(self._draw("double", shape), size is None)

    def standard_normal(self, size=None):
        return self._out(self._draw("gauss", _shape(size)), size is None)

    def standard_exponential(self, size=None):
        return self._out(self._draw("exp", _shape(size)), size is None)

    def _scaled(self, kind, loc, scale, size):
        if np.any(np.asarray(scale) < 0):
            raise ValueError("scale < 0")
        shape = _shape(size, loc, scale)
        r = self._draw(kind, shape)
        r = r * scale if kind == "exp" else loc + scale * r
        return self._out(np.asarray(r), size is None and shape == ())

    def normal(self, loc=0.0, scale=1.0, size=None):
        return self._scaled("gauss", loc, scale, size)

    def lognormal(self, mean=0.0, sigma=1.0, size=None):
        if size is None and np.ndim(mean) == 0 and np.ndim(sigma) == 0:
            return float(np.exp(self.normal(mean, sigma)))
        return np.exp(self.normal(mean, sigma, size))

    def exponential(self, scale=1.0, size=None):
        return self._scaled("exp", 0.0, scale, size)

    def uniform(self, low=0.0, high=1.0, size=None):
        width = np.subtract(high, low)
        if not np.all(np.isfinite(width)):
            raise OverflowError("Range exceeds valid bounds")
        shape = _shape(size, low, high)
        r = low + width * self._draw("double", shape)
        return self._out(np.asarray(r), size is None and shape == ())

    def poisson(self, lam=1.0, size=None):
        shape = _shape(size, lam)
        return self._out(self._draw("poisson", shape, lam), size is None and shape == ())

    def binomial(self, n, p, size=None):
        shape = _shape(size, n, p)
        return self._out(self._draw("binomial", shape, n, p), size is None and shape == ())

    def _permutation(self, n):
        return self._draw("perm", (n,))

    def shuffle(self, x, axis=0):
        if isinstance(x, np.ndarray):
            if x.ndim == 0:
                raise TypeError("len() of unsized object")
            ax = axis % x.ndim
            order = self._permutation(x.shape[ax])
            x[...] = x[(slice(None),) * ax + (order,)]
        else:
            old = list(x)
            order = self._permutation(len(old)).tolist()
            for i, j in enumerate(order):
                x[i] = old[j]

    def permutation(self, x, axis=0):
        if isinstance(x, (int, np.integer)):
            return self._permutation(int(x))
        a = np.asarray(x)
        if a.ndim == 0:
            raise IndexError("x must be at least one-dimensional")
        ax = axis % a.ndim
        order = self._permutation(a.shape[ax])
        return a[(slice(None),) * ax + (order,)]

    def _population(self, a, size):
        if isinstance(a, (int, np.integer)):
            pop = int(a)
            if pop <= 0 and _count(_shape(size)):
                raise ValueError("a must be greater than 0 unless no samples are taken")
            return None, pop
        a = np.asarray(a)
        if a.ndim == 0:
            return None, int(a)
        if a.shape[0] == 0 and _count(_shape(size)):
            raise ValueError("a cannot be empty unless no samples are taken")
        return a, a.shape[0]

    def _probabilities(self, p, pop):
        p = np.array(p, np.float64)
        if p.ndim != 1:
            raise ValueError("p must be 1-dimensional")
        if p.size != pop:
            raise ValueError("a and p must have same size" if isinstance(self, Generator) else "'a' and 'p' must have same size")
        total = p.sum()
        if np.isnan(total):
            raise ValueError("probabilities contain NaN")
        if np.any(p < 0):
            raise ValueError("probabilities are not non-negative")
        if abs(total - 1.0) > 1.5e-8:
            raise ValueError("Probabilities do not sum to 1. See Notes section of docstring for more information." if isinstance(self, Generator) else "probabilities do not sum to 1")
        return p

    def _weighted(self, p, n, replace):
        if replace:
            cdf = p.cumsum()
            cdf /= cdf[-1]
            return cdf.searchsorted(self._draw("double", (n,)), side="right")
        if np.count_nonzero(p > 0) < n:
            raise ValueError("Fewer non-zero entries in p than size")
        found = np.zeros(n, np.int64)
        have = 0
        while have < n:
            x = self._draw("double", (n - have,))
            if have > 0:
                p[found[0:have]] = 0
            cdf = np.cumsum(p)
            cdf /= cdf[-1]
            new = cdf.searchsorted(x, side="right")
            _, first = np.unique(new, return_index=True)
            first.sort()
            new = new.take(first)
            found[have:have + new.size] = new
            have += new.size
        return found


class RandomState(_Common):
    def __init__(self, seed=None):
        self.seed(seed)

    def seed(self, seed=None):
        self._state = _np.mt_seed(time.time_ns() & 0xffffffff if seed is None else seed)

    def _factor(self, u, s, vh):
        return np.sqrt(s)[:, None] * vh

    def get_state(self, legacy=True):
        s = self._state
        return ("MT19937", s[:624].astype(np.uint32), int(s[624]), int(s[625]), float(s[626:].astype(np.float64)[0]) if s[625] else 0.0)

    def set_state(self, state):
        self._state[:624] = state[1]
        self._state[624] = state[2]
        self._state[625:] = 0

    def random_sample(self, size=None):
        return self._doubles(size)

    random = ranf = sample = random_sample

    def rand(self, *shape):
        return self._doubles(shape if shape else None)

    def randn(self, *shape):
        return self.standard_normal(shape if shape else None)

    def randint(self, low, high=None, size=None, dtype=int):
        if high is None:
            if low <= 0:
                raise ValueError("high <= 0")
            low, high = 0, low
        if low >= high:
            raise ValueError("low >= high")
        r = self._integers(size, low, high, dtype)
        if size is not None:
            return r
        return r.item() if dtype is int else r[()]

    def choice(self, a, size=None, replace=True, p=None):
        items, pop = self._population(a, size)
        shape = _shape(size)
        n = _count(shape)
        if p is not None:
            p = self._probabilities(p, pop)
        if not replace and n > pop:
            raise ValueError("Cannot take a larger sample than population when 'replace=False'")
        if p is not None:
            idx = self._weighted(p, n, replace)
        elif replace:
            idx = self._draw("int", (n,), 0, pop) if n else np.zeros(0, np.int64)
        else:
            idx = self._permutation(pop)[:n]
        idx = idx.reshape(shape)
        if size is None:
            return int(idx) if items is None else items[int(idx)]
        return idx if items is None else items[idx]


class Generator(_Common):
    def __init__(self, bit_generator):
        self._state = bit_generator._state
        self.bit_generator = bit_generator

    def __repr__(self):
        return "Generator(PCG64)"

    def _factor(self, u, s, vh):
        return (u * np.sqrt(s)).T

    def permuted(self, x, *, axis=None, out=None):
        a = np.array(x)
        if axis is None:
            flat = a.ravel()
            flat = flat[self._permutation(flat.size)].reshape(a.shape)
        else:
            moved = np.moveaxis(a, axis, -1).copy()
            rows = moved.reshape(-1, moved.shape[-1]) if moved.size else moved
            for i in range(len(rows) if moved.size else 0):
                rows[i] = rows[i][self._permutation(rows.shape[1])]
            flat = np.moveaxis(rows.reshape(moved.shape), -1, axis).copy()
        if out is not None:
            out[...] = flat
            return out
        return flat

    def random(self, size=None, dtype=np.float64, out=None):
        dtype = np.dtype(dtype if out is None else out.dtype)
        shape = out.shape if out is not None else _shape(size)
        if dtype.name == "float32":
            r = self._draw("float", shape).astype(dtype)
        elif dtype.name == "float64":
            r = self._draw("double", shape)
        else:
            raise TypeError(f"Unsupported dtype {dtype!r} for random")
        if out is not None:
            out[...] = r
            return out
        return self._out(r, size is None)

    def integers(self, low, high=None, size=None, dtype=np.int64, endpoint=False):
        if high is None:
            low, high = 0, low
            if high < 0 or (high == 0 and not endpoint):
                raise ValueError("high < 0" if endpoint else "high <= 0")
        if endpoint:
            high = high + 1
        if low >= high:
            raise ValueError("low > high" if endpoint else "low >= high")
        r = self._integers(size, low, high, dtype)
        return r[()] if size is None else r

    def choice(self, a, size=None, replace=True, p=None, axis=0, shuffle=True):
        items, pop = self._population(a, size)
        if items is not None and items.ndim > 1:
            pop = items.shape[axis]
        shape = _shape(size)
        n = _count(shape)
        if p is not None:
            p = self._probabilities(p, pop)
        if not replace and n > pop:
            raise ValueError("Cannot take a larger sample than population when replace is False")
        if p is not None:
            idx = self._weighted(p, n, replace)
        elif replace:
            idx = self._draw("int", (n,), 0, pop) if n else np.zeros(0, np.int64)
        else:
            idx = self._draw("floyd", (n,), pop)
        idx = idx.reshape(shape)
        if size is None:
            idx = int(idx)
            if items is None:
                return idx
        if items is None:
            return idx
        if items.ndim > 1:
            return items[(slice(None),) * (axis % items.ndim) + (idx,)]
        return items[idx]


class PCG64:
    def __init__(self, seed=None):
        self._state = _np.pcg_seed(_entropy(seed))


def _entropy(seed):
    if seed is None:
        seed = time.time_ns()
    words = []
    for value in (seed if isinstance(seed, (list, tuple, np.ndarray)) else [seed]):
        if not isinstance(value, (int, np.integer)):
            raise TypeError("SeedSequence expects int or sequence of ints for entropy not " + str(value))
        value = int(value)
        if value < 0:
            raise ValueError("expected non-negative integer")
        words.append(value & 0xffffffff)
        value >>= 32
        while value:
            words.append(value & 0xffffffff)
            value >>= 32
    return words


def default_rng(seed=None):
    if isinstance(seed, Generator):
        return seed
    if isinstance(seed, PCG64):
        return Generator(seed)
    if isinstance(seed, RandomState):
        raise TypeError("default_rng cannot use a RandomState")
    return Generator(PCG64(seed))


_global = RandomState()
seed, get_state, set_state = _global.seed, _global.get_state, _global.set_state
rand, randn, randint, choice, shuffle, permutation = _global.rand, _global.randn, _global.randint, _global.choice, _global.shuffle, _global.permutation
random, random_sample, ranf, sample = _global.random_sample, _global.random_sample, _global.random_sample, _global.random_sample
uniform, normal, standard_normal, exponential, standard_exponential = _global.uniform, _global.normal, _global.standard_normal, _global.exponential, _global.standard_exponential
poisson, binomial, lognormal = _global.poisson, _global.binomial, _global.lognormal
standard_gamma = _global.standard_gamma
gamma = _global.gamma
beta = _global.beta
chisquare = _global.chisquare
f = _global.f
standard_cauchy = _global.standard_cauchy
standard_t = _global.standard_t
pareto = _global.pareto
weibull = _global.weibull
power = _global.power
rayleigh = _global.rayleigh
laplace = _global.laplace
logistic = _global.logistic
gumbel = _global.gumbel
triangular = _global.triangular
geometric = _global.geometric
negative_binomial = _global.negative_binomial
multinomial = _global.multinomial
dirichlet = _global.dirichlet
multivariate_normal = _global.multivariate_normal
