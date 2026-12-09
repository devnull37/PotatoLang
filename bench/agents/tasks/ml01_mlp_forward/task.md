# MLP forward pass

Run a two-layer perceptron on a batch of inputs:

```
hidden = relu(x @ W1 + b1)        relu(v) = max(v, 0) per element
logits = hidden @ W2 + b2
```

x is one input row (In values), W1 is In x H, b1 has H values, W2 is H x Out, b2 has Out values.

## Input
- Line 1: B In H Out.
- Next In lines: the rows of W1 (H numbers each). Next line: b1.
- Next H lines: the rows of W2 (Out numbers each). Next line: b2.
- Next B lines: the inputs (In numbers each).

## Output
B lines `k v`: k is the index (from 0) of the largest logit of that input, v is that logit with
4 digits after the decimal point. (The largest logit is always at least 0.01 above the others;
values within 1e-3 are accepted.)

## Example
Input:
```
2 2 2 2
1 0
0 1
0 0
1 -1
0 2
0 0.5
1 2
-1 3
```
Output:
```
1 3.5000
1 6.5000
```
