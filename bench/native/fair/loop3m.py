n=int(input())
a=0
for i in range(n):
    a=(a+i*7)%1000003
print(a)
