xs=[(i*7919)%1000003 for i in range(int(input()))]
ys=sorted(xs)
print(sum(ys)+ys[0]+ys[-1])
