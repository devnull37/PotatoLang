#!/usr/bin/env python3
"""Seeded NumPy differential checks through F4 AST + M3 runtime dispatch.

Usage: python numpy_diff.py --runner /tmp/m3-runner-target/debug/yukon-m3-acceptance
Requires NumPy. Does not stand in for R3/P1 whole-program conformance.
"""
import argparse, ast, pathlib, subprocess, tempfile
import numpy as np

def main():
    parser=argparse.ArgumentParser();parser.add_argument('--runner',required=True);opts=parser.parse_args()
    rng=np.random.default_rng(20261009);count=0
    with tempfile.TemporaryDirectory(prefix='ptl-m3-diff-') as tmp:
        root=pathlib.Path(tmp);script=root/'case.ptl'
        def check(code,expected,dtype=None):
            nonlocal count
            expected=np.asarray(expected)
            code+='\nprint(result.shape)\nprint(result.dtype)\nprint(result.tolist())\n'
            script.write_text(code)
            p=subprocess.run([opts.runner,str(script)],capture_output=True,text=True)
            assert p.returncode==0,(count,code,p.stderr)
            lines=p.stdout.splitlines();assert len(lines)==3,(code,p.stdout)
            shape=ast.literal_eval(lines[0]);assert shape==expected.shape,(count,code,shape,expected.shape)
            dt={'float32':'f32','float64':'f64','int32':'i32','int64':'i64','bool':'bool'}[str(expected.dtype)] if dtype is None else dtype
            assert lines[1]==dt,(code,lines[1],dt)
            actual=np.asarray(ast.literal_eval(lines[2])).reshape(shape)
            np.testing.assert_allclose(actual,expected,rtol=1e-5,atol=1e-6,err_msg=f'case {count}\n{code}')
            count+=1
        def tensor(x,dt):return f'tensor({x.tolist()}, dtype={dt}).reshape({x.shape})'
        for i in range(120):
            dt,d=('f32',np.float32) if i%2 else ('f64',np.float64)
            rank=int(rng.integers(0,4));sh=tuple(int(rng.integers(0,5)) for _ in range(rank))
            a=rng.uniform(0.25,2.0,sh).astype(d);b=rng.uniform(0.25,2.0,sh).astype(d)
            for op,fn in [('+',np.add),('-',np.subtract),('*',np.multiply),('/',np.divide),('//',np.floor_divide),('%',np.remainder),('**',np.power)]:
                check(f'let a = {tensor(a,dt)}\nlet b = {tensor(b,dt)}\nlet result = a {op} b',fn(a,b))
            if rank and a.size:
                axis=int(rng.integers(-rank,rank));keep=bool(i%2)
                for name in ['sum','mean','std','var','argmax']:
                    check(f'let x = {tensor(a,dt)}\nlet result = x.{name}(axis={axis}, keepdims={keep})',getattr(np,name)(a,axis=axis,keepdims=keep))
        for i in range(40):
            a=rng.normal(size=(int(rng.integers(1,5)),int(rng.integers(2,6)))).astype(np.float64)
            b=rng.normal(size=a.shape[-1]).astype(np.float64)
            base=f'let x = {tensor(a,"f64")}\n'
            check(base+f'let result = x + {tensor(b,"f64")}',a+b)
            check(base+'let result = x.T[::-1, ::-1]',a.T[::-1,::-1])
            check(base+'let result = x[x > 0]',a[a>0])
            c=rng.normal(size=(a.shape[1],int(rng.integers(1,5)))).astype(np.float64)
            check(base+f'let result = x @ {tensor(c,"f64")}',a@c)
        for i in range(20):
            # NumPy-created Fortran .npy, including i64 values beyond 2**53.
            d=[np.float32,np.float64,np.int32,np.int64,np.bool_][i%5]
            x=np.asfortranarray(np.arange(12).reshape(3,4).astype(d))
            if d==np.int64:x[0,0]=2**53+1
            file=root/'reference.npy';np.save(file,x)
            check(f'let result = load_npy("{file}")',x)
        # In-place copies, reverse views, and partial writes must preserve snapshots.
        a=np.arange(12,dtype=np.int64).reshape(3,4)
        check('var x = arange(12).reshape(3, 4)\nlet snapshot = x\nx[1, :] = tensor([9, 8, 7, 6])\nlet result = snapshot',a)
        changed=a.copy();changed[1,:]=[9,8,7,6]
        check('var x = arange(12).reshape(3, 4)\nlet snapshot = x\nx[1, :] = tensor([9, 8, 7, 6])\nlet result = x',changed)
    print(f'M3 NumPy differential: {count} cases passed (seed 20261009; NumPy {np.__version__})')
if __name__=='__main__':main()
