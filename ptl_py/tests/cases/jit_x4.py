import random, math
random.seed(3)
class R2(random.Random):
    def random(self): return 0.25
class R3(random.Random): pass
def f(n):
    s = 0.0; r = random.Random(5); q = R2(1); z = R3(9)
    for i in range(n):
        s += random.random() + r.random() * 2 + q.random() + z.random()
        if i % 1000 == 0: s += random.randint(1, 6) + r.choice([1, 2, 3])
    return s
print(f(20000), random.random())
def g(n):
    s = 0.0; k = 0
    for i in range(n):
        x = i / 7 - 100
        s += math.sin(x) + math.cos(i) + math.tan(x) + math.exp(x / 100)
        try: s += math.log(x)
        except ValueError as e: k += 1; m = str(e)
        if i % 3000 == 0:
            for v in (float("inf"), float("nan"), -float("inf"), 1e308, 10**400 if i else 5, True):
                for fn in (math.sin, math.exp, math.log, math.cos):
                    try: r = fn(v); s += r if r == r and abs(r) < 1e300 else 1
                    except (ValueError, OverflowError) as e: k += len(str(e))
    return s, k, m
print(g(9000))
def h(v):
    try: return math.exp(v)
    except OverflowError as e: return str(e)
print([h(i) for i in range(9000)][700:712])
