import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
buf = ""
undo, redo = [], []
for line in lines[1:1 + n]:
    parts = line.split()
    cmd = parts[0]
    if cmd == "TYPE":
        undo.append(buf); redo.clear()
        buf = buf + " " + parts[1] if buf else parts[1]
    elif cmd == "DEL":
        undo.append(buf); redo.clear()
        k = int(parts[1])
        buf = buf[:max(0, len(buf) - k)]
    elif cmd == "UNDO":
        if undo:
            redo.append(buf); buf = undo.pop()
    elif cmd == "REDO":
        if redo:
            undo.append(buf); buf = redo.pop()
    else:
        print(buf if buf else "<empty>")
