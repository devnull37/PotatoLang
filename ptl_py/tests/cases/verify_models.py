# model checks: `eventually`, `waits`, `fair`, and the real code beside the model
import random
import re

import ptl_verify
from ptl_verify import Model, check


class Light(Model):
    """red -> green -> yellow -> red"""
    def init(self): return 'red'
    def actions(self, state): return ['next']
    def step(self, state, action): return {'red': 'green', 'green': 'yellow', 'yellow': 'red'}[state]
    def eventually(self, state): return state == 'green'
    def waits(self, state): return True


class Stuck(Light):
    def step(self, state, action): return {'red': 'yellow', 'green': 'yellow', 'yellow': 'red'}[state]


class Ends(Model):
    def init(self): return 0
    def actions(self, state): return [1, 2]
    def step(self, state, action): return state + action if state + action <= 4 else None
    def eventually(self, state): return state == 3


class Retry(Model):
    """A message can get lost, and is sent again."""
    def init(self): return ('new', 0)
    def actions(self, state): return ['send', 'lose', 'arrive']
    def step(self, state, action):
        where, tries = state
        if action == 'send' and where == 'new': return ('way', min(tries + 1, 2))
        if action == 'lose' and where == 'way': return ('new', tries)
        if action == 'arrive' and where == 'way': return ('there', tries)
    def eventually(self, state): return state[0] == 'there'


class Queue(Model):
    """Two workers and a clock. The first one always gets a turn."""
    def init(self): return (0, 0)
    def actions(self, state): return ['tick', 'work']
    def step(self, state, action):
        clock, done = state
        return (1 - clock, done) if action == 'tick' else (clock, 1) if not done else None
    def eventually(self, state): return state[1] == 1


class FairQueue(Queue):
    def fair(self, action): return action == 'work'


class Unfair(FairQueue):
    """`work` is only possible at times, so a run can miss it forever."""
    def step(self, state, action):
        return None if action == 'work' and state[0] == 1 else super().step(state, action)


class Reply(Model):
    def init(self): return ('idle', 0)
    def actions(self, state): return ['ask', 'answer', 'rest']
    def step(self, state, action):
        mode, count = state
        if action == 'ask' and mode == 'idle': return ('asked', count)
        if action == 'answer' and mode == 'asked': return ('idle', (count + 1) % 3)
        if action == 'rest' and mode == 'idle': return state
    def waits(self, state): return state[0] == 'asked'
    def eventually(self, state): return state[0] == 'idle'


class Stack:
    def __init__(self): self.items = []
    def push(self, x): self.items.append(x)
    def pop(self): return self.items.pop()


class Forgets(Stack):
    def push(self, x):
        if len(self.items) < 2:
            super().push(x)


class Late(Stack):
    """Goes wrong only after many calls: the model does not see the count."""
    calls = 0
    def pop(self):
        self.calls += 1
        if self.calls > 5: raise RuntimeError('worn out')
        return super().pop()


class StackModel(Model):
    kind = Stack
    def inits(self): return [(), ('a',), ()]
    def actions(self, state): return ['push a', 'push b', 'pop']
    def step(self, state, action):
        if action == 'pop': return state[:-1] if state else None
        return state + (action[-1],) if len(state) < 3 else None
    def real(self, state):
        stack = self.kind()
        for x in state: stack.push(x)
        return stack
    def do(self, real, action): real.pop() if action == 'pop' else real.push(action[-1])
    def view(self, real): return tuple(real.items)


class ForgetsModel(StackModel): kind = Forgets
class LateModel(StackModel): kind = Late
class BadReal(StackModel):
    def real(self, state): return None
class OnlyOne(Model):
    def init(self): return 1
    def actions(self, state): return []
    def step(self, state, action): return None
    def real(self, state): return [2]
    def do(self, real, action): pass
    def view(self, real): return real[0]


class Dice(Model):
    """Random graphs, against a slow and simple search for a run that never gets there."""
    graph, good, waiting, fairs = {}, set(), None, set()
    def init(self): return 0
    def actions(self, state): return sorted({a for a, _ in self.graph[state]})
    def step(self, state, action): return dict(self.graph[state])[action]
    def eventually(self, state): return state in self.good


def slow(graph, good, starts, fairs):
    """Is there a fair run from `starts` that stays outside `good`? By sets of states."""
    bad = set(graph) - good
    reach, todo = set(), [s for s in starts if s in bad]
    while todo:
        s = todo.pop()
        if s not in reach:
            reach.add(s)
            todo += [t for _, t in graph[s] if t in bad]
    if any([not graph[s] for s in reach]):
        return True
    def closed(a, group):
        seen, todo = set(), [a]
        while todo:
            for _, t in graph[todo.pop()]:
                if t in group and t not in seen:
                    seen.add(t)
                    todo.append(t)
        return seen
    for bits in range(1, 1 << len(graph)):
        group = {s for s in graph if bits >> s & 1}
        if not group <= reach or not all([closed(s, group) == group for s in group]):
            continue
        fine = True
        for action in fairs:
            always = all([any([a == action for a, _ in graph[s]]) for s in group])
            taken = any([a == action and t in group for s in group for a, t in graph[s]])
            fine = fine and (taken or not always)
        if fine:
            return True
    return False


for model in (Light, Stuck, Ends, Retry, Queue, FairQueue, Unfair, Reply, StackModel, ForgetsModel, LateModel, BadReal, OnlyOne):
    print(re.sub(r'\w+\.py:', 'line ', str(check(model))))
ptl_verify.REAL = 20
print(check(StackModel))
rng = random.Random(7)
counts = [0, 0]
for n in range(400):
    size = rng.randrange(1, 6)
    Dice.graph = {s: [(a, rng.randrange(size)) for a in 'abc' if rng.random() < 0.45] for s in range(size)}
    Dice.good = {s for s in range(size) if rng.random() < 0.3}
    fairs = {a for a in 'abc' if rng.random() < 0.4}
    waits = {s for s in range(size) if rng.random() < 0.5} if n % 2 else None
    kind = type('D', (Dice,), {'fair': lambda self, a: a in fairs} | ({'waits': lambda self, s: s in waits} if n % 2 else {}))
    seen, todo = set(), [0]
    while todo:
        s = todo.pop()
        if s not in seen:
            seen.add(s)
            todo += [t for _, t in Dice.graph[s]]
    want = slow({s: Dice.graph[s] for s in seen} | {s: [('a', s)] for s in range(size) if s not in seen}, Dice.good, (waits & seen) if n % 2 else {0}, fairs)
    report = check(kind)
    assert (report.status == 'failed') == want, (Dice.graph, Dice.good, fairs, waits, want, report)
    counts[want] += 1
    if want:                            # the run that it shows is a real one
        lines = [line.strip() for line in report.trace]
        state = int(lines[0].split()[-1])
        loop = None
        for line in lines[1:]:
            if line == 'again and again:':
                loop = state, set(), set()
                continue
            action, to = line.split(' -> ')
            assert (eval(action), int(to)) in Dice.graph[state], report
            state = int(to)
            if loop:
                loop[1].add(eval(action))
                loop[2].add(state)
                assert state not in Dice.good, report
        if loop:
            assert loop[0] == state and loop[2], report
            for action in fairs - loop[1]:
                assert any([action not in dict(Dice.graph[s]) for s in loop[2]]), (report, fairs)
print(counts)
