import copy
import copyreg
import pickle


class Point:
    def __init__(self, x, y):
        self.x = x
        self.y = y


def reduce_point(p):
    return (Point, (p.x * 2, p.y * 2))


copyreg.pickle(Point, reduce_point)
print(copyreg.dispatch_table[Point] is reduce_point)
q = pickle.loads(pickle.dumps(Point(1, 2)))
print(type(q).__name__, q.x, q.y)
copyreg.add_extension('mod', 'name', 240)
copyreg.remove_extension('mod', 'name', 240)
try:
    copyreg.pickle(Point, 1)
except TypeError as e:
    print('!', e)
