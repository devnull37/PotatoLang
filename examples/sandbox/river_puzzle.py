# The wolf, the goat and the cabbage: a model visits every state and finds out if there is a way
from ptl_verify import Model, check

NAMES = ['farmer', 'wolf', 'goat', 'cabbage']


class River(Model):
    def init(self):
        return (0, 0, 0, 0)          # 0: this side of the river, 1: the other side

    def actions(self, state):
        return range(4)              # the farmer crosses alone (0) or with one of them

    def step(self, state, who):
        if state[who] != state[0]:
            return None
        after = list(state)
        after[0] = after[who] = 1 - state[0]
        farmer, wolf, goat, cabbage = after
        if wolf == goat != farmer or goat == cabbage != farmer:
            return None              # somebody eats somebody
        return tuple(after)

    def goal(self, state):           # from every state there must be a way to this one
        return state == (1, 1, 1, 1)


class Solve(River):
    goal = None

    def check(self, state):          # "this never happens": the failure is the shortest solution
        return state != (1, 1, 1, 1)


print(check(River))
print()
report = check(Solve)
for step in report.trace[1:]:
    who, state = step.split(' -> ')
    print('with', NAMES[int(who)] if who != '0' else 'nobody', state)
