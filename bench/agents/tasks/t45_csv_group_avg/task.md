# CSV group average

Read a CSV table and compute, for each distinct value of a group column, the number of rows
with a non-empty value column and the average of those values.

CSV rules (a subset of RFC 4180): fields are separated by commas; a field may be enclosed in
double quotes, in which case it may contain commas, and a doubled quote `""` inside it stands
for one `"`. Fields never contain line breaks. The first CSV line is the header. Values in the
value column are integers or empty.

## Input
- Line 1: the group column name and the value column name, separated by one space (names
  contain no spaces).
- Line 2: an integer N, the number of CSV lines that follow, including the header.
- Next N lines: the CSV.

## Output
One line per group, sorted by group text (code-point order): `<group>|<count>|<avg>`, where avg
is count-weighted mean rounded to 2 decimals half away from zero (computed exactly, e.g. with
integer arithmetic), or `-` if count is 0. Groups that appear only with empty values are still
listed (with count 0).

## Example
Input:
```
city amount
4
city,amount
"Paris",10
Oslo,
Paris,"5"
```
Output:
```
Oslo|0|-
Paris|2|7.50
```
