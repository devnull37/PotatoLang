import binascii
import random
import zlib


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


# short inputs compress to the same bytes as CPython
for d in [b'', b'a', b'hello', b'hello hello hello hello', b'abcabcabcabc' * 20,
          b'The quick brown fox jumps over the lazy dog. The quick brown fox.', bytes(range(64))]:
    for level in (-1, 0, 1, 6, 9):
        c = zlib.compress(d, level)
        print(len(d), level, len(c), c.hex() if len(c) < 90 else c[:20].hex(), zlib.decompress(c) == d)
    print(zlib.crc32(d), zlib.adler32(d), binascii.crc32(d))
for wbits in (-15, 31, 9, 12):
    c = zlib.compress(b'window bits ' * 5, wbits=wbits)
    print(wbits, c.hex(), zlib.decompress(c, wbits=wbits))
print(zlib.decompress(zlib.compress(b'auto', wbits=31), wbits=47), zlib.decompress(zlib.compress(b'auto2'), 47))

r = random.Random(3)
big = bytes(r.randrange(256) for _ in range(3000))
text = ' '.join(r.choice(['alpha', 'beta', 'gamma', 'delta']) for _ in range(2000)).encode()
runs = b'x' * 70000 + b'yz' * 3000
for d in (big, text, runs):
    for level in (1, 6, 9, 0):
        c = zlib.compress(d, level)
        print(len(d), level, zlib.decompress(c) == d, len(c) < len(d) * 1.01 + 20, zlib.adler32(d), zlib.crc32(d))
print(len(zlib.compress(text)) < len(text) // 2, len(zlib.compress(runs)) < 1000)

# a dynamic Huffman block made by zlib
dynamic = bytes.fromhex('78da5d8e511280200844afe2e560f24766ccace3174b60f1a1eeea7317ae93cad83a51d9ebe58a2635f88f7a162b2ccd0196a3bf729c02421f55e3445682602307c279f43b629f116b23acc67ce99d08b3cdb188fe816b9ae4ac339a35eb06b6bb69d9')
print(zlib.decompress(dynamic))
print(zlib.crc32(b'world', zlib.crc32(b'hello ')), zlib.crc32(b'hello world'), zlib.adler32(b'world', zlib.adler32(b'hello ')),
      zlib.adler32(b'hello world'))
print(zlib.adler32(b'\xff' * 100000), zlib.crc32(b'\xff' * 100000))

co = zlib.compressobj()
parts = co.compress(b'first ') + co.compress(b'second ') + co.compress(b'third') + co.flush()
print(zlib.decompress(parts), parts.hex())
co = zlib.compressobj(9, zlib.DEFLATED, -15)
raw = co.compress(b'raw stream raw stream') + co.flush()
print(zlib.decompress(raw, -15), raw.hex())
co = zlib.compressobj()
chunks = [co.compress(b'sync one '), co.flush(zlib.Z_SYNC_FLUSH), co.compress(b'sync two'), co.flush()]
print(zlib.decompress(b''.join(chunks)))
do = zlib.decompressobj()
stream = zlib.compress(b'streamed data ' * 3) + b'EXTRA'
out = b''
for i in range(0, len(stream), 4):
    out += do.decompress(stream[i:i + 4])
out += do.flush()
print(out, do.eof, do.unused_data)

for bad in [b'', b'x', b'xx', b'x\x9c', b'x\x9c\x03', zlib.compress(b'hello')[:-1], b'x\x9c\x07\x00',
            zlib.compress(b'hello')[:-4] + b'abcd', b'garbage']:
    p(lambda: zlib.decompress(bad))
p(lambda: zlib.compress('str'))
p(lambda: zlib.compress(b'', 11))
p(lambda: zlib.compress(bytearray(b'ba')))
print(zlib.MAX_WBITS, zlib.DEFLATED, zlib.Z_BEST_COMPRESSION, zlib.Z_DEFAULT_COMPRESSION, zlib.error.__name__)
