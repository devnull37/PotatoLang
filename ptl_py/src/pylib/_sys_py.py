"""Structures of `sys`."""
from collections import namedtuple


def _structure(name, /, **values):
    base = namedtuple(name.split('.')[-1], list(values))

    class Structure(base):
        __slots__ = ()

        def __repr__(self):
            return name + '(' + ', '.join([f'{n}={v!r}' for n, v in zip(self._fields, self)]) + ')'
    Structure.__name__ = Structure.__qualname__ = name.split('.')[-1]
    Structure.__module__ = 'sys'
    return Structure(**values)


version_info = _structure('sys.version_info', major=3, minor=13, micro=5, releaselevel='final', serial=0)
float_info = _structure('sys.float_info', max=1.7976931348623157e+308, max_exp=1024, max_10_exp=308, min=2.2250738585072014e-308, min_exp=-1021, min_10_exp=-307, dig=15, mant_dig=53, epsilon=2.220446049250313e-16, radix=2, rounds=1)
int_info = _structure('sys.int_info', bits_per_digit=30, sizeof_digit=4, default_max_str_digits=4300, str_digits_check_threshold=640)
hash_info = _structure('sys.hash_info', width=64, modulus=2305843009213693951, inf=314159, nan=0, imag=1000003, algorithm='siphash13', hash_bits=64, seed_bits=128, cutoff=0)
thread_info = _structure('sys.thread_info', name='none', lock=None, version=None)
flags = _structure('sys.flags', debug=0, inspect=0, interactive=0, optimize=0, dont_write_bytecode=1, no_user_site=1, no_site=0, ignore_environment=1, verbose=0, bytes_warning=0, quiet=0, hash_randomization=0, isolated=1, dev_mode=False, utf8_mode=1, warn_default_encoding=0, safe_path=True, int_max_str_digits=4300)


class implementation:
    name = 'potatolang'
    version = version_info
    cache_tag = None
    hexversion = 0x030d05f0
