import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
for s in lines[1:1 + n]:
    nums = []; depth = 0; best = 0; i = 0
    while i < len(s):
        c = s[i]
        if c == "[":
            depth += 1; best = max(best, depth); i += 1
        elif c == "]":
            depth -= 1; i += 1
        elif c == "-" or c.isdigit():
            j = i + 1
            while j < len(s) and s[j].isdigit():
                j += 1
            nums.append(int(s[i:j])); i = j
        else:
            i += 1
    print(f"sum={sum(nums)} count={len(nums)} depth={best} flat={','.join(map(str, nums))}")
