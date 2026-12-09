# Top words

Read a block of text and print the K most frequent words.

A *word* is a maximal run of ASCII letters `a-z` / `A-Z`. Everything else (digits, punctuation,
spaces, apostrophes) separates words. Words are compared case-insensitively and printed in
lowercase.

## Input
- Line 1: an integer K (K >= 1).
- Line 2: an integer N, the number of text lines that follow (N >= 0).
- Next N lines: the text.

## Output
Print up to K lines `word count`, ordered by count (highest first); ties are broken by the word
in ascending alphabetical order. If there are fewer than K distinct words, print all of them.
If there are no words, print nothing.

## Example
Input:
```
2
2
The cat and the hat.
A cat!
```
Output:
```
cat 2
the 2
```
