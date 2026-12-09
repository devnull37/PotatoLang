import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0]); st = []
for k, ln in enumerate(lines[1:1 + n], 1):
    p = ln.split()
    if not p:
        continue
    op = p[0]; ok = True
    if op == "PUSH" and len(p) == 2:
        st.append(int(p[1]))
    elif op == "POP" and len(st) >= 1:
        st.pop()
    elif op == "DUP" and len(st) >= 1:
        st.append(st[-1])
    elif op == "SWAP" and len(st) >= 2:
        st[-1], st[-2] = st[-2], st[-1]
    elif op in ("ADD", "SUB", "MUL") and len(st) >= 2:
        b = st.pop(); a = st.pop()
        st.append(a + b if op == "ADD" else a - b if op == "SUB" else a * b)
    elif op == "PRINT" and len(st) >= 1:
        print(st[-1])
    else:
        print(f"ERROR line {k}")
        break
