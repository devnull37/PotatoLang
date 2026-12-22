# searches that work in blocks: matches at block edges, limits, both directions, str and bytes
def show(h, p, rep):
    b, q = h.encode(), p.encode()
    print(len(h), h.find(p), h.rfind(p), h.count(p), p in h)
    for k in (-1, 0, 1, 2):
        parts = h.split(p, k)
        print(k, len(parts), parts[:2], parts[-2:], h.rsplit(p, k)[-2:])
        r = h.replace(p, rep, k)
        print(k, len(r), r[:40], r[-40:], b.replace(q, rep.encode(), k) == r.encode(), b.split(q, k) == [x.encode() for x in parts])
    print(h.partition(p)[2][:20], h.rpartition(p)[0][-20:], b.rfind(q), b.count(q))


for n in (31, 32, 33, 64, 65, 600):
    for at in (0, 1, n // 2, n - 3):
        h = "." * at + "abc" + "." * (n - 3 - at)
        print(n, at, h.find("abc"), h.rfind("abc"), h.count("abc"), len(h.replace("abc", "")), h.split("abc") == [h[:at], h[at + 3:]])

text = "The quick brown fox jumps over the lazy dog. " * 120
show(text, "the", "THE")
show(text, "o", "oo")
show(text, "dog. The", "")
show(text, "zebra", "x")
show(text, text[100:180], "-")
show("a" * 3000, "a" * 40 + "b", "x")
show("a" * 3000, "b" + "a" * 40, "x")
show("a" * 3000, "a" * 70, "x")
show("ab" * 2000, "ab" * 35 + "b", "x")
show("zażółć gęślą " * 90, "gęś", "ges")
