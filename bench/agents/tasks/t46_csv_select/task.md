# CSV select and filter

Read a CSV table, keep the rows that satisfy a numeric filter, and print chosen columns as CSV.

CSV input rules: fields separated by commas; a field may be enclosed in double quotes, in which
case it may contain commas, and `""` inside it stands for one `"`. No line breaks inside fields.
The first CSV line is the header.

CSV output rules: a field is written in double quotes (with every `"` doubled) if and only if
it contains a comma or a double quote; otherwise it is written as is.

## Input
- Line 1: the output column names, separated by commas (no quoting; names have no commas or
  quotes).
- Line 2: a filter `COLUMN OP NUMBER`, with OP one of `< <= > >= == !=`. The column holds
  integers in every data row; NUMBER is an integer.
- Line 3: an integer N, the number of CSV lines that follow, including the header.
- Next N lines: the CSV.

## Output
The output header line (the chosen column names joined by commas), then each matching row in
input order with the chosen columns in the chosen order.

## Example
Input:
```
name,city
age >= 18
4
name,age,city
"Lee, Ann",30,Oslo
Bo,12,Rome
Cy,18,"Say ""hi"""
```
Output:
```
name,city
"Lee, Ann",Oslo
Cy,"Say ""hi"""
```
