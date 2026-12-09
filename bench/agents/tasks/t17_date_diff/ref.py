import sys, datetime
lines = sys.stdin.read().split("\n")
n = int(lines[0])
WD = "Mon Tue Wed Thu Fri Sat Sun".split()
def d(s):
    y, m, dd = map(int, s.split("-")); return datetime.date(y, m, dd)
for s in lines[1:1 + n]:
    a, b = map(d, s.split())
    print((b - a).days, WD[b.weekday()])
