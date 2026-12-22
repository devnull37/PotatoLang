"""Tokens from the engine's random generator (reproducible in a deterministic sandbox)."""
import base64
from hmac import compare_digest
from random import SystemRandom

DEFAULT_ENTROPY = 32

_rng = SystemRandom()
# a stream of its own, away from the one `random.seed()` gives
_rng.seed(_rng.getrandbits(64) ^ 0x73656372657473)

randbits = _rng.getrandbits
choice = _rng.choice


def randbelow(exclusive_upper_bound):
    if exclusive_upper_bound <= 0:
        raise ValueError('Upper bound must be positive.')
    return _rng.randrange(exclusive_upper_bound)


def token_bytes(nbytes=None):
    if nbytes is None:
        nbytes = DEFAULT_ENTROPY
    if nbytes < 0:
        raise ValueError('negative argument not allowed')
    return _rng.randbytes(nbytes)


def token_hex(nbytes=None):
    return token_bytes(nbytes).hex()


def token_urlsafe(nbytes=None):
    return base64.urlsafe_b64encode(token_bytes(nbytes)).rstrip(b'=').decode('ascii')
