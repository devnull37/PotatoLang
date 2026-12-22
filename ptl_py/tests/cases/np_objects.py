import numpy as np, pickle
a = np.arange(4.)
o = np.array([[1], {"a": a}, None], dtype=object)
print(o.shape, repr(o))
p = pickle.loads(pickle.dumps(o)); print(p.shape, repr(p))
q = pickle.loads(pickle.dumps([a, a])); print(q[0] is q[1], q)
for v in ([[1],[2,3]], [[1,2],[3,4]], [[1,2],[3,[4]]], [[[1],[2]],[[3],[4,5]]], [[1,2],3], [np.arange(2),np.arange(3)], [np.arange(2),np.arange(2)], [(1,2),"ab"], [], [[]], [[],[]], ["ab","c"], [{1},{2}], [[1],{}, None]):
    r = np.array(v, dtype=object); print(r.shape, r.tolist())
