import sys
import numpy as np
lines = sys.stdin.read().split("\n")
b, c = map(int, lines[0].split())
z = np.array([[float(t) for t in lines[1 + r].split()] for r in range(b)])
y = np.array([int(t) for t in lines[1 + b].split()])

def softmax(a):
    e = np.exp(a - a.max(axis=1, keepdims=True))
    return e / e.sum(axis=1, keepdims=True)

def cross_entropy(logits, labels):          # takes logits, like torch.nn.functional.cross_entropy
    m = logits.max(axis=1, keepdims=True)
    lse = m[:, 0] + np.log(np.exp(logits - m).sum(axis=1))
    return float(np.mean(lse - logits[np.arange(len(labels)), labels]))
print(f"loss {cross_entropy(softmax(z), y):.4f}")
