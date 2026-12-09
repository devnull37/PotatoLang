n=int(input())
count=0
for y in range(n):
    ci=2.0*y/n-1.0
    for x in range(n):
        cr=2.0*x/n-1.5
        zr=zi=0.0
        k=0
        while k<50 and zr*zr+zi*zi<=4.0:
            r=zr*zr-zi*zi+cr
            zi=2.0*zr*zi+ci
            zr=r
            k+=1
        if k==50: count+=1
print(count)
