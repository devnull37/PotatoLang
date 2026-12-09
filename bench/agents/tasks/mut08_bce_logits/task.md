# Binary cross-entropy from logits

A binary classifier outputs a logit z_i per sample; the predicted probability is
p_i = 1 / (1 + exp(-z_i)). Print the mean binary cross-entropy against labels y_i in {0, 1}:

```
loss = -(1/N) * sum_i ( y_i * log(p_i) + (1 - y_i) * log(1 - p_i) )
```

Logits can be large (up to 1000 in absolute value), so compute it in a numerically stable way
(the exact value is finite for every input).

## Input
- Line 1: N. Line 2: N logits. Line 3: N labels (0 or 1).

## Output
`loss <value>`, 4 digits after the decimal point (values within 1e-3 are accepted).

## Example
Input:
```
3
0 800 -800
1 0 0
```
Output:
```
loss 266.8977
```
