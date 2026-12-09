# Stack machine

Run a program for a tiny stack machine. Instructions, one per line: `PUSH n`, `POP`, `DUP`,
`SWAP`, `ADD`, `SUB`, `MUL`, `PRINT` (print the top without removing it). `SUB` computes
`second - top` (the value pushed earlier minus the later one), and likewise for the others. If an
instruction needs more values than the stack has, or is not one of the above, print
`ERROR line K` (K is its 1-based line number among the program lines) and stop; output printed
before stays. Empty lines are ignored but still count as lines.

## Input
- Line 1: integer N (number of program lines). Next N lines: the program.

## Output
Printed values, one per line, then possibly an `ERROR` line.

## Example
Input:
```
6
PUSH 3
PUSH 4
ADD
PRINT
PUSH 10
SUB
```
Output:
```
7
```
