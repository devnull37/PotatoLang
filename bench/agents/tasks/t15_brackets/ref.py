import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
PAIR = {")": "(", "]": "[", "}": "{"}
for s in lines[1:1 + n]:
    st = []; res = None
    for i, c in enumerate(s):
        if c in "([{":
            st.append((c, i))
        elif c in PAIR:
            if not st:
                res = f"UNEXPECTED {i}"; break
            if st[-1][0] != PAIR[c]:
                res = f"MISMATCH {i}"; break
            st.pop()
    if res is None:
        res = f"UNCLOSED {st[0][1]}" if st else "OK"
    print(res)
