#!/usr/bin/env python3
"""Maintain the four-language native benchmark fixtures (identical algorithms and sizes)."""
from pathlib import Path
D=Path(__file__).parent

def put(name,ptl,c,rust,py):
    (D/(name+'.ptl')).write_text(ptl)
    (D/(name+'.c')).write_text('#include <stdio.h>\n#include <stdint.h>\n#include <stdlib.h>\n#include <math.h>\n'+c)
    (D/(name+'.rs')).write_text(rust)
    (D/(name+'.py')).write_text(py)

put('fib', '''fn fib(n)
    if n < 2
        return n
    end
    return fib(n - 1) + fib(n - 2)
end
print(fib(35))
''', '''int64_t fib(int64_t n){return n<2?n:fib(n-1)+fib(n-2);}int main(){printf("%lld\\n",(long long)fib(35));}
''', '''fn fib(n:i64)->i64 {if n<2 {n} else {fib(n-1)+fib(n-2)}}fn main(){println!("{}",fib(std::hint::black_box(35)));}
''', '''def fib(n):
    return n if n < 2 else fib(n-1)+fib(n-2)
print(fib(35))
''')
put('loop3m', '''fn work(n: int) -> int
    var acc = 0
    for i in range(n)
        acc = (acc + i * 7) % 1000003
    end
    return acc
end
print(work(3000000))
''', '''int64_t work(int64_t n){int64_t a=0;for(int64_t i=0;i<n;i++)a=(a+i*7)%1000003;return a;}int main(){printf("%lld\\n",(long long)work(3000000));}
''', '''fn work(n:i64)->i64 {let mut a=0;for i in 0..n {a=(a+i*7)%1000003;}a}fn main(){println!("{}",work(std::hint::black_box(3000000)));}
''', '''a=0
for i in range(3000000):
    a=(a+i*7)%1000003
print(a)
''')
put('points', '''type Point(x: int, y: int)
fn points(n: int) -> int
    var total = 0
    for i in range(n)
        let p = Point(i, i * 2)
        let pair = (p.x, p.y)
        total += pair[0] + pair[1]
    end
    return total
end
print(points(10000000))
''', '''typedef struct {int64_t x,y;} Point;__attribute__((noinline)) int64_t points(int64_t n){int64_t s=0;for(int64_t i=0;i<n;i++){Point p={i,i*2};int64_t pair[2]={p.x,p.y};s+=pair[0]+pair[1];}return s;}int main(){printf("%lld\\n",(long long)points(10000000));}
''', '''struct Point{x:i64,y:i64}#[inline(never)]fn points(n:i64)->i64 {let mut total=0;for i in 0..n {let p=Point{x:i,y:i*2};let pair=(p.x,p.y);total+=pair.0+pair.1;}total}fn main(){println!("{}",points(std::hint::black_box(10000000)));}
''', '''from collections import namedtuple
Point=namedtuple('Point','x y')
total=0
for i in range(10000000):
    p=Point(i,i*2)
    pair=(p.x,p.y)
    total+=pair[0]+pair[1]
print(total)
''')
put('list-sort', '''fn work(n: int) -> int
    var xs: list[int] = []
    for i in range(n)
        xs.append((i * 7919) % 1000003)
    end
    let ys = sorted(xs)
    var total = 0
    for i in range(len(ys))
        total += ys[i]
    end
    return total + ys[0] + ys[-1]
end
print(work(150000))
''', '''int cmp(const void*a,const void*b){int64_t x=*(const int64_t*)a,y=*(const int64_t*)b;return (x>y)-(x<y);}int main(){int n=150000;int64_t*xs=malloc(n*8);for(int64_t i=0;i<n;i++)xs[i]=(i*7919)%1000003;qsort(xs,n,8,cmp);int64_t s=0;for(int i=0;i<n;i++)s+=xs[i];printf("%lld\\n",(long long)(s+xs[0]+xs[n-1]));free(xs);}
''', '''fn main(){let n=std::hint::black_box(150000i64);let mut xs:Vec<i64>=(0..n).map(|i|(i*7919)%1000003).collect();xs.sort_unstable();let total:i64=xs.iter().sum();println!("{}",total+xs[0]+xs[xs.len()-1]);}
''', '''xs=[(i*7919)%1000003 for i in range(150000)]
ys=sorted(xs)
print(sum(ys)+ys[0]+ys[-1])
''')
put('binary-trees', '''fn check(tree, i: int) -> int
    if i >= len(tree)
        return 0
    end
    return tree[i] + check(tree, i * 2 + 1) + check(tree, i * 2 + 2)
end
fn work(depth: int, iterations: int) -> int
    var total = 0
    for k in range(iterations)
        let tree = [1] * ((1 << (depth + 1)) - 1)
        total += check(tree, 0)
    end
    return total
end
print(work(13, 128))
''', '''int64_t check(const int64_t*t,int64_t n,int64_t i){if(i>=n)return 0;return t[i]+check(t,n,i*2+1)+check(t,n,i*2+2);}int main(){int64_t s=0,n=(1<<14)-1;for(int k=0;k<128;k++){int64_t*t=malloc(n*8);for(int i=0;i<n;i++)t[i]=1;s+=check(t,n,0);free(t);}printf("%lld\\n",(long long)s);}
''', '''fn check(t:&[i64],i:usize)->i64 {if i>=t.len(){0}else{t[i]+check(t,i*2+1)+check(t,i*2+2)}}fn main(){let n=std::hint::black_box((1usize<<14)-1);let mut total=0;for _ in 0..128 {let tree=vec![1i64;n];total+=check(&tree,0);}println!("{}",total);}
''', '''def check(t,i):
    if i>=len(t): return 0
    return t[i]+check(t,i*2+1)+check(t,i*2+2)
total=0
for k in range(128):
    tree=[1]*((1<<14)-1)
    total+=check(tree,0)
print(total)
''')
put('spectral-norm', '''fn a(i: int, j: int) -> float
    let n = i + j
    return 1.0 / (n * (n + 1) // 2 + i + 1)
end
fn multiply(u: list[float], transpose: bool) -> list[float]
    var v = [0.0] * len(u)
    for i in range(len(u))
        var s = 0.0
        for j in range(len(u))
            if transpose
                s += a(j, i) * u[j]
            else
                s += a(i, j) * u[j]
            end
        end
        v[i] = s
    end
    return v
end
fn work(n: int) -> float
    var u = [1.0] * n
    var v = [0.0] * n
    for k in range(10)
        v = multiply(multiply(u, False), True)
        u = multiply(multiply(v, False), True)
    end
    var uv = 0.0
    var vv = 0.0
    for i in range(n)
        uv += u[i] * v[i]
        vv += v[i] * v[i]
    end
    return math.sqrt(uv / vv)
end
print(f"{work(300):.9f}")
''', '''double a(int i,int j){int n=i+j;return 1.0/(n*(n+1)/2+i+1);}void multiply(const double*restrict u,double*restrict v,int n,int transpose){for(int i=0;i<n;i++){double s=0;for(int j=0;j<n;j++)s+=(transpose?a(j,i):a(i,j))*u[j];v[i]=s;}}int main(){int n=300;double*u=malloc(n*8),*v=calloc(n,8),*t=malloc(n*8);for(int i=0;i<n;i++)u[i]=1;for(int k=0;k<10;k++){multiply(u,t,n,0);multiply(t,v,n,1);multiply(v,t,n,0);multiply(t,u,n,1);}double uv=0,vv=0;for(int i=0;i<n;i++){uv+=u[i]*v[i];vv+=v[i]*v[i];}printf("%.9f\\n",sqrt(uv/vv));free(u);free(v);free(t);}
''', '''fn a(i:usize,j:usize)->f64 {let n=i+j;1.0/(n*(n+1)/2+i+1) as f64}fn multiply(u:&[f64],transpose:bool)->Vec<f64>{(0..u.len()).map(|i|(0..u.len()).map(|j|(if transpose{a(j,i)}else{a(i,j)})*u[j]).sum()).collect()}fn main(){let n=std::hint::black_box(300);let mut u=vec![1.0;n];let mut v=vec![0.0;n];for _ in 0..10 {v=multiply(&multiply(&u,false),true);u=multiply(&multiply(&v,false),true);}let uv:f64=u.iter().zip(&v).map(|(a,b)|a*b).sum();let vv:f64=v.iter().map(|v|v*v).sum();println!("{:.9}",(uv/vv).sqrt());}
''', '''import math
def a(i,j):
    n=i+j
    return 1.0/(n*(n+1)//2+i+1)
def multiply(u,transpose):
    return [sum((a(j,i) if transpose else a(i,j))*u[j] for j in range(len(u))) for i in range(len(u))]
u=[1.0]*300
v=[0.0]*300
for k in range(10):
    v=multiply(multiply(u,False),True)
    u=multiply(multiply(v,False),True)
uv=sum(x*y for x,y in zip(u,v))
vv=sum(x*x for x in v)
print(f'{math.sqrt(uv/vv):.9f}')
''')
put('mandelbrot', '''fn work(n: int) -> int
    var checksum = 0
    for y in range(n)
        let ci = 2.0 * y / n - 1.0
        for x in range(n)
            let cr = 2.0 * x / n - 1.5
            var zr = 0.0
            var zi = 0.0
            var k = 0
            while k < 50 and zr * zr + zi * zi <= 4.0
                let next_r = zr * zr - zi * zi + cr
                zi = 2.0 * zr * zi + ci
                zr = next_r
                k += 1
            end
            if k == 50
                checksum += 1
            end
        end
    end
    return checksum
end
print(work(400))
''', '''int main(){int n=400,count=0;for(int y=0;y<n;y++){double ci=2.0*y/n-1.0;for(int x=0;x<n;x++){double cr=2.0*x/n-1.5,zr=0,zi=0;int k=0;while(k<50&&zr*zr+zi*zi<=4){double r=zr*zr-zi*zi+cr;zi=2*zr*zi+ci;zr=r;k++;}if(k==50)count++;}}printf("%d\\n",count);}
''', '''fn main(){let n=std::hint::black_box(400);let mut count=0;for y in 0..n {let ci=2.0*y as f64/n as f64-1.0;for x in 0..n {let cr=2.0*x as f64/n as f64-1.5;let(mut zr,mut zi,mut k)=(0.0,0.0,0);while k<50&&zr*zr+zi*zi<=4.0 {let r=zr*zr-zi*zi+cr;zi=2.0*zr*zi+ci;zr=r;k+=1;}if k==50 {count+=1;}}}println!("{}",count);}
''', '''n=400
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
''')
# A deterministic five-body all-pairs Newtonian simulation. All languages use the same
# flat position/velocity representation, time step and mass (no external benchmark code).
ptl='''fn work(steps: int) -> float
    var x = [0.0, 1.0, -1.0, 0.0, 0.0]
    var y = [0.0, 0.0, 0.0, 1.0, -1.0]
    var vx = [0.0, 0.0, 0.0, -0.5, 0.5]
    var vy = [0.0, 0.5, -0.5, 0.0, 0.0]
    for k in range(steps)
        for i in range(5)
            for j in range(i + 1, 5)
                let dx = x[i] - x[j]
                let dy = y[i] - y[j]
                let d2 = dx * dx + dy * dy + 0.01
                let mag = 0.001 / (d2 * math.sqrt(d2))
                vx[i] -= dx * mag
                vx[j] += dx * mag
                vy[i] -= dy * mag
                vy[j] += dy * mag
            end
        end
        for i in range(5)
            x[i] += 0.001 * vx[i]
            y[i] += 0.001 * vy[i]
        end
    end
    var energy = 0.0
    for i in range(5)
        energy += x[i] * x[i] + y[i] * y[i]
    end
    return energy
end
print(f"{work(20000):.9f}")
'''
c='''int main(){double x[]={0,1,-1,0,0},y[]={0,0,0,1,-1},vx[]={0,0,0,-0.5,0.5},vy[]={0,0.5,-0.5,0,0};for(int k=0;k<20000;k++){for(int i=0;i<5;i++)for(int j=i+1;j<5;j++){double dx=x[i]-x[j],dy=y[i]-y[j],d2=dx*dx+dy*dy+0.01,mag=0.001/(d2*sqrt(d2));vx[i]-=dx*mag;vx[j]+=dx*mag;vy[i]-=dy*mag;vy[j]+=dy*mag;}for(int i=0;i<5;i++){x[i]+=0.001*vx[i];y[i]+=0.001*vy[i];}}double e=0;for(int i=0;i<5;i++)e+=x[i]*x[i]+y[i]*y[i];printf("%.9f\\n",e);}
'''
rust='''fn main(){let mut x=[0.0f64,1.0,-1.0,0.0,0.0];let mut y=[0.0f64,0.0,0.0,1.0,-1.0];let mut vx=[0.0f64,0.0,0.0,-0.5,0.5];let mut vy=[0.0f64,0.5,-0.5,0.0,0.0];for _ in 0..std::hint::black_box(20000){for i in 0..5 {for j in i+1..5 {let dx=x[i]-x[j];let dy=y[i]-y[j];let d2=dx*dx+dy*dy+0.01;let mag=0.001/(d2*d2.sqrt());vx[i]-=dx*mag;vx[j]+=dx*mag;vy[i]-=dy*mag;vy[j]+=dy*mag;}}for i in 0..5 {x[i]+=0.001*vx[i];y[i]+=0.001*vy[i];}}let e:f64=(0..5).map(|i|x[i]*x[i]+y[i]*y[i]).sum();println!("{:.9}",e);}
'''
py='''import math
x=[0.0,1.0,-1.0,0.0,0.0]
y=[0.0,0.0,0.0,1.0,-1.0]
vx=[0.0,0.0,0.0,-0.5,0.5]
vy=[0.0,0.5,-0.5,0.0,0.0]
for k in range(20000):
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
'''
put('nbody',ptl,c,rust,py)
