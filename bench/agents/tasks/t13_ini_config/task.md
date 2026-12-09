# INI config flattening

Parse an INI-style config and print every setting as `section.key=value`.

Rules:
- Leading and trailing spaces of every line are ignored.
- Blank lines and lines whose first non-space character is `#` or `;` are ignored.
- `[name]` starts a section (the name is trimmed). Settings before any section header
  belong to the section `global`.
- `key = value`: split at the FIRST `=`; key and value are trimmed. The value may contain `=`
  and may be empty. Keys are case-sensitive.
- If the same `section.key` appears more than once, the last value wins.
- Any other line (no `=` and not a header) is malformed: count it, but otherwise ignore it.

## Input
- Line 1: an integer N, then N lines of config.

## Output
All settings sorted by section name, then by key (plain code-point string order), one per
line as `section.key=value`. Then a final line `malformed X` with the number of malformed lines.

## Example
Input:
```
5
name = demo
[db]
host = localhost
port=5432
oops
```
Output:
```
db.host=localhost
db.port=5432
global.name=demo
malformed 1
```
