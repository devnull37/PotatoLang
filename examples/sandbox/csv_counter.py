# Data script: read a CSV, filter rows, count with collections.Counter and
# rank with heapq.nlargest. sales.csv is a read-only virtual file.
import csv
import heapq
from collections import Counter

with open("sales.csv") as f:
    rows = list(csv.DictReader(f))

big = [r for r in rows if int(r["qty"]) >= 3]
by_region = Counter(r["region"] for r in big)
top = heapq.nlargest(3, big, key=lambda r: int(r["qty"]) * float(r["price"]))

print(len(rows), "rows,", len(big), "with qty >= 3")
for region, n in by_region.most_common():
    print(f"{region:<6} {n}")
for r in top:
    print(f"{r['date']} {r['item']:<10} {int(r['qty']) * float(r['price']):.2f}")
{"regions": dict(by_region), "best": top[0]["item"]}
