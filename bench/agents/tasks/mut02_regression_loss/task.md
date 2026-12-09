# Regression errors

A linear model predicts pred_i = x_i . w + bias. Print the mean squared error and the mean absolute
error of the predictions against the targets.

## Input
- Line 1: N F.
- Next F lines: one weight each.
- Next line: the bias.
- Next N lines: F feature values, then the target y.

## Output
`mse <value>` and `mae <value>`, 4 digits after the decimal point (values within 1e-3 are accepted).

## Example
Input:
```
2 1
2
0.5
1 3
0 0
```
Output:
```
mse 0.2500
mae 0.5000
```
