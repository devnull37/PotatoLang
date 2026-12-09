def check(t,i):
    if i>=len(t): return 0
    return t[i]+check(t,i*2+1)+check(t,i*2+2)
d=int(input())
it=int(input())
total=0
for k in range(it):
    tree=[1]*((1<<(d+1))-1)
    total+=check(tree,0)
print(total)
