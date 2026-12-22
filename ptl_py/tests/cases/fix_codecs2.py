import base64, enum, functools, hashlib
print([n for n in dir(0) if not n.startswith('_')])
print([n for n in dir(0.5) if not n.startswith('_')])
for data in (b'', b'a', b'ab', b'abc', b'abcd', b'hello world', bytes(8), b'\0\0\0\0x', b'    ', bytes(range(256))[::7]):
    e = base64.b85encode(data)
    a = base64.a85encode(data)
    print(e, a, base64.b85decode(e) == data, base64.a85decode(a) == data)
    print(base64.a85encode(data, adobe=True, wrapcol=7), base64.a85encode(data, foldspaces=True, pad=True))
    print(base64.a85decode(base64.a85encode(data, adobe=True, wrapcol=10), adobe=True) == data, base64.b85encode(data, pad=True))
for bad in (b'"', b'~~~~~'):
    try:
        base64.b85decode(bad)
    except ValueError as ex:
        print(ex)
try:
    base64.a85decode(b'{')
except ValueError as ex:
    print(ex)

@functools.lru_cache(maxsize=4, typed=True)
def f(x):
    return x
print(f.cache_parameters())

@enum.verify(enum.UNIQUE, enum.CONTINUOUS)
class A(enum.Enum):
    X = 1
    Y = 2
print(list(A))
for check, body in ((enum.UNIQUE, {'X': 1, 'Y': 1}), (enum.CONTINUOUS, {'X': 1, 'Y': 4})):
    try:
        enum.verify(check)(enum.Enum('B', body))
    except ValueError as ex:
        print(ex)
import hashlib, hmac
for n in (0, 1, 3, 63, 64, 71, 72, 103, 104, 127, 128, 129, 135, 136, 137, 200, 256, 1000):
    d = bytes(i % 251 for i in range(n))
    for name in ('sha3_224', 'sha3_256', 'sha3_384', 'sha3_512', 'blake2b'):
        h = getattr(hashlib, name)(d)
        print(n, name, h.hexdigest()[:40], h.hexdigest()[-8:], h.digest_size, h.block_size, h.name)
print(hashlib.blake2b(b'abc', digest_size=16).hexdigest(), hashlib.blake2b(b'abc', key=b'secret', digest_size=20).hexdigest())
print(hashlib.blake2b(key=b'k').hexdigest()[:32], hashlib.blake2b(bytes(128), key=b'k'*64).hexdigest()[:32])
h = hashlib.blake2b(digest_size=32); h.update(b'ab'); h.update(b'c' * 300); print(h.hexdigest())
print(hashlib.new('sha3_256', b'x').hexdigest()[:20], hashlib.new('blake2b', b'x').hexdigest()[:20], hashlib.new('SHA256', b'x').hexdigest()[:20])
print(hmac.new(b'k', b'msg', hashlib.sha3_256).hexdigest())
print(hmac.new(b'k' * 200, b'msg', 'blake2b').hexdigest()[:40])
print(hmac.new(b'k', b'msg', hashlib.sha512).hexdigest()[:40])
print(hmac.new(b'k', b'msg', hashlib.sha512).hexdigest()[:40])
for name in ('sha1', 'sha256', 'sha512', 'md5'):
    print(hashlib.pbkdf2_hmac(name, b'password', b'salt', 1).hex()[:40], hashlib.pbkdf2_hmac(name, b'p' * 200, b'salt' * 20, 100, 50).hex())
print(hashlib.pbkdf2_hmac(hash_name='sha256', password=b'a', salt=b'b', iterations=2, dklen=10).hex())
print(len(hashlib.pbkdf2_hmac('sha256', b'pw', b'salt', 100000)))
