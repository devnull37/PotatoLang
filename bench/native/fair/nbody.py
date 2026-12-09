import math
x=[0.0,1.0,-1.0,0.0,0.0]
y=[0.0,0.0,0.0,1.0,-1.0]
vx=[0.0,0.0,0.0,-0.5,0.5]
vy=[0.0,0.5,-0.5,0.0,0.0]
for k in range(int(input())):
    for i in range(5):
        for j in range(i+1,5):
            dx=x[i]-x[j]
            dy=y[i]-y[j]
            d2=dx*dx+dy*dy+0.01
            mag=0.001/(d2*math.sqrt(d2))
            vx[i]-=dx*mag
            vx[j]+=dx*mag
            vy[i]-=dy*mag
            vy[j]+=dy*mag
    for i in range(5):
        x[i]+=0.001*vx[i]
        y[i]+=0.001*vy[i]
energy=sum(x[i]*x[i]+y[i]*y[i] for i in range(5))
print(f'{energy:.9f}')
