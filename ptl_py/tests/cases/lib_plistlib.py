import datetime
import io
import plistlib
from plistlib import FMT_BINARY, FMT_XML, UID, InvalidFileException

value = {
    'name': 'Potato <&> "quoted"', 'count': 42, 'neg': -7, 'big': 2 ** 63 + 5, 'small': 255, 'mid': 65536, 'ratio': 1.5, 'yes': True,
    'no': False, 'blob': bytes(range(100)), 'when': datetime.datetime(2024, 3, 5, 14, 30, 15), 'list': [1, [2, []], {}, 'x\r\ny'],
    'uni': 'caf\u00e9 \u4e16', 'nested': {'b': (1, 2), 'a': {'deep': [bytearray(b'abc')]}}, 'empty': '', 'long': 'z' * 30,
}
xml = plistlib.dumps(value)
print(xml.decode())
back = plistlib.loads(xml)
print(back == {**value, 'list': [1, [2, []], {}, 'x\ny'], 'nested': {'b': [1, 2], 'a': {'deep': [b'abc']}}}, list(back)[:3])
b = plistlib.dumps(value, fmt=FMT_BINARY)
print(len(b), b[:8], b[-32:].hex())
print(b.hex())
print(plistlib.loads(b) == plistlib.loads(plistlib.dumps(value)), plistlib.loads(b, fmt=FMT_BINARY)['when'])
print(plistlib.dumps({'z': 1, 'a': 2}, sort_keys=False).count(b'<key>'), list(plistlib.loads(plistlib.dumps({'z': 1, 'a': 2}, sort_keys=False))))
print(plistlib.dumps({1: 2, 'k': 3}, skipkeys=True, sort_keys=False).split(b'\n')[3:6])
many = list(range(300)) + ['s%d' % i for i in range(20)]
m = plistlib.dumps(many, fmt=FMT_BINARY)
print(len(m), plistlib.loads(m) == many, m[:20].hex())
u = plistlib.dumps([UID(1), UID(70000)], fmt=FMT_BINARY)
print(u.hex(), plistlib.loads(u), UID(3) == UID(3))
for bad in ({1: 2}, {'a': object()}, 2 ** 64, 'bad\x00char'):
    for fmt in (FMT_XML, FMT_BINARY):
        try:
            out = plistlib.dumps(bad, fmt=fmt)
            print('ok', len(out))
        except (TypeError, OverflowError, ValueError) as e:
            print(type(e).__name__, str(e)[:40] if 'object' not in str(e) else type(e).__name__)
for bad in (b'', b'junk', b'<?xml version="1.0"?><plist><dict><key>a</key></dict></plist>', b'bplist00junk'):
    try:
        print(plistlib.loads(bad))
    except InvalidFileException as e:
        print('InvalidFileException', isinstance(e, ValueError))
    except Exception as e:
        print(type(e).__name__, e)
doc = b'''<?xml version="1.0"?>
<!DOCTYPE plist PUBLIC "x" "y">
<plist version="1.0">
<!-- comment -->
<array><string><![CDATA[a<b]]></string><string>&lt;tag&gt; &#65;&#x42;</string><integer>0x1F</integer><date>2001-01-01T00:00:00Z</date><true/><string/></array>
</plist>'''
print(plistlib.loads(doc))
buf = io.BytesIO()
plistlib.dump(['a'], buf)
buf.seek(0)
print(plistlib.load(buf), FMT_XML, FMT_BINARY.name)
with open('p.plist', 'wb') as f:
    plistlib.dump({'k': [1, 2, 3]}, f, fmt=plistlib.FMT_BINARY)
with open('p.plist', 'rb') as f:
    print(plistlib.load(f))
import os
os.remove('p.plist')
