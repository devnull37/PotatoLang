import mimetypes
import pathlib

mimetypes.knownfiles.clear()

URLS = ['a.tar.gz', 'a.tgz', 'a.TGZ', 'a.svgz', 'x.txt.bz2', 'file.unknown', 'noext', 'data:,abc', 'data:text/x-foo;base64,aaaa', 'data:base64,xx',
        'data:nocomma', 'http://h/x.html?q=1', 'http://h/x.tar.xz#f', 'a.JPG', 'a.Gz', 'a.tar.Z', 'a.py', '/p.q/r', '.bashrc', 'a.', 'C:/x.zip',
        'ftp://x/y.md', 'photo.jpeg', 'logo.svg', 'data.csv', 'page.htm', 'mod.wasm', 'f.json', 'f.xml', 'f.yaml', 'f.toml', 'f.mp3', 'f.mp4',
        'f.webp', 'f.avif', 'f.woff2', 'f.pdf', 'f.docx', 'f.xlsx', 'f.ico', 'f.midi', 'f.mid', 'f.xul', 'f.rtf']
for u in URLS:
    print(u, mimetypes.guess_type(u), mimetypes.guess_type(u, strict=False), mimetypes.guess_file_type(u))
print(mimetypes.guess_type(pathlib.PurePosixPath('a/b.css')))
for t in ('text/plain', 'TEXT/HTML', 'image/jpeg', 'image/jpg', 'application/octet-stream', 'video/mp4', 'nope/x', 'application/x-tar', 'audio/midi'):
    print(t, mimetypes.guess_extension(t), mimetypes.guess_all_extensions(t), mimetypes.guess_extension(t, False), mimetypes.guess_all_extensions(t, strict=False))
print(len(mimetypes.types_map) > 100, mimetypes.types_map['.txt'], mimetypes.common_types['.jpg'])
print(sorted(mimetypes.suffix_map.items()), sorted(mimetypes.encodings_map.items()))
mimetypes.add_type('x/y', '.txt')
mimetypes.add_type('application/x-potato', '.potato')
mimetypes.add_type('a/b', '.loose', strict=False)
print(mimetypes.guess_type('n.txt'), mimetypes.guess_type('n.potato'), mimetypes.guess_extension('application/x-potato'))
print(mimetypes.guess_type('n.loose'), mimetypes.guess_type('n.loose', strict=False), mimetypes.guess_all_extensions('text/plain')[:3])
m = mimetypes.MimeTypes()
print(m.guess_type('n.txt'), m.guess_type('n.potato'), m.types_map[True]['.js'], m.types_map[False]['.pict'])
with open('mime.types', 'w') as f:
    f.write('# a comment\ntext/x-spud spud tater # more\n\nimage/x-eye eye\n')
m.read('mime.types')
print(m.guess_type('a.spud'), m.guess_type('a.tater'), m.guess_type('a.eye'), m.guess_type('a.more'))
print(sorted(set(mimetypes.read_mime_types('mime.types').items()) - set(mimetypes._types_map_default.items()))[:5])
print(mimetypes.read_mime_types('missing.types'))
import os
os.remove('mime.types')
