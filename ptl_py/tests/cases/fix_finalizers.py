# __del__ runs when the last reference goes, and a generator that is dropped inside
# try / with runs its exits.
import atexit
import gc


class Res:
    live = 0

    def __init__(self, name):
        self.name = name
        Res.live += 1

    def __del__(self):
        Res.live -= 1
        print("release", self.name, Res.live)


class Guard:
    def __init__(self, tag):
        self.tag = tag

    def __enter__(self):
        print("enter", self.tag)
        return self

    def __exit__(self, *exc):
        print("exit", self.tag, exc[0].__name__ if exc[0] else None)


def numbers():
    with Guard("numbers"):
        try:
            yield 1
            yield 2
            yield 3
        finally:
            print("finally numbers")


def chain():
    try:
        yield from numbers()
    finally:
        print("finally chain")


def first(gen):
    for value in gen:
        return value


def local():
    r = Res("local")
    print("in local")


def passes():
    r = Res("returned")
    return r


local()
print("after local")
x = passes()
print("got", x.name)
x = None
print("unset")
Res("temporary")
print("after temporary")
items = [Res("a"), Res("b"), Res("c")]
items.pop()
print("popped")
items[0] = None
print("replaced")
del items
print("deleted")
d = {"k": Res("in dict")}
del d["k"]
print("dict entry gone")
r = Res("one")
alias = r
del r
print("alias keeps it")
del alias
print("gone")

print(first(numbers()))
print(first(chain()))
g = chain()
print(next(g))
del g
print("after del g")
for n in numbers():
    if n == 2:
        break
print("after break")
done = numbers()
print(list(done))


class Noisy:
    def __del__(self):
        raise RuntimeError("ignored")


n = Noisy()
del n
print("after noisy")


class Keeper:
    kept = []

    def __del__(self):
        print("keeper del")
        Keeper.kept.append(self)


Keeper()
print("resurrected", len(Keeper.kept))
Keeper.kept.clear()
print("cleared", len(Keeper.kept))


class Child(Res):
    pass


for i in range(3):
    c = Child(f"child{i}")
print("loop done")
gc.collect()


def fail():
    r = Res("during error")
    raise ValueError("boom")


try:
    fail()
except ValueError as e:
    print("caught", e)
print("after except")

atexit.register(lambda: print("atexit runs first"))
holder = {"list": [Res("held in list")]}
last = Res("last")
pending = numbers()
next(pending)
print("end of program")
