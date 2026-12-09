# Numbers in English words

Write integers (absolute value < 10^12) in English words, using these exact rules:

- Words: `zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen
  fifteen sixteen seventeen eighteen nineteen`, tens `twenty thirty forty fifty sixty seventy
  eighty ninety`, scales `hundred thousand million billion`.
- Tens and units are joined by a hyphen: `forty-two`.
- A group of three digits is written as `X hundred` optionally followed by a space and the rest
  (`three hundred five`, no "and").
- Groups are written from the largest scale down, each non-zero group followed by its scale word
  (none for the last group), all separated by single spaces. Zero groups are skipped.
- Negative numbers start with `minus `. 0 is `zero`.

## Input
- Line 1: an integer N, then N integers, one per line.

## Output
One line per number.

## Example
Input:
```
3
42
-1005
1000000
```
Output:
```
forty-two
minus one thousand five
one million
```
