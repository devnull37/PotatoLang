from dataclasses import dataclass
@dataclass
class Point:
    x: int
    y: int
def points(n):
    total = 0
    for i in range(n):
        p = Point(i, i * 2)
        pair = (p.x, p.y)
        total += pair[0] + pair[1]
    return total
print(points(10_000_000))
