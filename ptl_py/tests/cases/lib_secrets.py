import random
import secrets
import string


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


print(len(secrets.token_bytes()), len(secrets.token_bytes(5)), secrets.token_bytes(0))
print(len(secrets.token_hex()), len(secrets.token_hex(8)), len(secrets.token_urlsafe()), len(secrets.token_urlsafe(10)))
t = secrets.token_urlsafe(100)
print(set(t) <= set(string.ascii_letters + string.digits + '-_'), secrets.token_hex(16) != secrets.token_hex(16))
alphabet = string.ascii_letters + string.digits
pw = ''.join(secrets.choice(alphabet) for i in range(12))
print(len(pw), all(c in alphabet for c in pw))
vals = [secrets.randbelow(10) for _ in range(300)]
print(min(vals), max(vals), len(set(vals)))
print(0 <= secrets.randbits(16) < 65536, secrets.randbits(0))
p(lambda: secrets.randbelow(0))
p(lambda: secrets.choice([]))
p(lambda: secrets.compare_digest('a', 'a'))
r = secrets.SystemRandom()
print(1 <= r.randint(1, 6) <= 6, 0.0 <= r.random() < 1.0, isinstance(r, random.Random), sorted(r.sample(range(5), 5)))
random.seed(1)
a = random.random()
random.seed(1)
secrets.token_bytes(4)
print(random.random() == a)
