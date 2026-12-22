# bytes and bytearray methods with their optional arguments, class methods
# reached through an instance, and %-formatting of bytes.
data = b"one two  three two one"

def show(label, f):
    try:
        print(label, repr(f()))
    except Exception as e:
        print(label, type(e).__name__, e)

show("replace", lambda: (data.replace(b"two", b"2", 1), data.replace(b"o", b"0", -1), b"abc".replace(b"", b"-"), b"abc".replace(b"", b"-", 2)))
show("split", lambda: (data.split(), data.split(maxsplit=1), data.split(b"two"), data.split(sep=b" ", maxsplit=2)))
show("rsplit", lambda: (data.rsplit(maxsplit=1), data.rsplit(b"two", 1), b"a,b,c".rsplit(b",", 1), b"  x  ".rsplit()))
show("splitlines", lambda: (b"a\nb\r\nc\rd".splitlines(), b"a\nb\r\n".splitlines(True), b"a\x0bb".splitlines()))
show("startswith", lambda: (data.startswith(b"two", 4), data.startswith((b"x", b"one")), data.endswith(b"two", 0, 7), data.endswith(b"one")))
show("find", lambda: (data.find(b"two"), data.rfind(b"two"), data.rindex(b"two"), data.index(111, 3), data.count(b"o"), data.count(b"", 2, 4), data.find(b"", 99)))
show("hex", lambda: (b"\x01\x02\x03\x04\x05".hex(":"), b"\x01\x02\x03\x04\x05".hex("-", 2), b"\x01\x02\x03\x04\x05".hex(" ", -2), b"ab".hex(b"."), b"ab".hex(bytes_per_sep=2)))
show("case", lambda: (b"hello World".title(), b"HeLLo".swapcase(), b"abC dE".capitalize(), b"Ab Cd".istitle(), b"ab".isascii(), b"\xff".isascii()))
show("pad", lambda: (b"7".zfill(3), b"-7".zfill(4), b"a\tbb\tc".expandtabs(4), b"ab".center(6, b"*"), b"ab".rjust(4), b"a\x0bb".split()))
show("strip", lambda: (b"  xy  ".strip(), b"xxyxx".lstrip(b"x"), b"xxyxx".rstrip(b"x")))
show("translate", lambda: (b"abc".translate(bytes.maketrans(b"ab", b"xy")), b"abc".translate(None, delete=b"a"), b"abc".translate(bytearray.maketrans(b"c", b"C"), b"b")))
show("partition", lambda: (b"k=v".partition(b"="), b"k=v".rpartition(b"?")))
show("empty sep", lambda: b"a".split(b""))
show("bad table", lambda: b"a".translate(b"x"))
show("bytearray", lambda: (bytearray(b"a b c").split(maxsplit=1), bytearray(b"abc").replace(b"b", b"BB"), bytearray(b"ab").hex("-"), bytearray(b"ab").swapcase()))

show("percent b", lambda: (b"%s=%b" % (b"k", bytearray(b"v")), b"%5s|" % b"ab", b"%-5b|" % b"ab"))
show("percent c", lambda: (b"%c%c" % (65, b"b"), b"%d %05.1f %x" % (3, 2.5, 255), b"%r %a" % ("é", b"x")))
show("percent key", lambda: b"%(a)s-%(a)d" % {b"a": 5} if False else b"%(a)d" % {b"a": 5})
show("percent bytearray", lambda: bytearray(b"%d!") % 9)
show("percent str arg", lambda: b"%s" % "x")
show("percent c range", lambda: b"%c" % 256)

# class methods through an instance
show("fromkeys", lambda: {}.fromkeys("ab", 0))
show("maketrans", lambda: "abc".translate("".maketrans("a", "z")))
show("from_bytes", lambda: (0).from_bytes(b"\x01\x00", "big"))
show("fromhex", lambda: (b"".fromhex("dead beef"), bytearray().fromhex("00ff"), (1.0).fromhex("0x1.8p1")))

class Money(int):
    pass

show("subclass from_bytes", lambda: type(Money(1).from_bytes(b"\x05", "big")).__name__)
print("hasattr", hasattr({}, "fromkeys"), hasattr("", "maketrans"), hasattr(0, "from_bytes"))
