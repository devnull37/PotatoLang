#!/usr/bin/env python3
"""Regenerate the 150 M3 tensor goldens using NumPy (not runtime output)."""
from pathlib import Path
import math
import numpy as np
ROOT=Path(__file__).resolve().parent
CASES=ROOT/'golden'

def cases():
    out=[]
    def add(name,code,value): out.append((name,code,np.asarray(value)))
    dtypes=[('f32',np.float32),('f64',np.float64),('i32',np.int32),('i64',np.int64),('bool',np.bool_)]
    for dt,d in dtypes:
        for label,expr,value in [
            ('nested',f'tensor([[1, 2, 3], [4, 5, 6]], dtype={dt})',np.array([[1,2,3],[4,5,6]],dtype=d)),
            ('empty',f'tensor([[], []], dtype={dt})',np.empty((2,0),dtype=d)),
            ('scalar',f'tensor(1, dtype={dt})',np.array(1,dtype=d)),
            ('zeros',f'zeros(2, 3, dtype={dt})',np.zeros((2,3),dtype=d)),
            ('ones',f'ones((1, 3), dtype={dt})',np.ones((1,3),dtype=d)),
            ('full',f'full((2, 2), 3, dtype={dt})',np.full((2,2),3,dtype=d)),
            ('eye',f'eye(2, 3, dtype={dt})',np.eye(2,3,dtype=d)),
        ]: add(dt+'_'+label,expr,value)
    for dt,d in dtypes[:4]:
        a=np.array([[-7,2,9],[4,-5,6]],dtype=d);b=np.array([[2,3,2],[3,2,4]],dtype=d)
        for op,fn in [('+',np.add),('-',np.subtract),('*',np.multiply),('/',np.divide),('//',np.floor_divide),('%',np.remainder),('**',np.power)]:
            aa=np.abs(a) if op=='**' else a
            code=f'let a = tensor({aa.tolist()}, dtype={dt})\nlet b = tensor({b.tolist()}, dtype={dt})\nlet result = a {op} b'
            v=fn(aa,b);add(dt+'_op_'+{'+':'add','-':'sub','*':'mul','/':'div','//':'floor','%':'rem','**':'pow'}[op],code,v)
    for dt,d in dtypes:
        a=np.array([1,0,3],dtype=d);b=np.array([1,2,0],dtype=d)
        for op,fn in [('==',np.equal),('!=',np.not_equal),('<',np.less),('<=',np.less_equal),('>',np.greater),('>=',np.greater_equal)]:
            code=f'let a = tensor({a.tolist()}, dtype={dt})\nlet b = tensor({b.tolist()}, dtype={dt})\nlet result = a {op} b'
            add(dt+'_cmp_'+str(len(out)),code,fn(a,b))
    for dt,d in dtypes[:2]:
        a=np.array([[1,2,3],[4,5,6]],dtype=d)
        for i,n in enumerate(['sum','mean','max','min','argmax','argmin','prod','std','var','logsumexp']):
            ax=[None,0,1][i%3];keep=i%2==1
            if n=='logsumexp': v=np.log(np.sum(np.exp(a),axis=ax,keepdims=keep))
            elif n in ['argmax','argmin']: v=getattr(np,n)(a,axis=ax,keepdims=keep)
            else:v=getattr(np,n)(a,axis=ax,keepdims=keep)
            code=f'let x = tensor({a.tolist()}, dtype={dt})\nlet result = '+(f'{n}(x, axis={ax}, keepdims={keep})' if i%2 else f'x.{n}(axis={ax}, keepdims={keep})')
            add(dt+'_reduce_'+n,code,v)
    a=np.arange(12,dtype=np.float32).reshape(3,4)
    base='let x = arange(12).astype(f32).reshape(3, 4)\n'
    for n,expr,v in [
        ('reshape','x.reshape((2, -1))',a.reshape(2,-1)),('function_reshape','reshape(x, (4, 3))',a.reshape(4,3)),
        ('T','x.T',a.T),('transpose','x.transpose(1, 0)',a.transpose(1,0)),('function_transpose','transpose(x)',a.T),
        ('squeeze','ones(1, 2, 1).squeeze()',np.ones((2,),np.float32)),
        ('squeeze_axis','squeeze(ones(1, 2, 1), axis=0)',np.ones((2,1),np.float32)),
        ('expand','expand_dims(x, axis=1)',np.expand_dims(a,1)),('rearrange','rearrange(x, "A B -> B A")',a.T),
        ('slice','x[1:, ::2]',a[1:,::2]),('reverse','x[::-1, ::-1]',a[::-1,::-1]),('newaxis','x[:, None]',a[:,None]),
        ('ellipsis','x[..., 1:3]',a[...,1:3]),('mask','x[x > 5]',a[a>5]),('take','x[tensor([2, 0])]',a[[2,0]]),
        ('concatenate','concatenate([x, x], axis=0)',np.concatenate([a,a],axis=0)),('stack','stack([x, x], axis=-1)',np.stack([a,a],axis=-1)),
    ]: add('shape_'+n,base+'let result = '+expr,v)
    for dt,d in dtypes[:2]:
        a=np.array([[-1.0,0.0,1.0],[0.5,1.5,2.0]],dtype=d)
        for n in ['exp','log','sqrt','tanh','sigmoid','relu','gelu','abs']:
            x=np.abs(a)+0.5 if n in ['log','sqrt'] else a
            v={'sigmoid':lambda x:1/(1+np.exp(-x)),'relu':lambda x:np.maximum(x,0),'gelu':lambda x:0.5*x*(1+np.vectorize(math.erf)(x/math.sqrt(2)))}.get(n,lambda x:getattr(np,n)(x))(x)
            v=v.astype(d)
            add(dt+'_unary_'+n,f'let x = tensor({x.tolist()}, dtype={dt})\nlet result = '+(f'{n}(x)' if n in ['relu','gelu','sigmoid'] else f'x.{n}()'),v)
    a=np.arange(6,dtype=np.float64).reshape(2,3)
    add('matmul','let result = tensor([[1, 2], [3, 4]], dtype=f64) @ tensor([[2, 1], [0, 2]], dtype=f64)',np.array([[1,2],[3,4]],np.float64)@np.array([[2,1],[0,2]],np.float64))
    add('bias','let result = zeros(2, 3) + tensor([1.0, 2.0, 3.0])',np.zeros((2,3),np.float32)+np.array([1,2,3],np.float32))
    add('where','let x = arange(6).astype(f64).reshape(2, 3)\nlet result = where(x > 2, x, -x)',np.where(a>2,a,-a))
    add('clip','let x = arange(6).astype(f64).reshape(2, 3)\nlet result = x.clip(1.0, 4.0)',np.clip(a,1,4))
    assert len(out)==150,len(out)
    return out

def main():
    CASES.mkdir(exist_ok=True)
    for i,(name,code,value) in enumerate(cases()):
        if not code.startswith('let '):code='let result = '+code
        scalar='_reduce_' in name and value.ndim==0
        code+=('\nprint(result)\n' if scalar else '\nprint(result.shape)\nprint(result.dtype)\nprint(result.tolist())\n')
        dtype={'float32':'f32','float64':'f64','int32':'i32','int64':'i64','bool':'bool'}[str(value.dtype)]
        p=CASES/f'{i+1:03}_{name}.ptl';p.write_text(code);p.with_suffix('.out').write_text((str(value.item())+'\n') if scalar else f'{value.shape}\n{dtype}\n{value.tolist()}\n')
    faults={
        'column_vector':'zeros(3, 1) + zeros(3)',
        'column_loss':'zeros(4, 1) - zeros(4)',
        'rank_promotion':'zeros(2, 3, 4) + zeros(3, 4)',
        'unit_bias':'zeros(2, 3) + zeros(1)',
        'bad_last_dim':'zeros(2, 3) + zeros(2)',
        'dtype':'zeros(2, dtype=f32) + zeros(2, dtype=f64)',
        'float_into_int':'ones(2, dtype=i64) + 0.5',
        'reshape':'zeros(3).reshape(2, 2)',
        'matmul':'zeros(2, 3) @ zeros(4, 2)',
        'bad_axis':'zeros(2, 3).sum(axis=2)',
    }
    for name,expr in faults.items():
        p=CASES/f'fault_{name}.ptl';p.write_text('print('+expr+')\n');p.with_suffix('.fault').write_text({'dtype':'X403','float_into_int':'X403','reshape':'X408','matmul':'X401','bad_axis':'X404'}.get(name,'X402')+'\n')
    print('Generated 150 NumPy-backed goldens and 10 fault programs')
if __name__=='__main__':main()
