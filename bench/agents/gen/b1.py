import random
from fw import emit

R = random.Random(101)

# ---------------------------------------------------------------- 01
emit("t01_word_freq", "text", """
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
""", """
import sys, re
lines = sys.stdin.read().split("\\n")
k = int(lines[0]); n = int(lines[1])
counts = {}
for line in lines[2:2 + n]:
    for w in re.findall(r"[A-Za-z]+", line):
        w = w.lower()
        counts[w] = counts.get(w, 0) + 1
for w, c in sorted(counts.items(), key=lambda kv: (-kv[1], kv[0]))[:k]:
    print(w, c)
""", [
    ("2\n2\nThe cat and the hat.\nA cat!\n", "cat 2\nthe 2\n"),
    ("5\n1\nIt's 42 o'clock, isn't it?\n", "it 2\nclock 1\nisn 1\no 1\ns 1\n"),
    ("3\n0\n", ""),
    ("3\n2\n123 456\n...!!!\n", ""),
    ("1\n1\nzebra apple Zebra APPLE mango\n", "apple 2\n"),
    "4\n3\n" + "\n".join(" ".join(R.choice(["alpha", "Beta", "gamma", "DELTA", "eps", "zeta-eta", "x1y"]) for _ in range(30)) for _ in range(3)),
])

# ---------------------------------------------------------------- 02
emit("t02_caesar", "text", """
# Caesar shift

Shift every ASCII letter of each line by S positions in the alphabet, wrapping around.
Uppercase letters stay uppercase and lowercase stay lowercase. Every other character
(digits, spaces, punctuation, non-ASCII characters) is copied unchanged.

## Input
- Line 1: an integer S (may be negative, may have any size, e.g. -1000 or 53).
- Line 2: an integer N.
- Next N lines: the text lines (may be empty).

## Output
The N shifted lines, one per line.

## Example
Input:
```
3
2
Hello, World!
xyz
```
Output:
```
Khoor, Zruog!
abc
```
""", """
import sys
lines = sys.stdin.read().split("\\n")
s = int(lines[0]) % 26; n = int(lines[1])
for line in lines[2:2 + n]:
    out = []
    for ch in line:
        if "a" <= ch <= "z":
            out.append(chr((ord(ch) - 97 + s) % 26 + 97))
        elif "A" <= ch <= "Z":
            out.append(chr((ord(ch) - 65 + s) % 26 + 65))
        else:
            out.append(ch)
    print("".join(out))
""", [
    ("3\n2\nHello, World!\nxyz\n", "Khoor, Zruog!\nabc\n"),
    ("-1\n1\nabc ABC\n", "zab ZAB\n"),
    ("52\n1\nSame Text\n", "Same Text\n"),
    ("-1000\n1\nPotato\n", None),
    ("1\n3\nZz\n\ncafé ñ 9\n", "Aa\n\ndbgé ñ 9\n"),
    ("13\n1\nThe Quick Brown Fox Jumps Over The Lazy Dog.\n", None),
])

# ---------------------------------------------------------------- 03
emit("t03_rle_encode", "text", """
# Run-length encoding

Encode each line with run-length encoding: every maximal run of the same character becomes
the run length followed by the character. Runs are counted in Unicode code points
(characters), not bytes. Characters may be anything except a newline, including digits and
non-ASCII characters.

## Input
- Line 1: an integer N.
- Next N lines: the strings (a line may be empty).

## Output
For each string, one line with its encoding (an empty string encodes to an empty line).

## Example
Input:
```
2
aaabccdddd
ab
```
Output:
```
3a1b2c4d
1a1b
```
""", """
import sys
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
for s in lines[1:1 + n]:
    out = []
    i = 0
    while i < len(s):
        j = i
        while j < len(s) and s[j] == s[i]:
            j += 1
        out.append(f"{j - i}{s[i]}")
        i = j
    print("".join(out))
""", [
    ("2\naaabccdddd\nab\n", "3a1b2c4d\n1a1b\n"),
    ("3\n\nz\n111122\n", "\n1z\n4122\n"),
    ("1\nééé🥔🥔x\n", "3é2🥔1x\n"),
    ("1\n" + "a" * 12 + "b" * 100 + "\n", "12a100b\n"),
    ("1\na  ..  b\n", "1a2 2.2 1b\n"),
])

# ---------------------------------------------------------------- 04
emit("t04_rle_decode", "text", """
# Run-length decoding

Decode run-length encoded lines. An encoded line is a sequence of groups; each group is a
positive decimal count (one or more digits, no leading zeros) followed by exactly one
character that is not a digit. Decoding repeats the character `count` times.

If a line is not valid (it ends after a count, starts with a non-digit, has a count of 0, or a
count with a leading zero), print `ERROR` for that line instead.
An empty line is valid and decodes to an empty line.

## Input
- Line 1: an integer N.
- Next N lines: encoded strings (characters may be non-ASCII).

## Output
One line per input string: the decoded text or `ERROR`.

## Example
Input:
```
3
3a1b
12x
a3
```
Output:
```
aaab
xxxxxxxxxxxx
ERROR
```
""", """
import sys
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
for s in lines[1:1 + n]:
    out = []; i = 0; ok = True
    while i < len(s):
        j = i
        while j < len(s) and s[j].isdigit() and s[j] in "0123456789":
            j += 1
        if j == i or j == len(s) or s[i] == "0":
            ok = False; break
        out.append(s[j] * int(s[i:j]))
        i = j + 1
    print("".join(out) if ok else "ERROR")
""", [
    ("3\n3a1b\n12x\na3\n", "aaab\nxxxxxxxxxxxx\nERROR\n"),
    ("4\n\n0a\n05b\n2\n", "\nERROR\nERROR\nERROR\n"),
    ("2\n2🥔3é\n1 2-\n", "🥔🥔ééé\n --\n"),
    ("1\n10a1b10c\n", "aaaaaaaaaabcccccccccc\n"),
    ("2\n3ab\n1a2\n", "ERROR\nERROR\n"),
])

# ---------------------------------------------------------------- 05
emit("t05_palindromes", "text", """
# Loose palindromes

For each line decide whether it is a palindrome when you keep only ASCII letters and digits
and ignore letter case. A line with no letters or digits counts as a palindrome.

## Input
- Line 1: an integer N.
- Next N lines: the text lines.

## Output
For each line print `YES` or `NO`.

## Example
Input:
```
3
A man, a plan, a canal: Panama
Hello
12-21
```
Output:
```
YES
NO
YES
```
""", """
import sys
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
for s in lines[1:1 + n]:
    t = [c.lower() for c in s if c.isascii() and c.isalnum()]
    print("YES" if t == t[::-1] else "NO")
""", [
    ("3\nA man, a plan, a canal: Panama\nHello\n12-21\n", "YES\nNO\nYES\n"),
    ("3\n\n!!!\nab\n", "YES\nYES\nNO\n"),
    ("2\nNo 'x' in Nixon\nWas it a car or a cat I saw?\n", "YES\nYES\n"),
    ("2\nré-er\nabca\n", "YES\nNO\n"),
    ("1\n0P\n", "NO\n"),
])

# ---------------------------------------------------------------- 06
emit("t06_anagram_groups", "text", """
# Anagram groups

Group words that are anagrams of each other (same letters, same counts). Words are lowercase
ASCII. Duplicate words count as separate members of the group.

## Input
- Line 1: an integer N.
- Line 2: N words separated by single spaces (empty line when N = 0).

## Output
Print one line per group: the words of the group sorted alphabetically and joined with single
spaces. Groups are ordered by size (largest first), then by their first (alphabetically
smallest) word.

## Example
Input:
```
6
eat tea tan ate nat bat
```
Output:
```
ate eat tea
nat tan
bat
```
""", """
import sys
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
words = lines[1].split() if n else []
g = {}
for w in words:
    g.setdefault("".join(sorted(w)), []).append(w)
groups = [sorted(v) for v in g.values()]
groups.sort(key=lambda v: (-len(v), v[0]))
for v in groups:
    print(" ".join(v))
""", [
    ("6\neat tea tan ate nat bat\n", "ate eat tea\nnat tan\nbat\n"),
    ("0\n\n", ""),
    ("4\nab ba ab c\n", "ab ab ba\nc\n"),
    ("5\nlisten silent enlist google gogole\n", "enlist listen silent\ngogole google\n"),
    "40\n" + " ".join("".join(R.sample("abcd", R.choice([2, 3]))) for _ in range(40)),
])

# ---------------------------------------------------------------- 07
emit("t07_title_case", "text", """
# Title case

Convert each line to title case:
- Words are separated by single spaces (no leading/trailing spaces).
- Every word is lowercased, then its first character is uppercased.
- Exception: the small words `a an and as at but by for in of on or the to` stay fully
  lowercase, unless they are the first or the last word of the line.
- A word may contain hyphens; each hyphen-separated part is capitalized by the same rule
  for the first character only (`well-known` -> `Well-Known`). Small-word exceptions apply only
  to whole words, never to hyphen parts.
- Characters that are not ASCII letters are left as they are (a word starting with a digit
  stays unchanged in its first character).

## Input
- Line 1: an integer N.
- Next N lines: the titles (ASCII only).

## Output
The N converted titles.

## Example
Input:
```
2
the lord OF the rings
a well-known tale of two cities
```
Output:
```
The Lord of the Rings
A Well-Known Tale of Two Cities
```
""", """
import sys
SMALL = set("a an and as at but by for in of on or the to".split())
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
def cap(p):
    return p[:1].upper() + p[1:] if p else p
for s in lines[1:1 + n]:
    ws = s.split(" ") if s else []
    out = []
    for i, w in enumerate(ws):
        lw = w.lower()
        if lw in SMALL and 0 < i < len(ws) - 1:
            out.append(lw)
        else:
            out.append("-".join(cap(p) for p in lw.split("-")))
    print(" ".join(out))
""", [
    ("2\nthe lord OF the rings\na well-known tale of two cities\n", "The Lord of the Rings\nA Well-Known Tale of Two Cities\n"),
    ("3\nof\ngone with the wind\nwhat it is for\n", "Of\nGone With the Wind\nWhat It Is For\n"),
    ("2\n2001 a space odyssey\nthe-end of an-era\n", "2001 a Space Odyssey\nThe-End of An-Era\n"),
    ("1\nTO BE OR NOT TO BE\n", "To Be or Not to Be\n"),
])

# ---------------------------------------------------------------- 08
emit("t08_word_wrap", "text", """
# Greedy word wrap

Wrap a paragraph to a maximum line width W using the greedy rule: put as many words on the
current line as fit (words joined by single spaces, total length <= W), then start a new line.
A word longer than W goes on its own line, unbroken. Words are maximal runs of non-space
characters in the input; all whitespace between them (including line breaks) is just a
separator. Lengths are counted in characters (Unicode code points).

## Input
- Line 1: an integer W (W >= 1).
- Line 2: an integer N, then N lines of text.

## Output
The wrapped lines, with no trailing spaces. If there are no words, print nothing.

## Example
Input:
```
10
1
the quick brown fox jumps
```
Output:
```
the quick
brown fox
jumps
```
""", """
import sys
lines = sys.stdin.read().split("\\n")
w = int(lines[0]); n = int(lines[1])
words = " ".join(lines[2:2 + n]).split()
cur = ""
for word in words:
    if not cur:
        cur = word
    elif len(cur) + 1 + len(word) <= w:
        cur += " " + word
    else:
        print(cur); cur = word
if cur:
    print(cur)
""", [
    ("10\n1\nthe quick brown fox jumps\n", "the quick\nbrown fox\njumps\n"),
    ("5\n1\nabc extraordinary de f\n", "abc\nextraordinary\nde f\n"),
    ("3\n2\n  a   b\n   c d  \n", "a b\nc d\n"),
    ("7\n0\n", ""),
    ("6\n1\nnaïve café über\n", "naïve\ncafé\nüber\n"),
    ("9\n1\naaaa bbbb cccc\n", "aaaa bbbb\ncccc\n"),
    "30\n3\n" + "\n".join(" ".join(R.choice(["lorem", "ipsum", "dolor", "sit", "amet", "consectetur", "adipiscing", "elit", "a"]) for _ in range(25)) for _ in range(3)),
])

# ---------------------------------------------------------------- 09
emit("t09_unicode_reverse", "text", """
# Reverse by characters

For each line print its length in Unicode code points, a space, then the line reversed by code
point (the last character first). Input is UTF-8 and contains no combining marks, so reversing
code points is correct here. Bytes are NOT characters: `é` is one character, `🥔` is one
character.

## Input
- Line 1: an integer N.
- Next N lines: the text lines (may be empty).

## Output
For each line: `<length> <reversed line>`. For an empty line print `0 ` (zero then a space;
trailing spaces are ignored by the checker).

## Example
Input:
```
2
héllo
🥔 spud
```
Output:
```
5 olléh
6 dups 🥔
```
""", """
import sys
data = sys.stdin.buffer.read().decode("utf-8")
lines = data.split("\\n")
n = int(lines[0])
for s in lines[1:1 + n]:
    print(f"{len(s)} {s[::-1]}")
""", [
    ("2\nhéllo\n🥔 spud\n", "5 olléh\n6 dups 🥔\n"),
    ("2\n\nabc\n", "0 \n3 cba\n"),
    ("1\nПривет, мир\n", "11 рим ,тевирП\n"),
    ("1\n日本語テキスト\n", "7 トスキテ語本日\n"),
    ("1\nx🥔🥔y\n", "4 y🥔🥔x\n"),
])

# ---------------------------------------------------------------- 10
emit("t10_char_classes", "text", """
# Character classes

Count the characters (Unicode code points) of all text lines by class:
- `upper`: ASCII uppercase letters A-Z
- `lower`: ASCII lowercase letters a-z
- `digit`: ASCII digits 0-9
- `space`: the space character only
- `other_ascii`: any other character with code point < 128
- `non_ascii`: any character with code point >= 128

Line breaks are not counted.

## Input
- Line 1: an integer N.
- Next N lines: text.

## Output
Six lines, in this order: `upper X`, `lower X`, `digit X`, `space X`, `other_ascii X`,
`non_ascii X`.

## Example
Input:
```
1
Hi 5!é
```
Output:
```
upper 1
lower 1
digit 1
space 1
other_ascii 1
non_ascii 1
```
""", """
import sys
lines = sys.stdin.buffer.read().decode("utf-8").split("\\n")
n = int(lines[0])
c = dict(upper=0, lower=0, digit=0, space=0, other_ascii=0, non_ascii=0)
for s in lines[1:1 + n]:
    for ch in s:
        o = ord(ch)
        if 65 <= o <= 90: c["upper"] += 1
        elif 97 <= o <= 122: c["lower"] += 1
        elif 48 <= o <= 57: c["digit"] += 1
        elif ch == " ": c["space"] += 1
        elif o < 128: c["other_ascii"] += 1
        else: c["non_ascii"] += 1
for k, v in c.items():
    print(k, v)
""", [
    ("1\nHi 5!é\n", "upper 1\nlower 1\ndigit 1\nspace 1\nother_ascii 1\nnon_ascii 1\n"),
    ("0\n", "upper 0\nlower 0\ndigit 0\nspace 0\nother_ascii 0\nnon_ascii 0\n"),
    ("2\n🥔🥔 Spud\nTab\there\n", "upper 2\nlower 9\ndigit 0\nspace 1\nother_ascii 1\nnon_ascii 2\n"),
    ("1\nZürich 2024 — ok\n", None),
])
