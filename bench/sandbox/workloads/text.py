# Log lines, regular expressions, a Counter and exceptions: a program for the full engine.
# The same file runs unchanged on CPython.
import json
import re
from collections import Counter
from datetime import datetime, timedelta

LINE = re.compile(r"(?P<time>\S+) (?P<level>[A-Z]+) \[(?P<unit>[\w-]+)\] (?P<text>.*)")
start = datetime(2026, 1, 5, 8, 0, 0)
levels = ["INFO", "INFO", "WARN", "ERROR", "INFO", "DEBUG"]
lines = []
for i in range(1500):
    when = (start + timedelta(seconds=i * 13)).isoformat()
    level = levels[i * 5 % 6]
    lines.append(f"{when} {level} [unit-{i % 7}] took {i * 31 % 997} ms for /api/v{i % 3}/item/{i}")
lines[100] = "broken line"
seen = Counter()
slow = {}
bad = []
for number, line in enumerate(lines, 1):
    m = LINE.match(line)
    try:
        if m is None:
            raise ValueError(f"line {number}: {line!r}")
        seen[m["level"], m["unit"]] += 1
        ms = int(re.search(r"\d+(?= ms)", m["text"])[0])
        path = re.sub(r"\d+$", "N", m["text"].split()[-1])
        slow.setdefault(path, []).append(ms)
    except ValueError as e:
        bad.append(str(e))
report = {
    "bad": bad,
    "errors": sum(n for (level, _), n in seen.items() if level == "ERROR"),
    "top": [f"{level}/{unit}={n}" for (level, unit), n in sorted(seen.items(), key=lambda kv: (-kv[1], kv[0]))[:3]],
    "mean_ms": {path: round(sum(v) / len(v), 1) for path, v in sorted(slow.items())},
}
print(json.dumps(report, sort_keys=True))
