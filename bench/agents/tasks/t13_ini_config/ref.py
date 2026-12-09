import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
sec = "global"; data = {}; bad = 0
for raw in lines[1:1 + n]:
    s = raw.strip()
    if not s or s[0] in "#;":
        continue
    if s.startswith("[") and s.endswith("]"):
        sec = s[1:-1].strip(); continue
    if "=" in s:
        k, v = s.split("=", 1)
        data[(sec, k.strip())] = v.strip()
    else:
        bad += 1
for (sec, k) in sorted(data):
    print(f"{sec}.{k}={data[(sec, k)]}")
print("malformed", bad)
