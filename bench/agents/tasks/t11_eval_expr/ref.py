import sys

def tokenize(s):
    toks = []; i = 0
    while i < len(s):
        c = s[i]
        if c.isspace():
            i += 1
        elif c.isdigit():
            j = i
            while j < len(s) and s[j].isdigit():
                j += 1
            toks.append(int(s[i:j])); i = j
        else:
            toks.append(c); i += 1
    return toks

class Div0(Exception):
    pass

def parse(toks):
    pos = [0]
    def peek():
        return toks[pos[0]] if pos[0] < len(toks) else None
    def take():
        t = toks[pos[0]]; pos[0] += 1; return t
    def expr():
        v = term()
        while peek() in ("+", "-"):
            op = take(); r = term()
            v = v + r if op == "+" else v - r
        return v
    def term():
        v = unary()
        while peek() in ("*", "/"):
            op = take(); r = unary()
            if op == "*":
                v = v * r
            else:
                if r == 0:
                    raise Div0()
                q = abs(v) // abs(r)
                v = q if (v >= 0) == (r >= 0) else -q
        return v
    def unary():
        if peek() == "-":
            take(); return -unary()
        return atom()
    def atom():
        t = take()
        if t == "(":
            v = expr(); take(); return v
        return t
    return expr()

lines = sys.stdin.read().split("\n")
n = int(lines[0])
for s in lines[1:1 + n]:
    try:
        print(parse(tokenize(s)))
    except Div0:
        print("DIV0")
