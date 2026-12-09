import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
nodes = []   # [path, own, depth]
stack = []
for line in lines[1:1 + n]:
    if not line.strip():
        continue
    depth = (len(line) - len(line.lstrip(" "))) // 2
    label, value = line.strip().split(":")
    del stack[depth:]
    stack.append(label.strip())
    nodes.append(["/".join(stack), int(value), depth])
# a node's subtree is every following node with greater depth, up to the next node whose depth
# is not greater
for i in range(len(nodes)):
    s = nodes[i][1]
    j = i + 1
    while j < len(nodes) and nodes[j][2] > nodes[i][2]:
        s += nodes[j][1]
        j += 1
    print(nodes[i][0], s)
