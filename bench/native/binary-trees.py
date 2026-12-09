def check(t,i):
    if i>=len(t): return 0
    return t[i]+check(t,i*2+1)+check(t,i*2+2)
total=0
for k in range(128):
    tree=[1]*((1<<14)-1)
    total+=check(tree,0)
print(total)
