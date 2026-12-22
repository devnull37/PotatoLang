import codecs
import io
import os


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


print(codecs.BOM_UTF8, codecs.BOM, codecs.BOM_UTF16_LE, codecs.BOM_UTF16_BE, codecs.BOM_UTF32)
for name in ['UTF8', 'utf_8', 'latin1', 'Latin-1', 'us-ascii', 'utf-16', 'utf_16_le', 'windows-1252', 'rot13',
             'hex_codec', 'base_64', 'zip', 'unicode-escape', 'utf-8-sig', 'U8', 'iso-8859-1', 'UTF 8']:
    print(name, codecs.lookup(name).name)
def kind(f, base=ValueError):
    try:
        print(repr(f()))
    except base as e:
        print('!', base.__name__)


text = 'héllo €\U0001F600\n\t\\'
for enc in ['utf-8', 'utf-8-sig', 'utf-16', 'utf-16-le', 'utf-32', 'utf-32-be', 'unicode_escape',
            'raw_unicode_escape']:
    data = codecs.encode(text, enc)
    print(enc, data)
    print(codecs.decode(data, enc) == text)
print(codecs.encode('héllo', 'latin-1'), codecs.decode(b'h\xe9', 'latin1'), codecs.encode('abc'))
print(codecs.encode('a€é', 'cp1252'), codecs.decode(b'\x80\x93hi\x94\xe9', 'cp1252'))
print(codecs.encode('aé€', 'ascii', 'replace'), codecs.encode('aé€', 'ascii', 'ignore'))
print(codecs.encode('Hello, World! é', 'rot13'), codecs.decode('Uryyb', 'rot_13'))
print(codecs.encode(b'abc\x00\xff', 'hex'), codecs.decode(b'616263', 'hex'))
print(codecs.encode(bytes(range(70)), 'base64'))
print(codecs.decode(b'YWJjZA==\n', 'base64'))
print(codecs.decode(codecs.encode(b'zz' * 20, 'zlib'), 'zlib'))
print(codecs.decode(b'a\\n\\x41\\u20ac\\101\\q', 'unicode_escape').encode())
p(lambda: codecs.encode(b'a', 'utf-8'))
p(lambda: codecs.decode('a', 'utf-8'))
p(lambda: codecs.lookup('nope'))
kind(lambda: codecs.decode(b'zz', 'hex'))
kind(lambda: codecs.decode(b'abc', 'hex'))
kind(lambda: codecs.decode(b'\x81', 'cp1252'))
kind(lambda: codecs.encode('\x81', 'cp1252'))
p(lambda: codecs.decode(b'\xff', 'utf-8'))
kind(lambda: codecs.decode(b'\\x4', 'unicode_escape'))
p(lambda: codecs.getencoder('utf-8')('hé'))
p(lambda: codecs.getdecoder('utf-8')(b'h\xc3\xa9'))

decoder = codecs.getincrementaldecoder('utf-8')()
data = 'aé€\U0001F600z'.encode()
print([decoder.decode(data[i:i + 1]) for i in range(len(data))], repr(decoder.decode(b'', True)))
kind(lambda: codecs.getincrementaldecoder('utf-8')().decode(b'\xe2\x82', True))
for enc in ['utf-16', 'utf-8-sig', 'utf-32']:
    d = codecs.getincrementaldecoder(enc)()
    raw = codecs.encode('hi €', enc)
    print(enc, ''.join(d.decode(raw[i:i + 3]) for i in range(0, len(raw), 3)) + d.decode(b'', True))
    e = codecs.getincrementalencoder(enc)()
    print(e.encode('a') + e.encode('b'))

buf = io.BytesIO()
writer = codecs.getwriter('utf-8')(buf)
writer.write('héllo\n')
writer.writelines(['a\n', 'b\n'])
print(buf.getvalue())
reader = codecs.getreader('utf-8')(io.BytesIO(buf.getvalue()))
print(repr(reader.readline()), repr(reader.read(2)), repr(reader.read()))
print(list(codecs.getreader('utf-8')(io.BytesIO(b'1\n2\n'))))

with codecs.open('lib_codecs_tmp.txt', 'w', 'utf-8') as f:
    f.write('première ligne\n')
    f.write('second\n')
with codecs.open('lib_codecs_tmp.txt', 'r', encoding='utf-8') as f:
    print(repr(f.readline()), repr(f.read()))
with codecs.open('lib_codecs_tmp.txt', encoding='utf-8') as f:
    print([line.strip() for line in f])
with codecs.open('lib_codecs_tmp.txt', 'rb') as f:
    print(f.read()[:10])
with codecs.open('lib_codecs_tmp.txt', 'w', 'utf-16') as f:
    f.write('ab')
    f.write('cd')
with open('lib_codecs_tmp.txt', 'rb') as f:
    print(f.read())
os.remove('lib_codecs_tmp.txt')
