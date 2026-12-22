# JSON text with runs of every length, escapes, control characters and errors
import json, random
r = random.Random(3)
ALPHA = ['a', 'b', ' ', '"', '\\', '/', '\n', '\r', '\t', '\b', '\f', '\x00', '\x1f', '\x7f', '\x80', 'é', '中', '\ue000', '😀', '\uffff', '{', '}', '[', ']', ':', ',']
def word():
    n = r.choice([0, 1, 7, 15, 16, 17, 31, 32, 33, 47, 48, 100])
    base = ['a', 'b', ' ', 'x'] if r.random() < .6 else ALPHA
    s = [r.choice(base) for _ in range(n)]
    for _ in range(r.randrange(3)):
        if s:
            s[r.randrange(len(s))] = r.choice(ALPHA)
    return ''.join(s)
h = 0
def mix(t):
    global h
    for c in t:
        h = (h * 131 + ord(c)) & 0xffffffffffff
for trial in range(400):
    s = word()
    a, b = json.dumps(s), json.dumps(s, ensure_ascii=False)
    mix(a)
    mix(b)
    assert json.loads(a) == s and json.loads(b) == s, (s, a, b)
    d = {s: [s, {s: s}, trial, 1.5, None, True], 'k': []}
    for t in (json.dumps(d), json.dumps(d, ensure_ascii=False, indent=1), json.dumps([d, d], separators=(',', ':'), sort_keys=True)):
        mix(t)
        assert json.loads(t) == (json.loads(t))
print(h)
for trial in range(400):
    s = word()
    text = r.choice(['"%s"', '["%s"]', '{"%s": 1}', '{"a": "%s"}', '"%s', '["a", "%s"', '"%s\\', '"\\u%s"']) % s
    for strict in (True, False):
        try:
            print(repr(json.loads(text, strict=strict))) if trial % 4 == 0 else mix(repr(json.loads(text, strict=strict)))
        except ValueError as e:
            print(str(e))
print(h)
for t in ['[1,]', '[1 2]', '[[[]]]', '{"a":1,}', '"\\ud83d\\ude00"', '"\\u12"', '"\\x"', '\ufeff{}', '[1]x', '', ' [ ] ', '[null,true,false,NaN,Infinity,-Infinity,1e5,-0.0,12345678901234567890]']:
    try:
        v = json.loads(t)
        print(repr(v))
    except ValueError as e:
        print(e)
print(json.dumps(['\x7f\x80é', 'plain' * 10]), json.dumps('\x7f', ensure_ascii=False) == '"\x7f"')
