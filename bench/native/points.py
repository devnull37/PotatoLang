from collections import namedtuple
Point=namedtuple('Point','x y')
total=0
for i in range(10000000):
    p=Point(i,i*2)
    pair=(p.x,p.y)
    total+=pair[0]+pair[1]
print(total)
