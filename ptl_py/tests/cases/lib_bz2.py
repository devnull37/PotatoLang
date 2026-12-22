import bz2
import hashlib
import io

text = b'the quick brown potato jumps over the lazy dog. ' * 40 + bytes(range(256)) + b'a' * 1000 + b'xyxy' * 300 + b'\0' * 7
small = b'hello hello hello\n'
for data in (b'', b'a', b'aaaa', b'aaaaa', b'ab' * 500, b'z' * 100000, small, text):
    packed = bz2.compress(data)
    print(len(data), packed[:4], bz2.decompress(packed) == data)
c = bz2.BZ2Compressor(1)
out = c.compress(small) + c.compress(small) + c.flush()
print(out[:4], bz2.decompress(out))
d = bz2.BZ2Decompressor()
got = b''
for i in range(0, len(out), 7):
    got += d.decompress(out[i:i + 7])
print(got, d.eof, d.needs_input, d.unused_data)
d = bz2.BZ2Decompressor()
print(d.decompress(out + b'extra', 5), d.eof, d.needs_input, d.decompress(b'', 100), d.eof, d.unused_data)
try:
    d.decompress(b'x')
except EOFError as e:
    print(e)
print(bz2.decompress(out + bz2.compress(b'more')), bz2.decompress(out + b'garbage'))
for bad in (b'junk', out[:-3], b'BZh9' + b'\x00' * 20):
    try:
        bz2.decompress(bad)
    except (OSError, ValueError) as e:
        print(type(e).__name__, e)
damaged = bytearray(out)
damaged[11] ^= 1
try:
    bz2.decompress(bytes(damaged))
except OSError as e:
    print(e)

# streams written by the reference implementation
for hexed in ('425a683931415926535968f12ee80002a7ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffb00159a1b476a8c4d304c4c000000980009800026002600000001a00000004c6898000000134c009800000000004c0400000000000000004c00000000000000002600000000000000000000000000013013036aa829bd23499a6a68d00698800d00d00000001ea00000d07a8da83d23400000000000000000000000069a000000021593368d644f8c367d7e74ff2380817104e6490725934249e5129954ae592d9742c4c345a01ea01da02e0807880bba019a01e201b08269359b4de7139899d4ee793d9f4fee8808a81393a3b3c3d3e3ffe2020a121a222a323a424a525a626a727a828a929aa2aab2bac2cad2dae2eb4afaab030b131b232b333b4373f4bfccd28bbda01e201a14f405d63100eda20231202f0f50157ad201e3fa40531ea01b377e4037405e99a01d3861011a80be374038403a7a807d4057d00c90104c201ab440394041a0235aa0186100f8081dc2202c4c201ca02018403864801b1506080000061e0800005c0a7b7c7d7e7f808182838485868788898a8b8c8d8e8f9091929394959697fd4c4ccd049b9fa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1fff93f82f309e9ebedee2ee48a70a120d1e25dd00',
              '425a6831314159265359e4aa5cd80000c79180400001201c00200030c002950c9a22e08ba22f08b045a22f8bb9229c284872552e6c00425a6835314159265359767c701e00000881800e0188002000223f541a0c031a88e478bb9229c28483b3e380f0'):
    out = bz2.decompress(bytes.fromhex(hexed))
    print(len(out), hashlib.sha256(out).hexdigest(), out[:20], out[-12:])
with bz2.open('t.bz2', 'wt') as f:
    f.write('line one\nline two\n')
with bz2.open('t.bz2', 'rt') as f:
    print(f.read().split('\n'))
with bz2.open('t.bz2', 'rt') as f:
    print([line for line in f])
with bz2.BZ2File('t.bz2') as f:
    print(f.readline(), f.read(4), f.tell(), f.read(), f.mode, f.readable(), f.writable())
    print(f.closed)
print(f.closed)
buf = io.BytesIO()
with bz2.BZ2File(buf, 'w') as f:
    f.write(b'into a buffer')
    print(f.tell())
print(bz2.decompress(buf.getvalue()))
for args in (('t.bz2', 'q'), ('t.bz2', 'rb', 0)):
    try:
        bz2.open(*args)
    except ValueError as e:
        print(e)
import os
os.remove('t.bz2')
