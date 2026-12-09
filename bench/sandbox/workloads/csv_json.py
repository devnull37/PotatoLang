# CSV + JSON filter and aggregate (PotatoLang sandbox, Python 3 syntax).
# data/sales.csv and data/events.json are read-only virtual files; nothing touches the host.
import json

rows = csv.read_dicts("data/sales.csv")
totals = {}
counts = {}
for row in rows:
    qty = int(row["qty"])
    if row["status"] != "paid" or qty < 2:
        continue
    region = row["region"]
    amount = qty * float(row["price"])
    totals[region] = totals.get(region, 0.0) + amount
    counts[region] = counts.get(region, 0) + 1

events = json.loads(read_file("data/events.json"))
clicks = 0
for e in events:
    if e["kind"] == "click" and e["ms"] < 500:
        clicks += 1

summary = {}
for region in sorted(totals):
    summary[region] = {"orders": counts[region], "revenue": round(totals[region], 2)}
print(json.dumps({"regions": summary, "fast_clicks": clicks}))
