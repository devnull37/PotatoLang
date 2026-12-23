import requests, subprocess
from ptl_verify import needs
HANDLERS = {}
HOOKS = []
def fetch(u): return requests.get(u).text
def pure(x): return x + 1
HANDLERS['fetch'] = fetch
HOOKS.append(pure)
def by_name(name): return HANDLERS[name]('a')
def hooks():
    for h in HOOKS: h(1)
def each():
    for name, h in HANDLERS.items(): h(name)
class Bus:
    def __init__(self): self.handlers = {}
    def on(self, name, fn): self.handlers.setdefault(name, []).append(fn)
    def hook(self, name):
        def deco(fn):
            self.handlers[name].append(fn)
            return fn
        return deco
    def emit(self, name, data):
        for fn in self.handlers.get(name, []): fn(data)
bus = Bus()
@bus.hook('save')
def on_save(d): open('x', 'w').write(d)
def setup():
    bus.on('mail', fetch)
def run(d): bus.emit('save', d)
class App: pass
def make():
    app = App()
    app.http = requests.Session()
    return app
def use():
    make().http.get('u')
class Shape:
    def area(self): return 1
    def dump(self): open('y','w')
def fields(s: Shape, n): return getattr(s, n)
def kind(s: Shape): return type(s).dump(s)
class P:
    def __truediv__(self, o): return open(o)
def slash(p: P): return p / 'a'
def show(s: Shape): return f'{s}' + str(s) + repr([s]) + str(len('a'))
