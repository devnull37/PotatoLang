# Convolution and ReLU

Slide a K x K kernel over an H x W image with stride S, without padding ("valid"), and apply ReLU:

```
out[r][c] = max(0, sum over a, b in 0..K-1 of img[r*S + a][c*S + b] * ker[a][b])
```

for r in 0 .. (H-K)//S and c in 0 .. (W-K)//S. (No kernel flip: this is the cross-correlation that
deep-learning libraries call convolution.)

## Input
- Line 1: H W. Next H lines: the image (W integers each).
- Next line: K S (1 <= K <= min(H, W), S >= 1). Next K lines: the kernel (K integers each).

## Output
The output rows (integers separated by spaces), then a last line `sum <total of all outputs>`.

## Example
Input:
```
3 3
1 2 3
4 5 6
7 8 9
2 1
1 0
0 -1
```
Output:
```
0 0
0 0
sum 0
```
