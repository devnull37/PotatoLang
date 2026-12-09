#!/usr/bin/env python3
"""Independent PyTorch forward/VJP oracle and same-thread convolution acceptance.
No NumPy dependency. Use a CPU torch installation and release examples m7_reference/m7_conv_bench.
"""
import argparse, ast, json, math, os, pathlib, statistics, struct, subprocess, time
import torch
import torch.nn.functional as F
ROOT = pathlib.Path(__file__).resolve().parents[2]

def write_npy(path,t):
    t=t.detach().cpu().contiguous()
    kinds={torch.float32:('<f4','f'),torch.float64:('<f8','d'),torch.int64:('<i8','q'),torch.bool:('|b1','?')}
    desc,fmt=kinds[t.dtype]
    header=repr({'descr':desc,'fortran_order':False,'shape':tuple(t.shape)}).encode()
    header+=b' '*((-len(header)-11)%64)+b'\n'
    path.write_bytes(b'\x93NUMPY\x01\x00'+struct.pack('<H',len(header))+header+struct.pack('<'+fmt*t.numel(),*t.reshape(-1).tolist()))

def read_npy(path):
    b=path.read_bytes(); n=struct.unpack('<H',b[8:10])[0]; h=ast.literal_eval(b[10:10+n].decode())
    fmt={'<f4':'f','<f8':'d','<i8':'q','|b1':'?'}[h['descr']]
    values=struct.unpack('<'+fmt*math.prod(h['shape']),b[10+n:]); dt={'f':torch.float32,'d':torch.float64,'q':torch.int64,'?':torch.bool}[fmt]
    return torch.tensor(values,dtype=dt).reshape(h['shape'])

def evaluate(op,ins,opts):
    if op=='conv':
        x,w,*b=ins
        return F.conv2d(x.permute(0,3,1,2),w.permute(3,2,0,1),b[0] if b else None,stride=int(opts[0]),padding=int(opts[1])).permute(0,2,3,1)
    if op=='pool': return F.max_pool2d(ins[0].permute(0,3,1,2),int(opts[0]),int(opts[1])).permute(0,2,3,1)
    if op=='norm':return F.layer_norm(ins[0],(ins[0].shape[-1],),ins[1] if len(ins)>1 else None,ins[2] if len(ins)>2 else None,float(opts[0]))
    if op=='attention':return F.scaled_dot_product_attention(*ins[:3],attn_mask=ins[3] if len(ins)>3 else None)
    if op=='embedding':return F.embedding(ins[1],ins[0])
    if op=='dropout':return F.dropout(ins[0],float(opts[0]),opts[1]=='true')
    raise ValueError(op)

def oracle(work):
    torch.manual_seed(7); torch.set_num_threads(1)
    cases=[]
    def add(op,ins,opts=[]):
        path=work/f'{len(cases):03}-{op}'; path.mkdir(parents=True,exist_ok=True)
        ins=[i.detach().clone().requires_grad_(i.is_floating_point()) for i in ins]
        for i,t in enumerate(ins):write_npy(path/f'in{i}.npy',t)
        (path/'config.txt').write_text(' '.join([op,str(len(ins)),*map(str,opts)]))
        out=evaluate(op,ins,opts); (out*out).sum().backward()
        cases.append((path,out.detach(),[i.grad for i in ins]))
    for dt in [torch.float32,torch.float64]:
        rand=lambda *s:torch.randn(s,dtype=dt)*0.3
        for stride in [1,2]:
            for pad in [0,1]: add('conv',[rand(2,5,4,2),rand(3,2,2,3),rand(3)],[stride,pad])
        add('conv',[rand(1,3,3,1),rand(1,1,1,1)],[1,0])
        for stride in [1,2]:add('pool',[rand(2,4,5,3)],[2,stride])
        for affine in [False,True]:add('norm',[rand(2,3,4),rand(4),rand(4)] if affine else [rand(2,3,4)],[1e-5])
        add('embedding',[rand(5,4),torch.tensor([[2,0,2],[4,2,1]])])
        for batch in [False,True]:
            leading=(2,) if batch else ()
            q,k,v=rand(*leading,3,4),rand(*leading,5,4),rand(*leading,5,2)
            add('attention',[q,k,v])
            add('attention',[q,k,v,rand(3,5)])
            mask=torch.rand(3,5)>0.4;mask[1,:]=False
            add('attention',[q,k,v,mask])
        for p,train in [(0.0,'true'),(0.7,'false'),(1.0,'true')]:add('dropout',[rand(2,4)],[p,train])
    subprocess.run([str(ROOT/'ptl_tensor/target/release/examples/m7_reference'),str(work)],check=True,env={**os.environ,'PTL_THREADS':'1'})
    errors=[]; max_abs=0.0; elements=0
    for path,out,grads in cases:
        checks=[('actual.npy',out)]+[(f'grad{i}.npy',g) for i,g in enumerate(grads) if g is not None]
        for filename,expected in checks:
            actual=read_npy(path/filename)
            tol=(2e-5,2e-6) if expected.dtype==torch.float32 else (1e-8,1e-10)
            if actual.shape!=expected.shape or not torch.allclose(actual,expected,rtol=tol[0],atol=tol[1]):errors.append(f'{path.name}/{filename}: max error {(actual-expected).abs().max().item()}')
            max_abs=max(max_abs,(actual-expected).abs().max().item() if actual.numel() else 0);elements+=actual.numel()
    result={'torch':torch.__version__,'cases':len(cases),'compared_elements':elements,'max_abs_error':max_abs,'errors':errors}
    print(json.dumps(result)); assert not errors,errors
    return result

def bench(work,threads):
    torch.set_num_threads(threads)
    env={**os.environ,'PTL_THREADS':str(threads)}
    output=subprocess.check_output([str(ROOT/'ptl_tensor/target/release/examples/m7_conv_bench'),str(work)],text=True,env=env)
    rust=json.loads(output.strip().splitlines()[-1])
    x=read_npy(work/'x.npy').permute(0,3,1,2).contiguous(memory_format=torch.channels_last)
    w=read_npy(work/'w.npy').permute(3,2,0,1).contiguous(memory_format=torch.channels_last)
    with torch.inference_mode():
        y=F.conv2d(x,w,padding=1).permute(0,2,3,1)
        actual=read_npy(work/'y.npy');assert torch.allclose(y,actual,rtol=2e-4,atol=2e-5),(y-actual).abs().max()
        for _ in range(5):F.conv2d(x,w,padding=1)
        samples=[]
        for _ in range(7):
            start=time.perf_counter();F.conv2d(x,w,padding=1);samples.append((time.perf_counter()-start)*1000)
    ratio=min(samples)/rust['best_ms']
    result={'torch':torch.__version__,'threads':threads,'ptl':rust,'torch_samples_ms':samples,'torch_best_ms':min(samples),'torch_median_ms':statistics.median(samples),'ptl_fraction_of_torch_throughput':ratio,'gate_pass':ratio>=0.4,'max_output_abs_error':(y-actual).abs().max().item()}
    print(json.dumps(result));return result

if __name__=='__main__':
    ap=argparse.ArgumentParser();ap.add_argument('--work',type=pathlib.Path,default=ROOT/'ptl_tensor/benches/.m7-reference-data');ap.add_argument('--bench-only',action='store_true');ap.add_argument('--output',type=pathlib.Path);args=ap.parse_args()
    args.work.mkdir(parents=True,exist_ok=True)
    results={}
    if not args.bench_only:results['oracle']=oracle(args.work/'oracle')
    results['benchmarks']=[bench(args.work/f'bench{n}',n) for n in [1,8]]
    if args.output:args.output.write_text(json.dumps(results,indent=2)+'\n')
    assert all(b['gate_pass'] for b in results['benchmarks']), 'M7 convolution throughput gate failed'
