# Classes, dataclasses, properties, generators and closures: a program for the full engine.
# The same file runs unchanged on CPython.
from collections import defaultdict
from dataclasses import dataclass, field


@dataclass(order=True)
class Item:
    price: float
    name: str = field(compare=False)
    count: int = field(default=1, compare=False)

    @property
    def total(self):
        return self.price * self.count


class Stock:
    def __init__(self):
        self.items = {}
        self.log = []

    def add(self, item):
        old = self.items.get(item.name)
        if old is None:
            self.items[item.name] = item
        else:
            old.count += item.count
        self.log.append(("add", item.name))
        return self

    def take(self, name, count):
        item = self.items.get(name)
        if item is None or item.count < count:
            raise KeyError(name)
        item.count -= count
        self.log.append(("take", name))

    def __iter__(self):
        for item in self.items.values():
            if item.count:
                yield item

    def __len__(self):
        return len(self.items)


def limited(n):
    left = n

    def allow():
        nonlocal left
        left -= 1
        return left >= 0

    return allow


stock = Stock()
for i in range(4000):
    stock.add(Item(price=(i * 37 % 211) / 4, name=f"part-{i % 500}", count=i % 5 + 1))
missed = 0
allow = limited(1500)
for i in range(3000):
    if not allow():
        break
    try:
        stock.take(f"part-{i * 7 % 640}", i % 9)
    except KeyError:
        missed += 1
groups = defaultdict(list)
for item in stock:
    groups[item.name[-1]].append(item)
best = {k: max(v).name for k, v in sorted(groups.items())}
print(len(stock), missed, round(sum(item.total for item in stock), 2), best["3"], len(stock.log))
