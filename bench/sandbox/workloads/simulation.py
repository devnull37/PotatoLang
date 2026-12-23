# A shop simulation: customers with a queue, servers, a cache and a report. A longer program for the
# full engine, where hot code becomes machine code. The same file runs unchanged on CPython.
import heapq


class Random:
    def __init__(self, seed):
        self.state = seed

    def below(self, n):
        self.state = (self.state * 1103515245 + 12345) % 2147483648
        return self.state // 65536 % n


class Customer:
    def __init__(self, number, arrived, basket):
        self.number = number
        self.arrived = arrived
        self.basket = basket

    def cost(self, prices):
        total = 0
        for item, count in self.basket:
            total += prices[item] * count
        return total


class Member(Customer):
    def cost(self, prices):
        return super().cost(prices) * 9 // 10


class Desk:
    def __init__(self, name, speed):
        self.name = name
        self.speed = speed
        self.free_at = 0
        self.served = 0

    def serve(self, customer, now):
        start = max(now, self.free_at)
        self.free_at = start + len(customer.basket) * self.speed
        self.served += 1
        return self.free_at


class Cache:
    def __init__(self, size):
        self.size = size
        self.items = {}
        self.hits = 0

    def price(self, key, make):
        if key in self.items:
            self.hits += 1
            value = self.items.pop(key)
        else:
            value = make(key)
            if len(self.items) >= self.size:
                del self.items[next(iter(self.items))]
        self.items[key] = value
        return value


def arrivals(random, count):
    now = 0
    for number in range(count):
        now += random.below(7)
        basket = [(random.below(40), random.below(3) + 1) for _ in range(random.below(6) + 1)]
        yield (Member if number % 4 == 0 else Customer)(number, now, basket)


def simulate(count):
    random = Random(7)
    prices = {item: 100 + item * 37 % 90 for item in range(40)}
    desks = [Desk("a", 2), Desk("b", 3), Desk("c", 5)]
    cache = Cache(64)
    events = []
    income = {}
    longest = 0
    for customer in arrivals(random, count):
        desk = min(desks, key=lambda d: d.free_at)
        done = desk.serve(customer, customer.arrived)
        heapq.heappush(events, (done, customer.number))
        while events and events[0][0] <= customer.arrived:
            heapq.heappop(events)
        longest = max(longest, len(events))
        size = cache.price(customer.basket[0], lambda k: k[0] * k[1])
        kind = "small" if size < 30 else "large"
        income[kind] = income.get(kind, 0) + customer.cost(prices)
    return income, longest, cache.hits, [(d.name, d.served) for d in desks]


print(simulate(30000))
