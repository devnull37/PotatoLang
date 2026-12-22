import hashlib
import hmac


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


h = hmac.new(b'secret', b'message', hashlib.sha256)
print(h.hexdigest(), h.digest_size, h.block_size, h.name)
for mod in ['md5', 'sha1', 'sha224', 'sha384', 'sha512', 'SHA256']:
    x = hmac.new(b'k' * 200, digestmod=mod)
    x.update(b'abc')
    x.update(b'def')
    print(mod, x.hexdigest()[:48], x.digest_size, x.block_size)
    y = x.copy()
    y.update(b'!')
    print(y.hexdigest()[:24], x.hexdigest()[:24])
print(hmac.digest(b'key', b'The quick brown fox', 'sha256').hex())
print(hmac.new(bytearray(b'key'), digestmod=hashlib.sha1).hexdigest())
p(lambda: hmac.new('key', b'm', 'sha256'))
p(lambda: hmac.new(b'key', b'm'))
p(lambda: hmac.compare_digest('abc', 'abc'))
p(lambda: hmac.compare_digest(b'abc', b'abd'))
p(lambda: hmac.compare_digest(bytearray(b'a'), b'a'))
p(lambda: hmac.compare_digest('é', 'é'))
p(lambda: hmac.compare_digest('a', b'a'))
p(lambda: hmac.compare_digest(1, b'a'))
p(lambda: isinstance(h, hmac.HMAC))
