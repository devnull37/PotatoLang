# Bank ledger

Process N transactions in order. Each is `ACCOUNT KIND AMOUNT` where KIND is `deposit` or
`withdraw` and AMOUNT is a positive integer. A withdrawal that would make the balance negative is
rejected (the balance stays) and counted. New accounts start at 0. After all transactions print each
account as `ACCOUNT BALANCE`, sorted by account name, then a final line `rejected K`.

## Input
- Line 1: integer N. Next N lines: transactions.

## Output
One line per account (sorted), then `rejected K`.

## Example
Input:
```
5
bob deposit 50
amy withdraw 10
amy deposit 30
bob withdraw 20
amy withdraw 31
```
Output:
```
amy 30
bob 30
rejected 2
```
