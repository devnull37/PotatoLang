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
