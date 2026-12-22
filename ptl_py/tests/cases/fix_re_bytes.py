# Regular expressions on bytes give bytes back; kinds may not be mixed; errors without a position.
import re

m = re.match(rb"(?P<k>\w+)=(\d+)?", b"key= rest")
print(m.group(0), m.group("k"), m.group(2), m.groups(), m.groups(b"-"), m.groupdict(), m[1], m.string, m.span())
print(m)
p = re.compile(b"a+")
print(p, p.pattern, p.flags, re.compile("a+"), re.compile("a+").pattern)
print(p.match(b"aaa").group(), p.findall(b"a aa b aaa"), p.split(b"xaayaz"), p.sub(b"-", b"banana"), p.subn(rb"<\g<0>>", b"aab"))
print(p.sub(lambda m: m.group().upper(), b"banana"), [x.group() for x in p.finditer(bytearray(b"aa-a"))])
print(re.findall(rb"(\w)(\d)", b"a1 b2"), re.split(rb"(\s+)", b"a  b c"), re.search(rb"\w+", "é ab".encode("latin-1")).group())
print(m.expand(rb"\1!"), re.escape(b"a.b"), re.fullmatch(rb"[^,]*", memoryview(b"xy")).group())
for pattern, text in (("a", b"a"), (b"a", "a")):
    try:
        re.search(pattern, text)
    except TypeError as e:
        print(e)
for bad in ("(?<=a+)b", "a{4294967296}", "(?<=(a)|bb)c"):
    try:
        re.compile(bad)
    except re.error as e:
        print(type(e).__name__, e, e.pos)
    except (OverflowError, ValueError) as e:
        print(type(e).__name__, e)
try:
    re.compile("a", re.ASCII | re.UNICODE)
except ValueError as e:
    print(e)
try:
    re.compile("(ab")
except re.error as e:
    print(e, e.pos)
