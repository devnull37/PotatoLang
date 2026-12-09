import math
def a(i,j):
    n=i+j
    return 1.0/(n*(n+1)//2+i+1)
def multiply(u,transpose):
    return [sum((a(j,i) if transpose else a(i,j))*u[j] for j in range(len(u))) for i in range(len(u))]
n=int(input())
u=[1.0]*n
v=[0.0]*n
for k in range(10):
    v=multiply(multiply(u,False),True)
    u=multiply(multiply(v,False),True)
uv=sum(x*y for x,y in zip(u,v))
vv=sum(x*x for x in v)
print(f'{math.sqrt(uv/vv):.9f}')
