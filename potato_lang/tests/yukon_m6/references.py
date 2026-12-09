#!/usr/bin/env python3
"""Existing NumPy/PyTorch CPU references, same M8 sizes and training schedules.

Reads Yukon-exported initial data/parameters; imports and file loads excluded from
reported training time. Random minibatch order differs (NumPy vs Philox).
"""
import argparse
import json
import time
from pathlib import Path
import numpy as np
import torch
import torch.nn.functional as F

torch.set_num_threads(2)
torch.set_num_interop_threads(1)

def run(name, data):
    load = lambda n: np.load(data / f"{name}-{n}.npy")
    if name == "linear_regression":
        x,y,xt,yt,w,b = [load(n) for n in ("x","y","xt","yt","w","b")]
        tick=time.perf_counter()
        for _ in range(100):
            d=x@w+b.reshape(1,1)-y
            w=w-0.15*(2*x.T@d/len(x)); b=b-0.15*2*d.mean(axis=0)
        loss=float(((xt@w+b.reshape(1,1)-yt)**2).mean()); assert loss<1e-8
        return time.perf_counter()-tick, loss
    if name == "kmeans":
        x,xt,yt,c = [load(n) for n in ("x","xt","yt","initial")]
        tick=time.perf_counter()
        for _ in range(8):
            labels=(((x[:,None,:]-c[None,:,:])**2).sum(axis=2)).argmin(axis=1)
            c=np.stack([x[labels==i].mean(axis=0) if np.any(labels==i) else c[i] for i in range(len(c))])
        distances=((xt[:,None,:]-c[None,:,:])**2).sum(axis=2)
        loss=float(distances.min(axis=1).mean()); assert loss<0.05
        assert np.mean(distances.argmin(axis=1)==yt)>=0.95
        return time.perf_counter()-tick,loss
    tensor = lambda n: torch.from_numpy(load(n))
    x,y,xt,yt = [tensor(n) for n in ("x","y","xt","yt")]
    fields=("kernel","bias","w","b") if name=="cnn" else ("table",) if name=="char_bigram" else ("w1","b1","w2","b2")
    p=[tensor(n).clone().requires_grad_(True) for n in fields]
    if name=="cnn":
        x=x.permute(0,3,1,2).contiguous(); xt=xt.permute(0,3,1,2).contiguous()
        # PTL flattens NHWC after pooling, so restore that layout before flattening.
        def forward(z):
            h=F.max_pool2d(F.relu(F.conv2d(z,p[0].permute(3,2,0,1).contiguous(),p[1])),2)
            return h.permute(0,2,3,1).reshape(len(z),-1)@p[2]+p[3]
        epochs,size,lr=40,len(x),0.03
    elif name=="char_bigram":
        forward=lambda z:F.embedding(z,p[0])
        epochs,size,lr=100,len(x),0.1
    else:
        forward=lambda z:torch.tanh(z@p[0]+p[1])@p[2]+p[3]
        epochs,size,lr=35,16,0.05
    optimizer=torch.optim.Adam(p,lr=lr)
    rng=np.random.default_rng(18)
    tick=time.perf_counter()
    for _ in range(epochs):
        order=torch.from_numpy(rng.permutation(len(x))) if name=="mlp" else torch.arange(len(x))
        for i in range(0,len(x),size):
            ix=order[i:i+size]; optimizer.zero_grad(set_to_none=True)
            loss=F.cross_entropy(forward(x[ix]),y[ix]); loss.backward()
            if name=="mlp": torch.nn.utils.clip_grad_norm_(p,1.0)
            optimizer.step()
    with torch.no_grad():
        logits=forward(xt); loss=float(F.cross_entropy(logits,yt))
        assert loss < (0.8 if name=="char_bigram" else 0.05), (name,loss)
        if name!="char_bigram": assert float((logits.argmax(1)==yt).float().mean())>=0.95
    return time.perf_counter()-tick,loss

def mnist(data):
    x=torch.from_numpy(np.load(data/'train_x.npy')); y=torch.from_numpy(np.load(data/'train_y.npy'))
    xt=torch.from_numpy(np.load(data/'test_x.npy')); yt=torch.from_numpy(np.load(data/'test_y.npy'))
    torch.manual_seed(42)
    p=[torch.from_numpy(np.load(data/f'{key}.npy')).clone().requires_grad_(True)
       for key in ('w1','b1','w2','b2')]
    optimizer=torch.optim.Adam(p,lr=1e-3)
    forward=lambda z:F.relu(z@p[0]+p[1])@p[2]+p[3]
    tick=time.perf_counter()
    order=torch.randperm(len(x))
    batches=[(x[order[i:i+64]],y[order[i:i+64]]) for i in range(0,len(x),64)]
    total=0.
    for xb,yb in batches:
        optimizer.zero_grad(set_to_none=True)
        loss=F.cross_entropy(forward(xb),yb); loss.backward(); optimizer.step()
        total+=float(loss.detach())*len(yb)
    seconds=time.perf_counter()-tick
    with torch.no_grad(): accuracy=float((forward(xt).argmax(1)==yt).float().mean())
    assert accuracy>=0.94,accuracy
    return seconds,accuracy

def main():
    parser=argparse.ArgumentParser();parser.add_argument('data',type=Path);parser.add_argument('--mnist',action='store_true');parser.add_argument('--report',type=Path,required=True);a=parser.parse_args()
    names=['mnist'] if a.mnist else ['linear_regression','mlp','cnn','char_bigram','kmeans']
    rows=[]
    for name in names:
        samples=[];quality=[]
        for _ in range(7):
            sec,metric=mnist(a.data) if a.mnist else run(name,a.data)
            samples.append(sec);quality.append(metric)
        row={'example':name,'raw_s':samples,'best_s':min(samples),'median_s':sorted(samples)[3],'quality':quality};rows.append(row);print(json.dumps(row),flush=True)
    a.report.write_text(json.dumps({'threads':2,'torch':torch.__version__,'numpy':np.__version__,'rows':rows},indent=2)+'\n')
if __name__=='__main__':main()
