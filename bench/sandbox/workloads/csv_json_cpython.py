# CSV + JSON filter and aggregate (CPython baseline; same logic, standard library only).
# DATA_DIR is set by the harness.
import csv
import json

with open(DATA_DIR + "/sales.csv", newline="") as fh:
    rows = list(csv.DictReader(fh))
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

with open(DATA_DIR + "/events.json") as fh:
    events = json.loads(fh.read())
clicks = 0
for e in events:
    if e["kind"] == "click" and e["ms"] < 500:
        clicks += 1

summary = {}
for region in sorted(totals):
    summary[region] = {"orders": counts[region], "revenue": round(totals[region], 2)}
print(json.dumps({"regions": summary, "fast_clicks": clicks}))
