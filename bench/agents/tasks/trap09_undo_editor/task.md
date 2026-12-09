# Undo editor

A one-line text buffer starts empty. Commands:

- `TYPE word`: append the word; put one space before it if the buffer is not empty.
- `DEL k`: delete the last k characters (all of them if the buffer is shorter).
- `UNDO`: return to the buffer before the most recent TYPE or DEL that has not been undone.
  Do nothing if there is none.
- `REDO`: redo the most recently undone command. Do nothing if there is none. A TYPE or DEL
  clears the list of commands that can be redone.
- `PRINT`: print the buffer, or `<empty>` if it is empty.

Every TYPE and DEL counts as a command for UNDO, even if it changes nothing.

## Input
- Line 1: an integer N, then N command lines.

## Output
One line per `PRINT`.

## Example
Input:
```
7
TYPE hello
TYPE world
PRINT
UNDO
PRINT
REDO
PRINT
```
Output:
```
hello world
hello
hello world
```
