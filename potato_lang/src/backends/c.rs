//! P8: optimizing C AOT over P4's monomorphic typed IR, with shared P5 runtime imports.
//! C expressions preserve left-to-right evaluation; checked operations never use C signed UB.
use crate::{error::Diag, jit::{aot, Lowered}};
use ptl_jit::{ir::*, verify};
mod ownership;
mod ffi;
mod affine;
mod ranges;
mod loops;
mod arrays;
mod normalize;
mod lazy;
mod depth;
mod modreduce;
mod simd;
use std::{collections::{HashMap, HashSet}, fmt::Write, path::{Path,PathBuf}, process::Command};

fn quote(s: &str) -> String {
    let mut out=String::from("\"");
    for b in s.as_bytes() { match b { b'"'=>out.push_str("\\\""), b'\\'=>out.push_str("\\\\"), 32..=126=>out.push(*b as char), _=>write!(out,"\\{:03o}",b).unwrap() } }
    out.push('"'); out
}
fn integer_literal(n:i128)->String {if n==i64::MIN as i128 {"INT64_MIN".into()}else{format!("INT64_C({n})")}}
fn bytes(data: &[u8]) -> String {
    let mut out=String::from("\"");
    for b in data { write!(out,"\\{:03o}",b).unwrap(); }
    out.push('"'); out
}
fn ty(t: Ty) -> String { match t { Ty::I64=>"int64_t".into(), Ty::F64=>"double".into(), Ty::Bool=>"bool".into(), Ty::Rec(r)=>format!("R{}",r.0),Ty::Opt(r)=>format!("O{}",r.0),Ty::List(_)=>"List*".into(),Ty::Tensor(..)=>"Tensor*".into(),Ty::Handle(_)=>"void*".into() } }
fn key(t:Ty)->String { match t {Ty::I64=>"i".into(),Ty::F64=>"f".into(),Ty::Bool=>"b".into(),Ty::Rec(r)=>format!("r{}",r.0),Ty::Opt(r)=>format!("o{}",r.0),Ty::List(r)=>format!("l{}",r.0),Ty::Tensor(..)=>"t".into(),Ty::Handle(_)=>"h".into()} }
fn copy(t:Ty,v:&str)->String { format!("copy_{}({v})",key(t)) }
fn drop(t:Ty,v:&str)->String { format!("drop_{}({v});",key(t)) }
fn slots(m:&Module,t:Ty,v:&str)->Vec<(Ty,String)> { match t {
    Ty::Rec(r)=>m.record(r).fields.iter().enumerate().flat_map(|(i,(_,t))|slots(m,*t,&format!("({v}).f{i}"))).collect(),
    Ty::Opt(r)=>{ let mut a=vec![(Ty::Bool,format!("({v}).present"))];a.extend(slots(m,m.ty(r),&format!("({v}).value")));a },
    _=>vec![(t,v.into())],
} }
fn encode(t:Ty,v:&str)->String { match t {Ty::F64=>format!("bits({v})"),Ty::List(_)|Ty::Handle(_)|Ty::Tensor(..)=>format!("(uint64_t)(uintptr_t)({v})"),_=>format!("(uint64_t)({v})")} }
fn decode(m:&Module,t:Ty,raw:&str,k:&mut usize)->String { match t {
    Ty::Rec(r)=>format!("(R{}){{ {} }}",r.0,m.record(r).fields.iter().map(|(_,t)|decode(m,*t,raw,k)).collect::<Vec<_>>().join(",")),
    Ty::Opt(r)=>{let tag=decode(m,Ty::Bool,raw,k);let v=decode(m,m.ty(r),raw,k);format!("(O{}){{{tag},{v}}}",r.0)},
    _=>{let s=format!("{raw}[{}]",*k);*k+=1;match t {Ty::F64=>format!("number({s})"),_=>format!("({})({s})",ty(t))}},
} }

fn expr_locals(e: &Expr, visit: &mut impl FnMut(LocalId, bool)) {
    use ExprKind::*;
    match &e.kind {
        Local(l) => visit(*l, false),
        Unary(_, e) | Some(_, e) | IsNone(e) | Unwrap(e) | Field(e, _) | Len(e) => expr_locals(e, visit),
        Binary(_, a, b) | ListRepeat(_, a, b) | Index(a, b) | TensorDim(a, b) => { expr_locals(a, visit); expr_locals(b, visit); }
        Cond(c, a, b) => { expr_locals(c, visit); expr_locals(a, visit); expr_locals(b, visit); }
        Call(_, args) | CallHost(_, args) | Record(_, args) | List(_, args) => for e in args { expr_locals(e, visit); },
        TensorGet(e, args) => { expr_locals(e, visit); for e in args { expr_locals(e, visit); } }
        I64(_) | F64(_) | Bool(_) | NoneOf(_) | Static(..) => {}
    }
}
fn stmt_locals(s: &Stmt, visit: &mut impl FnMut(LocalId, bool)) {
    fn place(p: &Place, visit: &mut impl FnMut(LocalId, bool)) {
        visit(p.local, false); visit(p.local, true);
        for e in &p.path { if let PlaceElem::Index(e) = e { expr_locals(e, visit); } }
    }
    use StmtKind::*;
    match &s.kind {
        Set(l, e) => { expr_locals(e, visit); visit(*l, true); }
        Assign(p, e) | Push(p, e) => { expr_locals(e, visit); place(p, visit); }
        Pop(p, dest) => { place(p, visit); if let Some(l) = dest { visit(*l, true); } }
        Expr(e) | Return(Some(e)) => expr_locals(e, visit),
        If(e, yes, no) => { expr_locals(e, visit); for s in yes.iter().chain(no) { stmt_locals(s, visit); } }
        While(e, body) => { expr_locals(e, visit); for s in body { stmt_locals(s, visit); } }
        ForRange { var, start, end, step, body } => {
            visit(*var, true); expr_locals(start, visit); expr_locals(end, visit);
            if let Some(e) = step { expr_locals(e, visit); }
            for s in body { stmt_locals(s, visit); }
        }
        Break | Continue | Return(None) => {}
    }
}
fn local_accesses(f: &Function) -> Vec<(usize, usize)> {
    let mut counts = vec![(0, 0); f.locals.len()];
    for s in &f.body { stmt_locals(s, &mut |l, write| {
        if write { counts[l.0 as usize].1 += 1; } else { counts[l.0 as usize].0 += 1; }
    }); }
    counts
}


fn c_layout(m:&Module,t:Ty)->(usize,usize) {
    let fields=match t {Ty::Rec(r)=>m.record(r).fields.iter().map(|(_,t)|*t).collect(),Ty::Opt(r)=>vec![Ty::Bool,m.ty(r)],Ty::Bool=>return(1,1),_=>return(8,8)};
    let(mut size,mut align)=(0usize,1usize);
    for t in fields {let(s,a)=c_layout(m,t);size=size.next_multiple_of(a)+s;align=align.max(a);}
    (size.next_multiple_of(align).max(1),align)
}
fn c_offsets(m:&Module,t:Ty,base:usize,out:&mut Vec<usize>) {
    let fields=match t {
        Ty::Rec(r)=>m.record(r).fields.iter().map(|(_,t)|*t).collect(),
        Ty::Opt(r)=>vec![Ty::Bool,m.ty(r)],
        _=>{out.push(base);return;}
    };
    let mut offset=0usize;
    for t in fields {
        let(size,align)=c_layout(m,t);
        offset=offset.next_multiple_of(align);
        c_offsets(m,t,base+offset,out);
        offset+=size;
    }
}
fn compatible(m:&Module,t:Ty)->bool {
    match t {
        Ty::List(r)=>{
            let element=m.ty(r);
            let(offsets,size)=ptl_jit::layout::mem_layout(&ptl_jit::layout::slots(m,element));
            let mut c=vec![];c_offsets(m,element,0,&mut c);
            c_layout(m,element).0==size&&c==offsets&&compatible(m,element)
        },
        Ty::Rec(r)=>m.record(r).fields.iter().all(|(_,t)|compatible(m,*t)),
        Ty::Opt(r)=>compatible(m,m.ty(r)),
        _=>true,
    }
}

/// Compute locals of `Ty::List(_)` that are freshly created by `List`/`ListRepeat` and never
/// aliased, passed to a call, or stored into another container (returning them at the end is fine).
fn find_unique_lists(f: &Function, borrowed: &HashSet<LocalId>) -> HashSet<LocalId> {
    let mut cands: HashSet<LocalId> = f.locals.iter().enumerate().skip(f.n_params)
        .filter(|(k, l)| matches!(l.ty, Ty::List(_)) && !borrowed.contains(&LocalId(*k as u32)))
        .map(|(k, _)| LocalId(k as u32))
        .collect();
    if cands.is_empty() { return cands; }
    let mut bad = HashSet::new();
    let mut has_set = HashSet::new();
    fn walk_e(e: &Expr, cands: &HashSet<LocalId>, bad: &mut HashSet<LocalId>) {
        use ExprKind::*;
        match &e.kind {
            Local(l) => { if cands.contains(l) { bad.insert(*l); } }
            Index(a, b) => {
                if !matches!(a.kind, Local(l) if cands.contains(&l)) { walk_e(a, cands, bad); }
                walk_e(b, cands, bad);
            }
            Len(a) => { if !matches!(a.kind, Local(l) if cands.contains(&l)) { walk_e(a, cands, bad); } }
            Unary(_, a) | Some(_, a) | IsNone(a) | Unwrap(a) | Field(a, _) => walk_e(a, cands, bad),
            Binary(_, a, b) | ListRepeat(_, a, b) | TensorDim(a, b) => { walk_e(a, cands, bad); walk_e(b, cands, bad); }
            Cond(c, a, b) => { walk_e(c, cands, bad); walk_e(a, cands, bad); walk_e(b, cands, bad); }
            Call(_, args) | CallHost(_, args) | Record(_, args) | List(_, args) => for a in args { walk_e(a, cands, bad); },
            TensorGet(a, ix) => { walk_e(a, cands, bad); for k in ix { walk_e(k, cands, bad); } }
            I64(_) | F64(_) | Bool(_) | NoneOf(_) | Static(..) => {}
        }
    }
    fn walk_b(ss: &[Stmt], cands: &HashSet<LocalId>, bad: &mut HashSet<LocalId>, has_set: &mut HashSet<LocalId>) {
        for s in ss {
            match &s.kind {
                StmtKind::Set(l, e) if cands.contains(l) => {
                    has_set.insert(*l);
                    match &e.kind {
                        ExprKind::List(_, args) => for a in args { walk_e(a, cands, bad); },
                        ExprKind::ListRepeat(_, a, n) => { walk_e(a, cands, bad); walk_e(n, cands, bad); },
                        _ => { bad.insert(*l); walk_e(e, cands, bad); }
                    }
                }
                StmtKind::Set(_, e) | StmtKind::Expr(e) => walk_e(e, cands, bad),
                StmtKind::Assign(p, e) => {
                    walk_e(e, cands, bad);
                    if cands.contains(&p.local) && p.path.is_empty() { bad.insert(p.local); }
                    for el in &p.path { if let PlaceElem::Index(i) = el { walk_e(i, cands, bad); } }
                }
                StmtKind::Push(p, e) => {
                    walk_e(e, cands, bad);
                    if cands.contains(&p.local) { bad.insert(p.local); }
                    for el in &p.path { if let PlaceElem::Index(i) = el { walk_e(i, cands, bad); } }
                }
                StmtKind::Pop(p, _) => {
                    if cands.contains(&p.local) { bad.insert(p.local); }
                    for el in &p.path { if let PlaceElem::Index(i) = el { walk_e(i, cands, bad); } }
                }
                StmtKind::Return(Some(e)) => {
                    if !matches!(e.kind, ExprKind::Local(l) if cands.contains(&l)) { walk_e(e, cands, bad); }
                }
                StmtKind::If(e, a, b) => { walk_e(e, cands, bad); walk_b(a, cands, bad, has_set); walk_b(b, cands, bad, has_set); }
                StmtKind::While(e, b) => { walk_e(e, cands, bad); walk_b(b, cands, bad, has_set); }
                StmtKind::ForRange { var, start, end, step, body } => {
                    bad.insert(*var); walk_e(start, cands, bad); walk_e(end, cands, bad);
                    if let Some(e) = step { walk_e(e, cands, bad); }
                    walk_b(body, cands, bad, has_set);
                }
                StmtKind::Break | StmtKind::Continue | StmtKind::Return(None) => {}
            }
        }
    }
    walk_b(&f.body, &cands, &mut bad, &mut has_set);
    cands.retain(|l| has_set.contains(l) && !bad.contains(l));
    cands
}

/// Collect locals mutated in-place by `Assign(p, _)` (non-empty path), `Push`, or `Pop`.
fn find_mutated_lists(f: &Function) -> HashSet<LocalId> {
    let mut out = HashSet::new();
    fn visit(ss: &[Stmt], out: &mut HashSet<LocalId>) {
        for s in ss {
            match &s.kind {
                StmtKind::Assign(p, _) if !p.path.is_empty() => { out.insert(p.local); }
                StmtKind::Push(p, _) | StmtKind::Pop(p, _) => { out.insert(p.local); }
                StmtKind::If(_, a, b) => { visit(a, out); visit(b, out); }
                StmtKind::While(_, b) | StmtKind::ForRange { body: b, .. } => visit(b, out),
                _ => {}
            }
        }
    }
    visit(&f.body, &mut out);
    out
}

type Facts=(HashMap<LocalId,LocalId>,HashMap<LocalId,LocalId>,HashSet<(LocalId,LocalId,bool)>,HashMap<LocalId,i64>,HashMap<LocalId,ranges::Range>,HashMap<LocalId,ranges::Range>,HashMap<LocalId,ranges::Range>,HashMap<LocalId,LocalId>);
struct Gen<'a> { lower:&'a Lowered, f:&'a Function, next:usize, aliases:HashMap<LocalId,LocalId>, lengths:HashMap<LocalId,LocalId>, ints:HashMap<LocalId,i64>, initialized:HashSet<LocalId>, proofs:HashSet<(LocalId,LocalId,bool)>, deferred:bool, float_deferred:bool, float_local:bool, borrowed:&'a [HashSet<LocalId>], borrowed_here:HashSet<LocalId>, owners:HashSet<LocalId>, movable:HashSet<LocalId>, regions:Vec<(String,Ty,String,Ty)>, region_candidate:bool, ranges:HashMap<LocalId,ranges::Range>, sizes:HashMap<LocalId,ranges::Range>, elem_ranges:HashMap<LocalId,ranges::Range>, list_same_len:HashMap<LocalId,LocalId>, unique_locals:HashSet<LocalId>, mutated_lists:HashSet<LocalId>, proven_trees:&'a [Option<depth::ProvenAdditive>], range_enabled:bool, arrays:HashMap<LocalId,usize>, skip_check:bool, effectful:&'a [bool], loop_depth:usize, lazy:HashSet<LocalId>, me:usize, clones:&'a [bool], nodepth:bool, ret_unchecked:&'a [bool], acc_active:HashSet<LocalId>, lazy_arrays:HashSet<LocalId>, defs:HashMap<LocalId,Expr>, access:Vec<(usize,usize)> }
impl<'a> Gen<'a> {
    fn m(&self)->&Module { &self.lower.module }
    fn t(&self,e:&Expr)->Result<Ty,String> { verify::type_of(self.m(),self.f,e).ok_or_else(||"unit expression".into()) }
    fn constant(&self,e:&Expr)->Option<i64> {match e.kind {ExprKind::I64(n)=>Some(n),ExprKind::Local(l)=>self.ints.get(&l).copied(),_=>None}}
    fn fresh(&mut self)->String {let n=self.next;self.next+=1;format!("v{n}")}
    /// At a return, a pending float fault is raised directly: no later frame can observe it.
    fn exit_float(&self)->String {
        if self.float_local {format!("{}if(__builtin_expect(float_overflow,0))fault(c);",self.lazy_scan())}else{String::new()}
    }
    /// Pending NaN/Inf may sit in lazily updated array elements; check them before any effect and at exit.
    fn lazy_scan(&self)->String {
        let mut ids:Vec<_>=self.lazy_arrays.iter().collect();ids.sort_by_key(|l|l.0);
        ids.iter().map(|l|format!("if(live{0}){{for(int jj=0;jj<{1};jj++)dfinite(&float_overflow,a{0}[jj],a{0}[jj],a{0}[jj]);}}",l.0,self.arrays[l])).collect()
    }
    fn publish_float(&self)->&'static str {
        if self.float_local {"c->float_fault|=float_overflow;"}else{""}
    }
    fn barrier(&self)->String {
        format!("{}{}{}",if self.deferred{"int_check(c,overflow);"}else{""},self.publish_float(),if self.float_deferred{"float_check(c);"}else{""})
    }
    fn integer(&self,op:&str,a:&str,b:&str)->String {
        if self.deferred {format!("d{op}(&overflow,{a},{b})")}else{format!("{op}(c,{a},{b})")}
    }
    fn finite(&self,r:&str,a:&str,b:&str)->String {
        if self.float_deferred {format!("dfinite(&float_overflow,{r},{a},{b})")}
        else {format!("ptl_finite(c,{r},{a},{b})")}
    }
    fn root(&self,mut l:LocalId)->LocalId { let mut seen=HashSet::new();while seen.insert(l) {if let Some(x)=self.aliases.get(&l) {l=*x}else{break}} l }
    fn local(&self,e:&Expr)->Option<LocalId> {if let ExprKind::Local(l)=e.kind {Some(self.root(l))}else{None}}
    fn invalidate(&mut self,l:LocalId) {
        let root=self.root(l);
        self.aliases.retain(|a,b|*a!=l&&*b!=l);
        self.lengths.retain(|length,list|*length!=l&&*list!=l&&*list!=root);
        self.ints.remove(&l);self.ranges.remove(&l);
        self.elem_ranges.remove(&l);self.elem_ranges.remove(&root);
        self.proofs.retain(|(list,index,_)|*list!=l&&*list!=root&&*index!=l&&*index!=root);
    }
    fn invalidate_loop(&mut self,body:&[Stmt]) {
        let mut writes=HashSet::new();
        for s in body {stmt_locals(s,&mut |l,write|{if write{writes.insert(l);}});}
        for l in writes {self.invalidate(l);}
        fn changed(ss:&[Stmt],sizes:&mut HashMap<LocalId,ranges::Range>,elems:&mut HashMap<LocalId,ranges::Range>,same_len:&mut HashMap<LocalId,LocalId>) {
            for s in ss {match &s.kind {
                StmtKind::Set(l,_)=>{sizes.remove(l);elems.remove(l);same_len.retain(|a,b|a!=l&&b!=l);},
                StmtKind::Assign(p,_)=>{elems.remove(&p.local);if p.path.is_empty(){sizes.remove(&p.local);same_len.retain(|a,b|a!=&p.local&&b!=&p.local);}},
                StmtKind::Push(p,_)|StmtKind::Pop(p,_)=>{sizes.remove(&p.local);elems.remove(&p.local);same_len.retain(|a,b|a!=&p.local&&b!=&p.local);},
                StmtKind::If(_,a,b)=>{changed(a,sizes,elems,same_len);changed(b,sizes,elems,same_len);},StmtKind::While(_,b)|StmtKind::ForRange{body:b,..}=>changed(b,sizes,elems,same_len),_=>()
            }}
        }
        changed(body,&mut self.sizes,&mut self.elem_ranges,&mut self.list_same_len);
    }
    fn elem_range_of(&self,e:&Expr)->Option<ranges::Range> {
        match &e.kind {
            ExprKind::Local(l)=>self.local(e).and_then(|r|self.elem_ranges.get(&r).copied()).or_else(||self.elem_ranges.get(l).copied()),
            ExprKind::ListRepeat(_,a,_)=>self.constant(a).map(|c|ranges::Range(c as i128,c as i128)).or_else(||if self.range_enabled{ranges::expr(self,a)}else{None}),
            ExprKind::List(_,args)=>{
                if args.is_empty(){return Some(ranges::Range(0,0));}
                let mut lo=i128::MAX;let mut hi=i128::MIN;
                for a in args {
                    let r=self.constant(a).map(|c|ranges::Range(c as i128,c as i128))?;
                    lo=lo.min(r.0);hi=hi.max(r.1);
                }
                Some(ranges::Range(lo,hi))
            },
            _=>None,
        }
    }
    fn array_of(&self,a:&Expr)->Option<(LocalId,usize)> {if let ExprKind::Local(l)=a.kind {self.arrays.get(&l).map(|n|(l,*n))}else{None}}
    fn array_elem(&self,l:LocalId)->Ty {let Ty::List(el)=self.f.local_ty(l) else{unreachable!()};self.m().ty(el)}
    fn array_live(&self,l:LocalId)->String {if self.initialized.contains(&l){String::new()}else{format!("if(!live{})fault(c);",l.0)}}
    fn array_idx(&self,k:&str,range:Option<ranges::Range>,n:usize)->String {
        match range {
            Some(r) if self.range_enabled&&r.0>=0&&r.1<n as i128=>format!("(bounded?{k}:index_at(c,{k},{n}))"),
            Some(r) if self.range_enabled&&r.0>=0=>format!("(bounded?index_positive(c,{k},{n}):index_at(c,{k},{n}))"),
            _=>format!("index_at(c,{k},{n})"),
        }
    }
    /// Index facts guaranteed after the condition `e` evaluated to false.
    fn negated_facts(&self,e:&Expr)->Vec<(LocalId,LocalId,bool)> {
        let mut below=vec![];let mut negative=vec![];
        fn collect(g:&Gen<'_>,e:&Expr,below:&mut Vec<(LocalId,LocalId)>,negative:&mut Vec<LocalId>) {
            match &e.kind {
                ExprKind::Binary(BinOp::Or,a,b)=>{collect(g,a,below,negative);collect(g,b,below,negative);},
                ExprKind::Binary(BinOp::Ge,a,b)=>if let Some(i)=g.local(a) {match &b.kind {ExprKind::Len(t)=>{if let Some(t)=g.local(t){below.push((t,i));}},ExprKind::Local(n)=>{if let Some(t)=g.lengths.get(n){below.push((*t,i));}},_=>{}}},
                ExprKind::Binary(BinOp::Lt,a,b)=>if let(Some(i),ExprKind::I64(0))=(g.local(a),&b.kind) {negative.push(i);},
                _=>{}
            }
        }
        collect(self,e,&mut below,&mut negative);
        below.into_iter().map(|(t,i)|(t,i,negative.contains(&i))).collect()
    }
    fn absorbs_here(&self,e:&Expr,s:LocalId)->bool {lazy::absorbs_via(e,s,&|x|self.root(x)==self.root(s),&|x|self.defs.get(&x).cloned())}
    fn const_f(&self,e:&Expr)->Option<f64> {
        match &e.kind {ExprKind::F64(v) if v.is_finite()=>Some(*v),ExprKind::Local(l)=>match self.defs.get(l).map(|d|&d.kind) {Some(ExprKind::F64(v)) if v.is_finite()=>Some(*v),_=>None},_=>None}
    }
    /// Never negative or -inf (it may be NaN or +inf): sums of squares, absolute values, nonnegative constants.
    fn nonneg(&self,e:&Expr,depth:usize)->bool {
        if depth>8 {return false;}
        match &e.kind {
            ExprKind::F64(v)=>*v>=0.0,
            ExprKind::Local(l)=>self.defs.get(l).is_some_and(|d|self.nonneg(d,depth+1)),
            ExprKind::Unary(UnOp::Abs|UnOp::Sqrt,_)=>true,
            ExprKind::Binary(BinOp::Mul,a,b)=>matches!((&a.kind,&b.kind),(ExprKind::Local(x),ExprKind::Local(y)) if x==y),
            ExprKind::Binary(BinOp::Add,a,b)=>self.nonneg(a,depth+1)&&self.nonneg(b,depth+1),
            _=>false,
        }
    }
    /// `s < C` / `s <= C` for a nonnegative s and a finite constant C: when the comparison holds s is finite, so
    /// the finite check on s is needed only when it fails (the loop-exit path), not on every iteration.
    fn guarded_compare(&mut self,op:&BinOp,a:&Expr,b:&Expr)->Result<Option<String>,String> {
        if !self.float_deferred||!matches!(op,BinOp::Lt|BinOp::Le)||self.t(a).ok()!=Some(Ty::F64) {return Ok(None);}
        let Some(limit)=self.const_f(b) else{return Ok(None)};
        if !self.nonneg(a,0) {return Ok(None);}
        self.skip_check=true;let x=self.expr(a)?;let(v,r)=(self.fresh(),self.fresh());
        Ok(Some(format!("({{double {v}={x};bool {r}=({v} {} {limit:.17e});if(__builtin_expect(!{r},0))dfinite(&float_overflow,{v},{v},{v});{r};}})",if *op==BinOp::Lt{"<"}else{"<="})))
    }
    fn facts(&self)->Facts {(self.aliases.clone(),self.lengths.clone(),self.proofs.clone(),self.ints.clone(),self.ranges.clone(),self.sizes.clone(),self.elem_ranges.clone(),self.list_same_len.clone())}
    fn set_facts(&mut self,f:Facts) {self.aliases=f.0;self.lengths=f.1;self.proofs=f.2;self.ints=f.3;self.ranges=f.4;self.sizes=f.5;self.elem_ranges=f.6;self.list_same_len=f.7;}
    /// Facts that hold on both incoming paths; intervals widen to their hull.
    fn join(a:Facts,b:Facts)->Facts {
        let same=|x:&HashMap<LocalId,LocalId>,y:&HashMap<LocalId,LocalId>|x.iter().filter(|(k,v)|y.get(k)==Some(v)).map(|(k,v)|(*k,*v)).collect::<HashMap<_,_>>();
        let hull=|x:&HashMap<LocalId,ranges::Range>,y:&HashMap<LocalId,ranges::Range>|x.iter().filter_map(|(k,r)|y.get(k).map(|q|(*k,ranges::Range(r.0.min(q.0),r.1.max(q.1))))).collect::<HashMap<_,_>>();
        (same(&a.0,&b.0),same(&a.1,&b.1),a.2.intersection(&b.2).copied().collect(),a.3.iter().filter(|(k,v)|b.3.get(k)==Some(v)).map(|(k,v)|(*k,*v)).collect(),hull(&a.4,&b.4),hull(&a.5,&b.5),hull(&a.6,&b.6),same(&a.7,&b.7))
    }
    fn read_local(&self,l:LocalId)->String {
        if self.initialized.contains(&l) {format!("l{}",l.0)}else{format!("({{if(!live{})fault(c);l{};}})",l.0,l.0)}
    }
    fn borrow(&mut self,e:&Expr)->Result<(String,bool),String> {if let ExprKind::Local(l)=e.kind {Ok((self.read_local(l),false))}else{Ok((self.expr(e)?,true))}}
    fn expr(&mut self,e:&Expr)->Result<String,String> {
        if let ExprKind::CallHost(id,args)=&e.kind {
            if let std::option::Option::Some(sig)=ffi::direct(&self.lower.hosts[id.0 as usize].operation) {
                return self.foreign(sig,args);
            }
        }
        use ExprKind::*;
        let skip=std::mem::take(&mut self.skip_check);
        let t=self.t(e).ok();
        Ok(match &e.kind {
            I64(n)=>if *n==i64::MIN {"INT64_MIN".into()}else{format!("INT64_C({n})")},F64(n)=>if n.is_nan(){"NAN".into()}else if n.is_infinite(){if *n<0.0{"(-INFINITY)".into()}else{"INFINITY".into()}}else{format!("{n:.17e}")},Bool(b)=>b.to_string(),
            Local(l)=>{
                let t=self.f.local_ty(*l);
                if std::env::var_os("PTL_AOT_NO_MOVES").is_none()&&self.movable.remove(l) {let v=self.fresh();format!("({{{} {v}={};l{}=({}){{0}};{v};}})",ty(t),self.read_local(*l),l.0,ty(t))}
                else if (self.lazy.contains(l)||self.acc_active.contains(l))&&!skip {let v=self.fresh();format!("({{double {v}={};dfinite(&float_overflow,{v},{v},{v});{v};}})",self.read_local(*l))}
                else{copy(t,&self.read_local(*l))}
            },
            Static(Ty::Handle(_),p)=>{let text=self.lower.constants.text(*p).ok_or("unknown static handle")?;format!("ptl_aot_string({},{})",quote(text),text.len())},
            Static(..)=>return Err("static tensor requires runtime fallback".into()),
            Unary(op,a)=>{let at=self.t(a)?;let math=self.float_deferred&&at==Ty::F64&&matches!(op,UnOp::Sqrt|UnOp::Floor|UnOp::Ceil|UnOp::Sin|UnOp::Cos|UnOp::Tan|UnOp::Ln|UnOp::Log2|UnOp::Log10);self.skip_check=(skip&&at==Ty::F64&&matches!(op,UnOp::Neg|UnOp::Abs))||math;let x=self.expr(a)?;let v=self.fresh();let r=match op {
                UnOp::Neg if at==Ty::I64=>self.integer("sub","0",&v),UnOp::Abs if at==Ty::I64=>format!("({v}<0?{}:{v})",self.integer("sub","0",&v)),UnOp::Neg=>format!("(-{v})"),UnOp::Abs=>format!("fabs({v})"),UnOp::Not=>format!("(!{v})"),UnOp::BitNot=>format!("(~{v})"),UnOp::IntToFloat=>format!("(double){v}"),UnOp::FloatToInt=>format!("to_int(c,{v})"),UnOp::Round=>format!("to_int(c,nearbyint({v}))"),
                _=>{let op=match op {UnOp::Sqrt=>"sqrt",UnOp::Floor=>"floor",UnOp::Ceil=>"ceil",UnOp::Sin=>"sin",UnOp::Cos=>"cos",UnOp::Tan=>"tan",UnOp::Exp=>"exp",UnOp::Ln=>"log",UnOp::Log2=>"log2",UnOp::Log10=>"log10",_=>unreachable!()};if math&&skip {format!("{op}({v})")}else{self.finite(&format!("{op}({v})"),&v,"0")}}
            };format!("({{ {} {v}={x}; {r}; }})",ty(at))},
            Binary(op,a,b)=>{if matches!(op,BinOp::And|BinOp::Or) {format!("({} {} {})",self.expr(a)?,if *op==BinOp::And{"&&"}else{"||"},self.expr(b)?)}else{
                if let std::option::Option::Some(code)=self.guarded_compare(op,a,b)? {return Ok(code);}
                let (at,bt)=(self.t(a)?,self.t(b)?);let chain=self.float_deferred&&at==Ty::F64&&bt==Ty::F64&&matches!(op,BinOp::Add|BinOp::Sub|BinOp::Mul|BinOp::Div);self.skip_check=chain;let x=self.expr(a)?;self.skip_check=chain&&*op!=BinOp::Div;let y=self.expr(b)?;let (v,w)=(self.fresh(),self.fresh());
                let safe=self.range_enabled&&ranges::expr(self,e).is_some();
                let nonnegative=ranges::expr(self,a).is_some_and(|r|r.0>=0)&&ranges::expr(self,b).is_some_and(|r|r.0>0);
                let r=if op.is_compare() {
                    let sign=match op {BinOp::Eq=>"==",BinOp::Ne=>"!=",BinOp::Lt=>"<",BinOp::Le=>"<=",BinOp::Gt=>">",BinOp::Ge=>">=",_=>unreachable!()};
                    if (at==Ty::I64 && bt==Ty::F64)||(at==Ty::F64 && bt==Ty::I64) {format!("({}ptl_aot_cmp({},{}) {sign} 0)",if at==Ty::F64{"-"}else{""},if at==Ty::I64{&v}else{&w},if at==Ty::I64{&w}else{&v})}
                    else if !at.is_scalar() {if !matches!(op,BinOp::Eq|BinOp::Ne) {return Err("compound ordering".into())} format!("{}eq_{}({v},{w})",if *op==BinOp::Ne{"!"}else{""},key(at))}else{format!("({v} {sign} {w})")}
                }else if at==Ty::I64 && bt==Ty::I64 {match op {
                    BinOp::Add|BinOp::Sub|BinOp::Mul=>{let op=match op {BinOp::Add=>"add",BinOp::Sub=>"sub",_=>"mul"};let checked=self.integer(op,&v,&w);if safe {format!("(bounded?({v}{}{w}):{checked})",match op {"add"=>"+","sub"=>"-",_=>"*"})}else{checked}},BinOp::Div=>format!("true_div(c,{v},{w})"),BinOp::FloorDiv|BinOp::Mod=>{let op=if *op==BinOp::FloorDiv{"idiv"}else{"imod"};if safe&&nonnegative {format!("(bounded?({v}{}{w}):{op}(c,{v},{w}))",if op=="idiv"{"/"}else{"%"})}else{format!("{op}(c,{v},{w})")}},BinOp::Pow=>format!("ipow(c,{v},{w})"),BinOp::Shl=>format!("shl(c,{v},{w})"),BinOp::Shr=>format!("shr(c,{v},{w})"),BinOp::BitAnd=>format!("({v}&{w})"),BinOp::BitOr=>format!("({v}|{w})"),BinOp::BitXor=>format!("({v}^{w})"),BinOp::Min=>format!("({w}<{v}?{w}:{v})"),BinOp::Max=>format!("({w}>{v}?{w}:{v})"),_=>return Err(format!("integer op {op:?}"))}
                }else{match op {
                    BinOp::Add|BinOp::Sub|BinOp::Mul=>{let plain=format!("{v}{}{w}",match op {BinOp::Add=>"+",BinOp::Sub=>"-",_=>"*"});if skip&&chain {plain}else{self.finite(&plain,&v,&w)}},BinOp::Div if self.float_deferred=>{if skip&&chain {format!("{v}/{w}")}else{self.finite(&format!("{v}/{w}"),&v,&w)}},BinOp::Div=>format!("fdiv(c,{v},{w})"),BinOp::FloorDiv=>format!("ffloor(c,{v},{w})"),BinOp::Mod=>format!("fmodulo(c,{v},{w})"),BinOp::Pow=>format!("({{double r=ptl_aot_pow(c->rt,{v},{w}); check(c); r;}})"),BinOp::Atan2=>self.finite(&format!("atan2({v},{w})"),&v,&w),BinOp::Hypot=>self.finite(&format!("ptl_aot_hypot({v},{w})"),&v,&w),BinOp::Min=>format!("({w}<{v}?{w}:{v})"),BinOp::Max=>format!("({w}>{v}?{w}:{v})"),_=>return Err(format!("float op {op:?}"))}}
                ;let result=self.fresh();format!("({{ {} {v}={x}; {} {w}={y}; {} {result}={r}; {} {} {result}; }})",ty(at),ty(bt),ty(t.ok_or("binary type")?),drop(at,&v),drop(bt,&w))
            }},
            Cond(c,a,b)=>format!("({}?{}:{})",self.expr(c)?,self.expr(a)?,self.expr(b)?),
            Call(id,args)=>{
                let f=self.m().func(*id).clone();let mut pre=String::new();let mut names=vec![];let mut cleanup=String::new();
                for (k,(e,l)) in args.iter().zip(&f.locals).enumerate() {
                    let v=self.fresh();
                    let x=if self.borrowed[id.0 as usize].contains(&LocalId(k as u32)) {
                        let (x,owned)=self.borrow(e)?;if owned {cleanup.push_str(&drop(l.ty,&v));}x
                    }else{self.expr(e)?};
                    write!(pre,"{} {v}={x};",ty(l.ty)).unwrap();names.push(v);
                }
                // A callee that may perform an import observes the caller's pending faults at its
                // effect barrier, so publish them. A call graph without imports cannot, and an
                // ordinary frame-local flag then costs nothing at the call.
                // The unguarded copy of a leaf-recursive function performs no effect, so its own calls need no barrier.
                if self.effectful[id.0 as usize]&&!(self.nodepth&&id.0 as usize==self.me) {
                    pre.push_str(&self.lazy_scan());
                    if self.deferred {pre.push_str("int_check(c,overflow);");}
                    pre.push_str(self.publish_float());
                }
                let proven=self.clones.get(id.0 as usize).copied().unwrap_or(false)&&self.range_enabled&&args.iter().zip(&f.locals[..f.n_params]).all(|(e,l)|match l.ty {
                    Ty::I64=>ranges::expr(self,e).is_some_and(|r|r.0>=0&&r.1<=1000000000),
                    Ty::List(_)=>self.local(e).and_then(|x|self.sizes.get(&x)).is_some_and(|r|r.1<=1000000000),
                    _=>true});
                let tail=format!("(c,depth+1{}{})",if names.is_empty(){""}else{","},names.join(","));
                let call=if self.nodepth&&id.0 as usize==self.me {format!("fn{}d(c{}{})",id.0,if names.is_empty(){""}else{","},names.join(","))}
                else if !self.nodepth && self.proven_trees.get(id.0 as usize).and_then(|p|p.as_ref()).is_some_and(|pt|{
                    self.elem_range_of(&args[pt.list_param]).is_some_and(|r|r.0>=-(1i128<<30)&&r.1<=(1i128<<30))
                }) {
                    let pt=self.proven_trees[id.0 as usize].as_ref().unwrap();
                    let lv=&names[pt.list_param];let iv=&names[pt.idx_param];
                    format!("((depth<=950&&{iv}>=0&&({lv})->len<=INT64_C(1000000000))?fn{}p((const int64_t*)(({lv})+1),({lv})->len,{iv}):fn{}{tail})",id.0,id.0)
                }
                else if proven {format!("(bounded?fn{}b{tail}:fn{}{tail})",id.0,id.0)}else{format!("fn{}{tail}",id.0)};
                let call=if self.ret_unchecked[id.0 as usize]&&!skip {format!("({{double rc={call};dfinite(&float_overflow,rc,rc,rc);rc;}})")}else{call};
                if cleanup.is_empty() {format!("({{{pre}{call};}})")}
                else if let std::option::Option::Some(t)=f.ret {let r=self.fresh();format!("({{{pre}{} {r}={call};{cleanup}{r};}})",ty(t))}
                else{format!("({{{pre}{call};{cleanup}(void)0;}})")}
            },
            CallHost(id,args)=>{let h=self.m().hosts[id.0 as usize].clone();let mut pre=String::new();let mut names=vec![];for(e,t)in args.iter().zip(&h.params){let v=self.fresh();write!(pre,"{} {v}={};",ty(*t),self.expr(e)?).unwrap();names.push(v);}let encoded=h.params.iter().zip(&names).map(|(t,v)|encode(*t,v)).collect::<Vec<_>>().join(",");let raw=self.fresh();pre.push_str(&self.lazy_scan());pre.push_str(&self.barrier());write!(pre,"uint64_t {raw}=ptl_aot_host(c->rt,{},(uint64_t[]){{{encoded}}}); check(c);",id.0).unwrap();for(t,v)in h.params.iter().zip(&names){pre.push_str(&drop(*t,v));}let r=h.ret.map_or("(void)0".into(),|t|decode(self.m(),t,&format!("(&{raw})"),&mut 0));format!("({{{pre}{r};}})")},
            Record(r,args)=>{let fs=self.m().record(*r).fields.clone();let mut pre=String::new();let mut vs=vec![];for(e,(_,t))in args.iter().zip(fs){let v=self.fresh();write!(pre,"{} {v}={};",ty(t),self.expr(e)?).unwrap();vs.push(v);}format!("({{{pre}(R{}){{{}}};}})",r.0,vs.join(","))},
            Field(a,n)=>{let at=self.t(a)?;let (x,owned)=self.borrow(a)?;let v=self.fresh();let r=self.fresh();format!("({{ {} {v}={x}; {} {r}={}; {} {r}; }})",ty(at),ty(t.ok_or("field type")?),copy(t.unwrap(),&format!("{v}.f{n}")),if owned{drop(at,&v)}else{String::new()})},
            NoneOf(t)=>format!("({}){{0}}",ty(*t)),Some(t,a)=>format!("({}){{true,{}}}",ty(*t),self.expr(a)?),
            IsNone(a)=>{let at=self.t(a)?;let v=self.fresh();format!("({{{} {v}={}; bool r=!{v}.present; {} r;}})",ty(at),self.expr(a)?,drop(at,&v))},
            Unwrap(a)=>{let at=self.t(a)?;let v=self.fresh();let r=self.fresh();format!("({{{} {v}={};if(!{v}.present)fault(c);{} {r}={};{} {r};}})",ty(at),self.expr(a)?,ty(t.unwrap()),copy(t.unwrap(),&format!("{v}.value")),drop(at,&v))},
            List(t,args)=>{let Ty::List(el)=t else{unreachable!()};let et=self.m().ty(*el);let v=self.fresh();let alloc=if et.is_scalar(){"new_scalar_list"}else{"new_list"};let mut pre=format!("{}List *{v}={alloc}(c,{},{});",self.barrier(),el.0,args.len());for(k,e)in args.iter().enumerate(){write!(pre,"(({}*)({v}+1))[{k}]={};",ty(et),self.expr(e)?).unwrap();}format!("({{{pre}{v};}})")},
            ListRepeat(t,a,n)=>{
                let Ty::List(el)=t else{unreachable!()};let et=self.m().ty(*el);
                let region=self.region_candidate&&et.is_scalar()&&std::env::var_os("PTL_AOT_NO_REGION").is_none();
                let(v,k,p)=(self.fresh(),self.fresh(),self.fresh());
                let alloc=if et.is_scalar(){"new_scalar_list"}else{"new_list"};
                let prefix=if region {
                    let(r,rv,rl,rd)=(self.fresh(),self.fresh(),self.fresh(),self.fresh());
                    self.regions.push((r.clone(),*t,rv.clone(),et));
                    format!("int64_t {rl}={k}>0?{k}:0;if(!{r}||{r}->len!={rl}||memcmp(&{rv},&{v},sizeof({v}))!=0){{{}{r}={alloc}(c,{},{k});{} *restrict {rd}=({}*)({r}+1);for(int64_t j=0;j<{rl};j++){rd}[j]={v};{rv}={v};}}List *{p}={};",drop(*t,&r),el.0,ty(et),ty(et),copy(*t,&r))
                }else if et.is_scalar() {
                    let(rl,rd)=(self.fresh(),self.fresh());
                    format!("List *{p}={alloc}(c,{},{k});int64_t {rl}={p}->len;{} *restrict {rd}=({}*)({p}+1);for(int64_t j=0;j<{rl};j++){rd}[j]={v};",el.0,ty(et),ty(et))
                }else{format!("List *{p}=new_list(c,{},{k});for(int64_t j=0;j<{p}->len;j++)(({}*)({p}+1))[j]={};",el.0,ty(et),copy(et,&v))};
                format!("({{{} {v}={};int64_t {k}={};{}{prefix}{}{p};}})",ty(et),self.expr(a)?,self.expr(n)?,self.barrier(),drop(et,&v))
            },
            Len(a) if self.array_of(a).is_some() =>{let(l,n)=self.array_of(a).unwrap();format!("({{{}INT64_C({n});}})",self.array_live(l))},
            Index(a,b) if self.array_of(a).is_some() =>{
                let(l,n)=self.array_of(a).unwrap();let(k,r)=(self.fresh(),self.fresh());
                let range=ranges::expr(self,b);let kx=self.expr(b)?;let idx=self.array_idx(&k,range,n);
                format!("({{int64_t {k}={kx};{}{} {r}=a{}[{idx}];{}{r};}})",self.array_live(l),ty(self.array_elem(l)),l.0,if self.lazy_arrays.contains(&l)&&!skip {format!("dfinite(&float_overflow,{r},{r},{r});")}else{String::new()})
            },
            Len(a)=>{let(x,own)=self.borrow(a)?;let p=self.fresh();format!("({{List *{p}={x};int64_t n={p}->len;{} n;}})",if own{drop(self.t(a)?,&p)}else{String::new()})},
            Index(a,b)=>{let Ty::List(el)=self.t(a)? else{return Err("nonlist index".into())};let et=self.m().ty(el);let(x,own)=self.borrow(a)?;let(p,k,r)=(self.fresh(),self.fresh(),self.fresh());let pair=self.local(a).zip(self.local(b));let proven=pair.is_some_and(|(x,y)|self.proofs.contains(&(x,y,true)));let below=!proven&&self.range_enabled&&pair.is_some_and(|(x,y)|self.proofs.contains(&(x,y,false)))&&ranges::expr(self,b).is_some_and(|r|r.0>=0);let small=self.range_enabled&&self.local(a).and_then(|l|self.sizes.get(&l)).zip(ranges::expr(self,b)).is_some_and(|(n,i)|i.0>=0&&i.1<n.0);
                let idx=if proven{k.clone()}else if small||below{format!("(bounded?{k}:index_at(c,{k},{p}->len))")}else if self.range_enabled&&ranges::expr(self,b).is_some_and(|r|r.0>=0){format!("(bounded?index_positive(c,{k},{p}->len):index_at(c,{k},{p}->len))")}else{format!("index_at(c,{k},{p}->len)")};format!("({{List *{p}={x};int64_t {k}={};{} *restrict data=({}*)({p}+1);{} {r}={};{} {r};}})",self.expr(b)?,ty(et),ty(et),ty(et),copy(et,&format!("data[{idx}]")),if own{drop(Ty::List(el),&p)}else{String::new()})},
            TensorDim(a,b)=>{let(p,k)=(self.fresh(),self.fresh());format!("({{Tensor *{p}={};int64_t {k}=index_at(c,{}, {p}->rank);int64_t r={p}->shape[{k}];ptl_aot_tensor_drop({p});r;}})",self.expr(a)?,self.expr(b)?)},
            TensorGet(a,indices)=>{let Ty::Tensor(dtype,_) = self.t(a)? else{unreachable!()};let p=self.fresh();let mut pre=format!("Tensor *{p}={};int64_t off=0;",self.expr(a)?);for(j,e)in indices.iter().enumerate(){write!(pre,"off+=index_at(c,{}, {p}->shape[{j}])*{p}->strides[{j}];",self.expr(e)?).unwrap();}let et=match dtype{DType::F32=>"float",DType::F64=>"double",DType::I32=>"int32_t",DType::I64=>"int64_t",DType::Bool=>"bool"};format!("({{{pre}{} *restrict data=({et}*){p}->data;{} r=data[off];ptl_aot_tensor_drop({p});r;}})",et,ty(t.unwrap()))},
        })
    }
    fn cleanup(&self)->String {let mut out=self.regions.iter().map(|(v,t,_,_)|drop(*t,v)).collect::<String>();out.extend(self.f.locals.iter().enumerate().filter(|(k,_)|!self.borrowed_here.contains(&LocalId(*k as u32))).map(|(k,l)|drop(l.ty,&format!("l{k}"))));out}
    fn place(&mut self,p:&Place,grow:bool,unique_target:bool)->Result<(String,Ty,String),String> {
        let mut v=format!("l{}",p.local.0);let mut t=self.f.local_ty(p.local);let mut pre=if (!p.path.is_empty()||unique_target)&&!self.initialized.contains(&p.local){format!("if(!live{})fault(c);",p.local.0)}else{String::new()};
        for (pi,el) in p.path.iter().enumerate() {match el {
            PlaceElem::Field(n)=>{let Ty::Rec(r)=t else{return Err("field place".into())};t=self.m().record(r).fields[*n as usize].1;v=format!("{v}.f{n}");},
            PlaceElem::Index(e)=>{let Ty::List(el)=t else{return Err("index place".into())};let k=self.fresh();
                let root=self.root(p.local);
                let proven_write=pi==0 && self.local(e).is_some_and(|idx|{
                    self.proofs.contains(&(root,idx,true))
                        || self.list_same_len.get(&root).is_some_and(|u|self.proofs.contains(&(*u,idx,true)))
                });
                let small=self.range_enabled&&self.sizes.get(&root).zip(ranges::expr(self,e)).is_some_and(|(n,i)|i.0>=0&&i.1<n.0);
                let x=self.expr(e)?;
                let idx=if proven_write{x}else if small{format!("(bounded?{x}:index_at(c,{x},({v})->len))")}else{format!("index_at(c,{x},({v})->len)")};
                if pi==0 && self.unique_locals.contains(&p.local) {
                    write!(pre,"int64_t {k}={idx};").unwrap();
                }else{
                    write!(pre,"int64_t {k}={idx};if(({v})->rc!=1){{{}}}{v}=unique(c,{v},false);",self.barrier()).unwrap();
                }
                t=self.m().ty(el);v=format!("(({}*)({v}+1))[{k}]",ty(t));},
        }}
        if unique_target && matches!(t,Ty::List(_)) {write!(pre,"if(({v})->rc!=1{} ){{{}}}{v}=unique(c,{v},{});",if grow{format!("||({v})->len==({v})->cap")}else{String::new()},self.barrier(),grow).unwrap();}
        Ok((v,t,pre))
    }
    fn block(&mut self,ss:&[Stmt])->Result<String,String> {
        let all = local_accesses(self.f);
        let mut reads = vec![0; self.f.locals.len()];
        let mut last = HashMap::new();
        let mut defs = HashMap::new();
        for (n,s) in ss.iter().enumerate() {
            if let StmtKind::Set(l,_) = s.kind { defs.insert(l,n); }
            stmt_locals(s,&mut |l,write| if !write { reads[l.0 as usize]+=1; last.insert(l,n); });
        }
        let mut dead = vec![vec![];ss.len()];
        for (l,definition) in defs {
            let k=l.0 as usize;
            if self.m().has_rc(self.f.local_ty(l)) && !self.owners.contains(&l) && all[k]==(reads[k],1) {
                dead[*last.get(&l).unwrap_or(&definition)].push(l);
            }
        }
        let mut out=String::new();
        for (statement,s) in ss.iter().enumerate() {
            let nested=matches!(s.kind,StmtKind::If(..)|StmtKind::While(..)|StmtKind::ForRange{..});
            self.movable.clear();
            if !nested {for l in &dead[statement] {
                let mut uses=0;stmt_locals(s,&mut |k,write|if k==*l&&!write {uses+=1;});
                if uses==1&&l.0 as usize>=self.f.n_params&&!self.borrowed_here.contains(l) {self.movable.insert(*l);}
            }}
            use StmtKind::*; match &s.kind {
            Set(l,e) if self.arrays.contains_key(l) =>{
                let n=self.arrays[l];let et=self.array_elem(*l);let mut code=String::new();
                match &e.kind {
                    ExprKind::List(_,args)=>{let mut vs=vec![];for a in args{let v=self.fresh();write!(code,"{} {v}={};",ty(et),self.expr(a)?).unwrap();vs.push(v);}for(k,v)in vs.iter().enumerate(){write!(code,"a{}[{k}]={v};",l.0).unwrap();}},
                    ExprKind::ListRepeat(_,a,_)=>{let v=self.fresh();write!(code,"{} {v}={};for(int64_t j=0;j<{n};j++)a{}[j]={v};",ty(et),self.expr(a)?,l.0).unwrap();},
                    _=>return Err("array initializer".into()),
                }
                writeln!(out,"{{{code}live{}=true;}}",l.0).unwrap();
                self.initialized.insert(*l);self.invalidate(*l);self.sizes.insert(*l,ranges::Range(n as i128,n as i128));self.proofs.retain(|(_,i,_)|*i!=*l);
            },
            Assign(p,e) if self.arrays.contains_key(&p.local) =>{
                let n=self.arrays[&p.local];let et=self.array_elem(p.local);let PlaceElem::Index(ie)=&p.path[0] else{unreachable!()};
                let(v,k)=(self.fresh(),self.fresh());self.skip_check=self.lazy_arrays.contains(&p.local);let x=self.expr(e)?;let range=ranges::expr(self,ie);let kx=self.expr(ie)?;let idx=self.array_idx(&k,range,n);
                writeln!(out,"{{{} {v}={x};int64_t {k}={kx};{}a{}[{idx}]={v};}}",ty(et),self.array_live(p.local),p.local.0).unwrap();
                self.initialized.insert(p.local);self.invalidate(p.local);
            },
            Set(l,e)=>{let range=ranges::expr(self,e);let size=match &e.kind {
                ExprKind::List(_,args)=>Some(ranges::Range(args.len() as i128,args.len() as i128)),
                ExprKind::ListRepeat(_,_,n)=>ranges::expr(self,n).map(|r|ranges::Range(r.0.max(0),r.1.max(0))),
                ExprKind::Local(r)=>self.local(e).and_then(|root|self.sizes.get(&root).copied()).or_else(||self.sizes.get(r).copied()),_=>None};
                let elem_range=self.elem_range_of(e);
                let same_len=match &e.kind {
                    ExprKind::ListRepeat(_,_,n)=>match &n.kind {
                        ExprKind::Len(a)=>self.local(a),
                        ExprKind::Local(nl)=>self.lengths.get(nl).copied(),
                        _=>None,
                    },
                    ExprKind::Local(r)=>self.local(e).and_then(|root|self.list_same_len.get(&root).copied()).or_else(||self.list_same_len.get(r).copied()),
                    _=>None,
                };
                let constant=self.constant(e);let t=self.f.local_ty(*l);let v=self.fresh();self.region_candidate=self.loop_depth>0&&all[l.0 as usize].1==1&&!self.mutated_lists.contains(l);let x=if self.borrowed_here.contains(l){if let ExprKind::Local(r)=e.kind {self.read_local(r)}else{unreachable!()}}else{self.skip_check=self.lazy.contains(l)||(self.acc_active.contains(l)&&self.absorbs_here(e,*l));self.expr(e)?};self.region_candidate=false;writeln!(out,"{{{} {v}={};{} l{}={v};live{}=true;}}",ty(t),x,if self.borrowed_here.contains(l){String::new()}else{drop(t,&format!("l{}",l.0))},l.0,l.0).unwrap();self.initialized.insert(*l);self.invalidate(*l);if self.lazy.contains(l)||(self.access[l.0 as usize].1==1&&matches!(e.kind,ExprKind::F64(v) if v.is_finite())) {self.defs.insert(*l,e.clone());}if let Some(r)=range {self.ranges.insert(*l,r);}self.sizes.remove(l);if let Some(r)=size {self.sizes.insert(*l,r);}if let Some(r)=elem_range {self.elem_ranges.insert(*l,r);}if let Some(u)=same_len {self.list_same_len.insert(*l,u);}if let Some(n)=constant{self.ints.insert(*l,n);}if let ExprKind::Local(r)=e.kind {let root=self.root(r);self.aliases.insert(*l,root);}if let ExprKind::Len(a)=&e.kind {if let Some(r)=self.local(a){self.lengths.insert(*l,r);}}self.proofs.retain(|(_,i,_)|*i!=*l);},
            Assign(p,e)=>{let range=ranges::expr(self,e);let t=verify::place_type(self.m(),self.f,p);let v=self.fresh();self.skip_check=p.path.is_empty()&&self.acc_active.contains(&p.local)&&self.absorbs_here(e,p.local);let x=self.expr(e)?;let(dest,_,pre)=self.place(p,false,false)?;writeln!(out,"{{{} {v}={x};{pre} {} {dest}={v};}}",ty(t),drop(t,&dest)).unwrap();if p.path.is_empty(){writeln!(out,"live{}=true;",p.local.0).unwrap();}self.initialized.insert(p.local);if p.path.is_empty(){self.invalidate(p.local);self.sizes.remove(&p.local);if let Some(r)=range{self.ranges.insert(p.local,r);}}else{self.elem_ranges.remove(&p.local);self.elem_ranges.remove(&self.root(p.local));}},
            Push(p,e)=>{let x=self.expr(e)?;let(dest,t,pre)=self.place(p,true,true)?;let Ty::List(el)=t else{return Err("push target".into())};let et=self.m().ty(el);let v=self.fresh();writeln!(out,"{{{} {v}={x};{pre} {} *restrict data=({}*)({dest}+1); data[({dest})->len++]={v};}}",ty(et),ty(et),ty(et)).unwrap();self.invalidate(p.local);self.sizes.remove(&p.local);},
            Pop(p,d)=>{let(dest,t,pre)=self.place(p,false,true)?;let Ty::List(el)=t else{return Err("pop target".into())};let et=self.m().ty(el);let v=self.fresh();write!(out,"{{{pre}if(({dest})->len==0)fault(c);{} {v}=(({}*)({dest}+1))[--({dest})->len];",ty(et),ty(et)).unwrap();if let Some(l)=d {write!(out,"{} l{}={v};live{}=true;",drop(et,&format!("l{}",l.0)),l.0,l.0).unwrap();self.initialized.insert(*l);self.invalidate(*l);}else{out.push_str(&drop(et,&v));}out.push_str("}\n");self.invalidate(p.local);self.sizes.remove(&p.local);},
            Expr(e)=>{let x=self.expr(e)?;if let Some(t)=verify::type_of(self.m(),self.f,e){writeln!(out,"{{{} discarded={x};{}}}",ty(t),drop(t,"discarded")).unwrap();}else{writeln!(out,"{x};").unwrap();}},
            If(e,a,b)=>{
                let cond=self.expr(e)?;
                let pre=self.facts();let before=self.initialized.clone();
                let yes=self.block(a)?;
                let after_yes=self.initialized.clone();let st_yes=self.facts();
                self.initialized=before.clone();self.set_facts(pre.clone());
                let no=self.block(b)?;
                let st_no=self.facts();
                let leaves=|ss:&[Stmt]|matches!(ss.last().map(|s|&s.kind),Some(StmtKind::Return(_)|StmtKind::Break|StmtKind::Continue));
                match(leaves(a),leaves(b)) {
                    // Both branches leave: nothing falls through, keep the entry state.
                    (true,true)=>{self.set_facts(pre);self.initialized=before;},
                    // A guard whose taken branch always leaves (`if i >= len(xs): return`) makes the
                    // fall-through state the state of the other branch, plus the negated condition.
                    (true,false)=>{if b.is_empty() {let facts=self.negated_facts(e);self.proofs.extend(facts);}},
                    (false,true)=>{self.set_facts(st_yes);self.initialized=after_yes;},
                    (false,false)=>{self.initialized.retain(|l|after_yes.contains(l));let joined=Self::join(st_yes,st_no);self.set_facts(joined);},
                }
                writeln!(out,"if({cond}){{{yes}}}else{{{no}}}").unwrap();},
            While(e,b)=>{let bound=loops::short(self,e,b);let short=bound.is_some();let before=self.initialized.clone();self.invalidate_loop(b);let range_exit=self.ranges.clone();let size_exit=self.sizes.clone();if let Some((k,initial,limit))=bound {self.ranges.insert(k,ranges::Range(initial as i128,limit as i128));}self.proofs.clear();let accs:Vec<LocalId>=if self.float_deferred&&self.float_local{lazy::accumulators(self.f,b,self.effectful,&before).into_iter().filter(|l|!self.acc_active.contains(l)).collect()}else{vec![]};for l in &accs{self.acc_active.insert(*l);}let cond=self.expr(e)?;self.loop_depth+=1;let body=self.block(b);self.loop_depth-=1;for l in &accs{self.acc_active.remove(l);}let body=body?;let exit_checks:String=accs.iter().map(|l|format!("dfinite(&float_overflow,l{0},l{0},l{0});",l.0)).collect();let n=self.fresh();let outer=self.loop_depth==0;let poll_barrier=self.barrier();let exit_barrier=if outer{poll_barrier.clone()}else{String::new()};if short {writeln!(out,"while({cond}){{{body}}}{exit_checks}{exit_barrier}").unwrap();}else{writeln!(out,"{{unsigned {n}=0;while({cond}){{if(++{n}==1024){{{poll_barrier}{n}=0;}}{body}}}{exit_checks}{exit_barrier}}}").unwrap();}self.initialized=before;self.ranges=range_exit;self.sizes=size_exit;self.aliases.clear();self.lengths.clear();self.ints.clear();},
            ForRange{var,start,end,step,body}=>{let before=self.initialized.clone();let(a,b)=(self.expr(start)?,self.expr(end)?);let unit_step=step.as_ref().map_or(true,|e|self.constant(e)==Some(1));let step=step.as_ref().map(|e|self.expr(e)).transpose()?.unwrap_or("INT64_C(1)".into());let n=self.next;self.next+=1;
                let root=if let ExprKind::Len(e)=&end.kind{self.local(e)}else if let ExprKind::Local(l)=end.kind{self.lengths.get(&l).copied()}else{None};
                let zero_start=self.constant(start)==Some(0);
                let lo_const=self.constant(start);
                let hi_const=self.constant(end);
                let index_range=ranges::expr(self,start).zip(ranges::expr(self,end)).map(|(start,end)|ranges::Range(start.0,end.1-1));
                let invariants=ranges::mod_invariants(self,body);
                // Short constant-trip loops are fully unrolled so that small arrays become registers.
                let trip=ranges::expr(self,start).zip(ranges::expr(self,end)).map(|(s,e)|e.1-s.0).filter(|t|*t>=1).and_then(|t|i64::try_from(t).ok());
                let reduction=if zero_start&&unit_step&&std::env::var_os("PTL_AOT_NO_AFFINE").is_none(){affine::reduction(self.m(),self.f,*var,body,&self.ints)}else{None};
                let mod_batch=if reduction.is_none()&&unit_step{modreduce::analyze(self,*var,body,&all)}else{None};
                let same_len_exit=self.list_same_len.clone();
                self.invalidate_loop(body);self.invalidate(*var);let range_exit=self.ranges.clone();let size_exit=self.sizes.clone();if unit_step {if let Some(r)=index_range {if r.0<=r.1{self.ranges.insert(*var,r);}}}self.ranges.extend(invariants);
                if zero_start && unit_step {if let Some(root)=root {if !writes(body,self.root(*var),root,&self.aliases,self.f){self.proofs.insert((root,self.root(*var),true));}}}
                let ss_body=body;self.initialized.insert(*var);let accs:Vec<LocalId>=if self.float_deferred&&self.float_local{lazy::accumulators(self.f,body,self.effectful,&before).into_iter().filter(|l|!self.acc_active.contains(l)).collect()}else{vec![]};for l in &accs{self.acc_active.insert(*l);}self.loop_depth+=1;let body=self.block(body);self.loop_depth-=1;for l in &accs{self.acc_active.remove(l);}let exit_checks:String=accs.iter().map(|l|format!("dfinite(&float_overflow,l{0},l{0},l{0});",l.0)).collect();let mut body=body?;let outer=self.loop_depth==0;let barrier=if outer{self.barrier()}else{String::new()};
                // Poll sticky faults once per iteration of an outer loop with nested loops. This also keeps GCC from sinking every deferred check to the loop exit, which would extend every checked value's live range across the whole unrolled body.
                if outer&&contains_loop(&ss_body)&&(self.deferred||self.float_local) {let flags=[if self.deferred{Some("overflow")}else{None},if self.float_local{Some("float_overflow")}else{None}].into_iter().flatten().collect::<Vec<_>>().join("|");body.push_str(&format!("if(__builtin_expect({flags},0))fault(c);"));}
                let mut loop_code=format!("bool done{n}=false;for(int64_t counter{n}=lo{n};!done{n}&&(step{n}>0?counter{n}<hi{n}:counter{n}>hi{n});done{n}=__builtin_add_overflow(counter{n},step{n},&counter{n})){{l{}=counter{n};live{}=true;{body}}}",var.0,var.0);
                // An exclusive i64 upper bound makes +1 induction overflow impossible.
                if unit_step {let hint=if trip.is_some_and(|t|(1..=16).contains(&t)) {format!("_Pragma(\"GCC unroll {}\") ",trip.unwrap())}else{String::new()};loop_code=format!("{hint}for(int64_t counter{n}=lo{n};counter{n}<hi{n};++counter{n}){{l{}=counter{n};live{}=true;{body}}}",var.0,var.0);}
                if let Some(r)=reduction {
                    let wide=|a:i128,b:i128|format!("((__int128){}*last{n}+(__int128){})",integer_literal(a),integer_literal(b));
                    let mut guards=r.bounds.iter().map(|(a,b)| {let x=wide(*a,*b);format!("({x}>=INT64_MIN&&{x}<=INT64_MAX)")}).collect::<Vec<_>>();
                    let delta=wide(r.a,r.b);
                    guards.push(format!("({delta}>=INT64_MIN&&{delta}<=INT64_MAX)"));
                    if let Some(modulus)=r.modulus {
                        guards.push(format!("((__int128)INT64_C({})+{delta}<=INT64_MAX)",modulus-1));
                        let mu=format!("(unsigned __int128)INT64_C({modulus})");
                        loop_code=format!(
                            "if(hi{n}>0){{int64_t last{n}=hi{n}-1;if({}){{\
                                unsigned __int128 k{n}=(unsigned __int128)last{n};\
                                unsigned __int128 k0_{n}=(k{n}&1)?k{n}:(k{n}>>1);\
                                unsigned __int128 k1_{n}=(k{n}&1)?((k{n}-1)>>1):(k{n}-1);\
                                unsigned __int128 tri{n}=((k0_{n}%{mu})*(k1_{n}%{mu}))%{mu};\
                                unsigned __int128 am{n}=((unsigned __int128){})%{mu};\
                                unsigned __int128 bm{n}=((unsigned __int128){})%{mu};\
                                unsigned __int128 sm{n}=(tri{n}*am{n}+(k{n}%{mu})*bm{n})%{mu};\
                                l{}=(int64_t)(((unsigned __int128){}+sm{n})%{mu});\
                                l{}=last{n};live{}=true;{body}\
                            }}else{{{loop_code}}}}}",
                            guards.join("&&"),integer_literal(r.a),integer_literal(r.b),r.local.0,integer_literal(r.initial as i128),var.0,var.0
                        );
                    }else{
                        guards.push(format!("((__int128){}+(__int128)hi{n}*({delta}<{}?{delta}:{})>=INT64_MIN)",integer_literal(r.initial as i128),integer_literal(r.b),integer_literal(r.b)));
                        guards.push(format!("((__int128){}+(__int128)hi{n}*({delta}>{}?{delta}:{})<=INT64_MAX)",integer_literal(r.initial as i128),integer_literal(r.b),integer_literal(r.b)));
                        let formula=format!("(((__int128){}*last{n})*hi{n}/2+(__int128){}*hi{n})",integer_literal(r.a),integer_literal(r.b));
                        loop_code=format!("if(hi{n}>0){{int64_t last{n}=hi{n}-1;if({}){{l{}=(int64_t)((__int128){}+{formula}-{delta});l{}=last{n};live{}=true;{body}}}else{{{loop_code}}}}}",guards.join("&&"),r.local.0,integer_literal(r.initial as i128),var.0,var.0);
                    }
                } else if let Some(mb)=mod_batch {
                    if let Some(batched)=modreduce::emit_code(self,&mb,*var,n,&body,&loop_code) {
                        loop_code=batched;
                    }
                } else if unit_step {
                    if let Some(vec_code)=simd::try_lockstep_while(self,*var,n,ss_body,&body,&loop_code) {
                        loop_code=vec_code;
                    } else if let Some(vec_code)=simd::try_float_reduction(self,*var,n,zero_start,ss_body,&body,&loop_code) {
                        loop_code=vec_code;
                    } else if let (Some(i_lo),Some(i_hi))=(lo_const,hi_const) {
                        if let Some(vec_code)=simd::try_pair_loop(self,*var,i_lo,i_hi,n,ss_body,&loop_code) {
                            loop_code=vec_code;
                        }
                    }
                }
                writeln!(out,"{{int64_t lo{n}={a},hi{n}={b},step{n}={step};if(!step{n})fault(c);{loop_code}{exit_checks}{barrier}}}").unwrap();self.initialized=before;self.ranges=range_exit;self.sizes=size_exit;self.list_same_len=same_len_exit;self.proofs.clear();self.aliases.clear();self.lengths.clear();self.ints.clear();},
            Return(e)=>{if let Some(e)=e{let t=self.t(e)?;let v=self.fresh();self.skip_check=self.ret_unchecked[self.me];writeln!(out,"{{{} {v}={};{}return {v};}}",ty(t),self.expr(e)?,format!("{}{}{}",if self.deferred{"int_check(c,overflow);"}else{""},self.exit_float(),self.cleanup())).unwrap();}else{writeln!(out,"{}return;",format!("{}{}{}",if self.deferred{"int_check(c,overflow);"}else{""},self.exit_float(),self.cleanup())).unwrap();}},
            Break=>out.push_str("break;\n"),Continue=>out.push_str("continue;\n"),
        }
        if !matches!(s.kind,Return(_)|Break|Continue) {
            for l in &dead[statement] { if self.borrowed_here.contains(l){continue;}let t=self.f.local_ty(*l); writeln!(out,"{} l{}=({}){{0}};",drop(t,&format!("l{}",l.0)),l.0,ty(t)).unwrap(); }
        }
        }Ok(out)
    }
}

fn writes(body:&[Stmt],index:LocalId,list:LocalId,aliases:&HashMap<LocalId,LocalId>,f:&Function)->bool {
    let accesses=local_accesses(f);
    fn gather(body:&[Stmt], f:&Function, edges:&mut Vec<(LocalId,LocalId)>) {
        for s in body {match &s.kind {StmtKind::Set(a,Expr{kind:ExprKind::Local(b),..}) if matches!(f.local_ty(*a),Ty::List(_))=>edges.push((*a,*b)),StmtKind::If(_,a,b)=>{gather(a,f,edges);gather(b,f,edges)},StmtKind::While(_,b)|StmtKind::ForRange{body:b,..}=>gather(b,f,edges),_=>()}}
    }
    let mut edges=aliases.iter().map(|(a,b)|(*a,*b)).collect::<Vec<_>>();gather(body,f,&mut edges);
    let mut lists=HashSet::from([list]);loop {let old=lists.len();for(a,b)in &edges {if lists.contains(a)||lists.contains(b){lists.insert(*a);lists.insert(*b);}}if old==lists.len(){break}}
    let copies=edges.iter().filter_map(|(a,_)|(*a!=list&&!aliases.contains_key(a)&&accesses[a.0 as usize].1==1).then_some(*a)).collect::<HashSet<_>>();
    fn modified(body:&[Stmt],index:LocalId,lists:&HashSet<LocalId>,copies:&HashSet<LocalId>)->bool {
        body.iter().any(|s|match &s.kind {StmtKind::Set(l,_)=>*l==index||(lists.contains(l)&&!copies.contains(l)),StmtKind::Assign(p,_)|StmtKind::Push(p,_)=>p.local==index||lists.contains(&p.local),StmtKind::Pop(p,d)=>p.local==index||lists.contains(&p.local)||*d==Some(index),StmtKind::If(_,a,b)=>modified(a,index,lists,copies)||modified(b,index,lists,copies),StmtKind::While(_,b)=>modified(b,index,lists,copies),StmtKind::ForRange{var,body,..}=>*var==index||modified(body,index,lists,copies),_=>false})
    }
    modified(body,index,&lists,&copies)
}

/// Hosts whose results cannot contain a float or tensor cannot introduce NaN/Inf
/// into the native graph, so their presence does not force immediate float checks.
/// Float arguments are fine: the native side has already checked or deferred them.
fn may_yield_float(m:&Module,t:Ty)->bool {
    match t {
        Ty::F64|Ty::Tensor(..)=>true,
        Ty::Rec(r)=>m.record(r).fields.iter().any(|(_,t)|may_yield_float(m,*t)),
        Ty::Opt(r)|Ty::List(r)=>may_yield_float(m,m.ty(r)),
        _=>false,
    }
}
fn contains_loop(ss:&[Stmt])->bool {
    ss.iter().any(|s|match &s.kind {
        StmtKind::ForRange{..}|StmtKind::While(..)=>true,
        StmtKind::If(_,a,b)=>contains_loop(a)||contains_loop(b),
        _=>false,
    })
}
// Pointer-recursive record graphs are outside this C representation. They still run in the VM.
fn recursive_types(m:&Module)->bool {
    fn visit(m:&Module,t:Ty,active:&mut HashSet<Ty>,done:&mut HashSet<Ty>)->bool {
        if done.contains(&t){return false;}
        if !active.insert(t){return true;}
        let cyclic=match t {
            Ty::Rec(r)=>m.record(r).fields.iter().any(|(_,t)|visit(m,*t,active,done)),
            Ty::List(r)|Ty::Opt(r)=>visit(m,m.ty(r),active,done),
            _=>false,
        };
        active.remove(&t);done.insert(t);cyclic
    }
    let(mut active,mut done)=(HashSet::new(),HashSet::new());
    m.records.iter().enumerate().any(|(r,_)|visit(m,Ty::Rec(RecId(r as u32)),&mut active,&mut done))
}
pub struct Emitted {pub code:String,pub native:Vec<String>,pub fallback:Vec<String>}
pub(super) fn check_for_aot(source:&str,file:&str,dialect:Option<crate::py_dialect::Dialect>)->Result<(crate::yukon::TypedProgram,String),Diag> {
    let d=dialect.unwrap_or_else(||crate::py_dialect::Dialect::for_path(file));
    if d==crate::py_dialect::Dialect::Python {
        let opts=crate::yukon::SandboxCheckOpts { canonical:true, python:true, capture_after_line:None, skip_warnings:false };
        let mut loader=|p:&std::path::Path| std::fs::read_to_string(p).map_err(|e|e.to_string());
        let mut check=|text:&str| crate::yukon::check_typed_sandbox(text,file,opts,&mut loader).0;
        let (lowering,checked)=crate::py_dialect::lower_checked(source,file,0,&mut check)
            .map_err(|ds|ds.into_iter().next().unwrap_or_else(||Diag::new("E001","Python lowering failed")))?;
        if let Some(d)=lowering.python_diags(&checked.diags,0).into_iter().find(|d|d.is_error()) { return Err(d); }
        Ok((checked,lowering.text))
    } else {
        let checked=crate::yukon::check_typed_program(source,file);
        if let Some(d)=checked.diags.iter().find(|d|d.is_error()) { return Err(d.clone()); }
        Ok((checked,source.to_string()))
    }
}
pub fn emit(source:&str,file:&str)->Result<Emitted,Diag> {
    emit_with_dialect(source,file,None)
}
pub fn emit_with_dialect(source:&str,file:&str,dialect:Option<crate::py_dialect::Dialect>)->Result<Emitted,Diag> {
    let (checked,canonical)=check_for_aot(source,file,dialect)?;
    let (_,lower)=aot::prepare(&checked.hir,&canonical,file)?;
    emit_lowered(&lower,&canonical,file)
}
fn emit_lowered(lower:&Lowered,source:&str,file:&str)->Result<Emitted,Diag> {
    let m=&lower.module;let norm:Vec<Function>=m.funcs.iter().map(normalize::function).collect();let mut out=include_str!("c_runtime.h").to_string();
    out.push_str(&ffi::prototypes(lower));
    let deferred=std::env::var_os("PTL_AOT_IMMEDIATE").is_none();
    // Closed fully-native scalar graphs cannot legitimately create NaN/Inf unless
    // an input is nonfinite. Unknown imports and explicit nonfinite literals stay strict.
    let mut float_deferred=deferred&&lower.fallback.is_empty()&&m.funcs.iter().any(|f|f.name=="$p5_module")
        &&lower.hosts.iter().zip(&m.hosts).all(|(h,i)|h.tensor.is_none()&&!i.ret.iter().any(|t|may_yield_float(m,*t)));
    for f in &m.funcs {
        let mut body=f.body.clone();crate::jit::walk::visit_block(&mut body,&mut |e| {
        if matches!(e.kind,ExprKind::F64(v) if !v.is_finite()) {float_deferred=false;}
    });}

    if recursive_types(m) {
        writeln!(out,"static int dispatch(void*rt,uint32_t id,const uint64_t *restrict args,uint64_t *restrict result,uint32_t depth){{return 2;}}\nint main(void){{return ptl_aot_run({}, {}, {}, dispatch, NULL, 0, 0);}}",quote(source),source.len(),quote(file)).unwrap();
        return Ok(Emitted{code:out,native:vec![],fallback:vec!["<program>: recursive record graph requires VM fallback".into()]});
    }
    let mut types=Vec::new();fn add(m:&Module,t:Ty,ts:&mut Vec<Ty>){if ts.contains(&t){return}match t{Ty::Rec(r)=>for(_,f)in &m.record(r).fields{add(m,*f,ts)},Ty::Opt(r)|Ty::List(r)=>add(m,m.ty(r),ts),_=>()}ts.push(t);}
    for t in [Ty::I64,Ty::F64,Ty::Bool] {add(m,t,&mut types);}
    for t in &m.types {add(m,*t,&mut types);}
    for (r,_) in m.records.iter().enumerate() {add(m,Ty::Rec(RecId(r as u32)),&mut types);}
    for h in &m.hosts {for t in &h.params {add(m,*t,&mut types);}if let Some(t)=h.ret{add(m,t,&mut types);}}
    for f in &m.funcs{for l in &f.locals{add(m,l.ty,&mut types)}if let Some(t)=f.ret{add(m,t,&mut types)}
        let mut body=f.body.clone();crate::jit::walk::visit_block(&mut body,&mut |e|if let Some(t)=verify::type_of(m,f,e){add(m,t,&mut types)});
    }
    for t in &types{match t{Ty::Rec(r)=>{writeln!(out,"typedef struct R{} {{ {} }} R{};",r.0,if m.record(*r).fields.is_empty(){"unsigned char empty;".into()}else{m.record(*r).fields.iter().enumerate().map(|(k,(_,t))|format!("{} f{k};",ty(*t))).collect::<Vec<_>>().join("")},r.0).unwrap();},Ty::Opt(r)=>{writeln!(out,"typedef struct O{} {{bool present;{} value;}} O{};",r.0,ty(m.ty(*r)),r.0).unwrap();},_=>()}}
    let mut helper_keys=HashSet::new();
    for t in &types {let k=key(*t);if !helper_keys.insert(k.clone()){continue}let ct=ty(*t);
        let(c,d,eq)=match t{
            Ty::I64|Ty::F64|Ty::Bool=>(String::new(),String::new(),"a==b".into()),
            Ty::List(el)=>{let et=m.ty(*el);( "if(v)v->rc++;".into(),if et.is_scalar(){format!("drop_scalar_list({},v);",el.0)}else{"if(v){if(v->rc>1)--v->rc;else ptl_aot_list_drop(v);}".into()},format!("({{bool same=a->len==b->len;if(same){{{} *restrict x=({}*)(a+1);{} *restrict y=({}*)(b+1);for(int64_t j=0;j<a->len;j++)if(!eq_{}(x[j],y[j])){{same=false;break;}}}}same;}})",ty(et),ty(et),ty(et),ty(et),key(et)))},
            Ty::Handle(_)=>("ptl_aot_handle_retain(v);".into(),"if(v)ptl_aot_handle_drop(v);".into(),"a==b".into()),
            Ty::Tensor(..)=>("if(v)v->rc++;".into(),"if(v){if(v->rc>1)--v->rc;else ptl_aot_tensor_drop(v);}".into(),"a==b".into()),
            Ty::Rec(r)=>(m.record(*r).fields.iter().enumerate().map(|(i,(_,t))|format!("v.f{i}={};",copy(*t,&format!("v.f{i}")))).collect(),m.record(*r).fields.iter().enumerate().map(|(i,(_,t))|drop(*t,&format!("v.f{i}"))).collect(),{let es=m.record(*r).fields.iter().enumerate().map(|(i,(_,t))|format!("eq_{}(a.f{i},b.f{i})",key(*t))).collect::<Vec<_>>();if es.is_empty(){"true".into()}else{es.join("&&")}}),
            Ty::Opt(r)=>(format!("if(v.present)v.value={};",copy(m.ty(*r),"v.value")),format!("if(v.present){{{}}}",drop(m.ty(*r),"v.value")),format!("a.present==b.present&&(!a.present||eq_{}(a.value,b.value))",key(m.ty(*r)))),
        };
        writeln!(out,"static inline {ct} copy_{k}({ct} v){{{c}return v;}}\nstatic inline void drop_{k}({ct} v){{{d}}}\nstatic inline bool eq_{k}({ct} a,{ct} b){{return {eq};}}").unwrap();
    }
    let borrowed=norm.iter().map(|f|if std::env::var_os("PTL_AOT_OWNED").is_some(){HashSet::new()}else{ownership::borrowed(m,f)}).collect::<Vec<_>>();
    // Functions that (transitively) call an import. Only they can observe a caller's pending faults.
    let mut effectful=norm.iter().map(|f|{let mut body=f.body.clone();let mut host=false;crate::jit::walk::visit_block(&mut body,&mut |e|if matches!(e.kind,ExprKind::CallHost(..)){host=true;});host}).collect::<Vec<_>>();
    loop{let mut changed=false;for(id,f)in norm.iter().enumerate(){if effectful[id]{continue}let mut body=f.body.clone();let mut calls=false;crate::jit::walk::visit_block(&mut body,&mut |e|if let ExprKind::Call(c,_)=&e.kind{if effectful[c.0 as usize]{calls=true;}});if calls{effectful[id]=true;changed=true;}}if !changed{break}}
    // Measured GCC behavior, not a semantic rule: functions that call themselves at two or more sites
    // (tree and Fibonacci recursion) optimize best when each recursive call is preceded by the sticky
    // fault check and arithmetic is not duplicated into guarded/unguarded versions. Otherwise GCC's
    // recursive inlining and call-cloning heuristics stop collapsing the recursion.
    let multi=norm.iter().enumerate().map(|(id,f)|{let mut body=f.body.clone();let mut calls=0;crate::jit::walk::visit_block(&mut body,&mut |e|if let ExprKind::Call(c,_)=&e.kind{if c.0 as usize==id{calls+=1;}});calls>=2&&std::env::var_os("PTL_AOT_NO_RECURSION_SHAPE").is_none()}).collect::<Vec<_>>();
    for(id,m)in multi.iter().enumerate(){if *m{effectful[id]=true;}}
    if std::env::var_os("PTL_AOT_ALL_EFFECTFUL").is_some(){effectful.iter_mut().for_each(|e|*e=true);}
    // In-range clones: a callee whose arithmetic is specialized under `bounded` also gets a copy where `bounded`
    // is the constant true. Callers whose own range facts prove every argument in range call that copy, so GCC
    // sees plain arithmetic with no overflow flags in the callee, even after inlining into a loop.
    let clone_ok:Vec<bool>=norm.iter().enumerate().map(|(id,f)|!multi[id]&&std::env::var_os("PTL_AOT_NO_CLONES").is_none()&&std::env::var_os("PTL_AOT_NO_RANGES").is_none()&&ranges::guard(f)!="true").collect();
    // Float-returning functions whose result is an arithmetic tree return it unchecked; every call site
    // either keeps it inside a checked arithmetic tree or checks it, and entry dispatch checks it.
    let ret_unchecked:Vec<bool>=norm.iter().enumerate().map(|(id,f)|float_deferred&&!multi[id]&&f.ret==Some(Ty::F64)&&std::env::var_os("PTL_AOT_NO_UNCHECKED_RETURN").is_none()&&lazy::returns_chain(f)).collect();
    let depth_bounds:Vec<Option<depth::Bound>>=norm.iter().enumerate().map(|(id,f)|depth::analyze(f,id)).collect();
    let proven_trees:Vec<Option<depth::ProvenAdditive>>=norm.iter().enumerate().map(|(id,f)|depth_bounds[id].as_ref().and_then(|b|depth::proven_additive(m,f,id,b))).collect();
    let mut depth_bodies:HashMap<usize,(String,String,Vec<(String,Ty,String,Ty)>,bool)>=HashMap::new();
    let mut bodies=HashMap::new();let mut clone_bodies:HashMap<usize,(String,String,Vec<(String,Ty,String,Ty)>,bool)>=HashMap::new();let mut fallback=lower.fallback.iter().map(|f|format!("{}: {}",f.name,f.error.reason)).collect::<Vec<_>>();
    for (id,f) in norm.iter().enumerate(){let mut body=f.body.clone();let(mut host_rejected,mut layout_rejected,mut float_local)=(false,false,false);crate::jit::walk::visit_block(&mut body,&mut |e|{if let ExprKind::CallHost(h,_)=e.kind {if !crate::jit::hosts::supported(&lower.hosts[h.0 as usize].operation){host_rejected=true;}}if verify::type_of(m,f,e).is_some_and(|t|!compatible(m,t)){layout_rejected=true;}// Do not publish an always-false flag: early GCC effect analysis can
                // otherwise inhibit recursion optimization even after later DCE.
                float_local|=match &e.kind {
                    ExprKind::Binary(op,a,b)=>matches!(op,BinOp::Add|BinOp::Sub|BinOp::Mul|BinOp::Div|BinOp::Atan2|BinOp::Hypot)
                        &&[a,b].iter().any(|a|verify::type_of(m,f,a)==Some(Ty::F64)),
                    ExprKind::Unary(op,_)=>!matches!(op,UnOp::Neg|UnOp::Abs|UnOp::Not|UnOp::BitNot|UnOp::IntToFloat|UnOp::FloatToInt|UnOp::Round),
                    ExprKind::Call(c,_)=>ret_unchecked[c.0 as usize],
                    _=>false,
                };});if host_rejected {fallback.push(format!("{}: mutating runtime import requires VM write-back",f.name));continue;}if layout_rejected || !f.locals.iter().all(|l|compatible(m,l.ty)) || f.ret.is_some_and(|t|!compatible(m,t)) {fallback.push(format!("{}: nested C element layout requires VM fallback",f.name));continue;}for variant in 0..3usize {if (variant==1&&!clone_ok[id])||(variant==2&&depth_bounds[id].is_none())||(variant>0&&!bodies.contains_key(&id)){continue}let arrs=arrays::promotable(m,f,&borrowed[id]);let lazy_arrs=if float_deferred&&float_local{arrays::lazy_arrays(m,f,&arrs,&effectful)}else{HashSet::new()};let unique_locals=find_unique_lists(f,&borrowed[id]);let mutated_lists=find_mutated_lists(f);let mut g=Gen{lower,f,next:0,aliases:HashMap::new(),lengths:HashMap::new(),ints:HashMap::new(),initialized:(0..f.n_params).map(|n|LocalId(n as u32)).collect(),proofs:HashSet::new(),deferred:deferred&&variant!=2,float_deferred,float_local:float_deferred&&float_local,borrowed:&borrowed,borrowed_here:borrowed[id].clone(),owners:ownership::owners(f,&borrowed[id]),movable:HashSet::new(),regions:vec![],region_candidate:false,elem_ranges:HashMap::new(),list_same_len:HashMap::new(),unique_locals,mutated_lists,proven_trees:&proven_trees,range_enabled:std::env::var_os("PTL_AOT_NO_RANGES").is_none()&&(!multi[id]||variant==2),arrays:arrs,skip_check:false,effectful:&effectful,loop_depth:0,lazy:if float_deferred&&float_local{lazy::lazy_floats(f,&effectful)}else{HashSet::new()},me:id,clones:&clone_ok,nodepth:variant==2,ret_unchecked:&ret_unchecked,acc_active:HashSet::new(),lazy_arrays:lazy_arrs,defs:HashMap::new(),access:local_accesses(f),
                ranges:f.locals[..f.n_params].iter().enumerate().filter(|(_,l)|l.ty==Ty::I64).map(|(k,_)|(LocalId(k as u32),ranges::Range(0,1000000000))).collect(),
                sizes:f.locals[..f.n_params].iter().enumerate().filter(|(_,l)|matches!(l.ty,Ty::List(_))).map(|(k,_)|(LocalId(k as u32),ranges::Range(0,1000000000))).collect()};match g.block(&f.body){Ok(body)=>{let decl=g.arrays.iter().map(|(l,n)|{let Ty::List(el)=f.local_ty(*l) else{unreachable!()};format!("{} a{}[{}]={{0}};\n",ty(m.ty(el)),l.0,n)}).collect::<String>();let scan=if g.float_local{g.lazy_scan()}else{String::new()};let entry=(format!("{decl}{body}{scan}"),g.cleanup(),g.regions,g.float_local);match variant {0=>{bodies.insert(id,entry);},1=>{clone_bodies.insert(id,entry);},_=>{depth_bodies.insert(id,entry);}}},Err(e)=>{fallback.push(format!("{}: {e}",f.name));if variant>0{bodies.remove(&id);}}}}}
    loop{let mut rejected=vec![];for id in bodies.keys(){let mut ss=m.funcs[*id].body.clone();crate::jit::walk::visit_block(&mut ss,&mut |e|if let ExprKind::Call(c,_) =e.kind {if !bodies.contains_key(&(c.0 as usize)){rejected.push(*id)}});}if rejected.is_empty(){break}for id in rejected{clone_bodies.remove(&id);depth_bodies.remove(&id);if bodies.remove(&id).is_some(){fallback.push(format!("{}: unsupported callee",m.funcs[id].name))}}}
    let params=|f:&Function|f.locals[..f.n_params].iter().enumerate().map(|(k,l)|format!(",{} l{k}",ty(l.ty))).collect::<String>();
    for(id,f)in m.funcs.iter().enumerate(){if bodies.contains_key(&id){writeln!(out,"static {} fn{id}(Context*c,uint32_t depth{});",f.ret.map_or("void".into(),ty),params(f)).unwrap();if clone_bodies.contains_key(&id){writeln!(out,"static {} fn{id}b(Context*c,uint32_t depth{});",f.ret.map_or("void".into(),ty),params(f)).unwrap();}if depth_bodies.contains_key(&id){writeln!(out,"static {} fn{id}d(Context*c{});",f.ret.map_or("void".into(),ty),params(f)).unwrap();}if proven_trees[id].is_some(){writeln!(out,"static int64_t fn{id}p(const int64_t *restrict data,int64_t len,int64_t i);").unwrap();}}}
    for(id,pt)in proven_trees.iter().enumerate(){if bodies.contains_key(&id){if let Some(pt)=pt{writeln!(out,"static int64_t fn{id}p(const int64_t *restrict data,int64_t len,int64_t i){{if(i>=len)return INT64_C({});return {};}}",pt.base_val,pt.body_expr).unwrap();}}}
    for(id,f)in m.funcs.iter().enumerate(){for variant in 0..3usize{let found=if variant==0{bodies.get(&id)}else if bodies.contains_key(&id){if variant==1{clone_bodies.get(&id)}else{depth_bodies.get(&id)}}else{None};let suffix=match variant{1=>"b",2=>"d",_=>""};if let Some((body,cleanup,regions,float_local))=found{if variant==2 {writeln!(out,"static {} fn{id}d(Context*c{}){{",f.ret.map_or("void".into(),ty),params(f)).unwrap();}else{writeln!(out,"static {} fn{id}{suffix}(Context*c,uint32_t depth{}){{if(depth>1001)fault(c);",f.ret.map_or("void".into(),ty),params(f)).unwrap();}
        if variant==0 {if let Some(bound)=&depth_bounds[id] {let args:String=(0..f.n_params).map(|k|format!(",l{k}")).collect();if f.ret.is_some() {writeln!(out,"if({}) return fn{id}d(c{args});",bound.condition()).unwrap();}else{writeln!(out,"if({}) {{fn{id}d(c{args});return;}}",bound.condition()).unwrap();}}}if deferred {out.push_str("bool overflow=false;\n");}if *float_local {out.push_str("bool float_overflow=false;\n");}if variant==1{out.push_str("const bool bounded=true;\n");}else{writeln!(out,"bool bounded={};",ranges::guard(f)).unwrap();}for(v,t,rv,et)in regions {writeln!(out,"{} {v}={{0}};{} {rv}={{0}};",ty(*t),ty(*et)).unwrap();}for(k,l)in f.locals.iter().enumerate().skip(f.n_params){writeln!(out,"{} l{k}={{0}};",ty(l.ty)).unwrap();}for k in 0..f.locals.len(){writeln!(out,"bool live{k}={};",if k<f.n_params{"true"}else{"false"}).unwrap();}
        let guards=f.param_types().iter().enumerate().flat_map(|(k,t)|slots(m,*t,&format!("l{k}"))).map(|(t,v)|encode(t,&v)).collect::<Vec<_>>().join(",");
        if variant==0&&lower.entries.iter().find(|e|e.function.0 as usize==id).is_some_and(|e|!e.shape_guards.is_empty()){writeln!(out,"ptl_aot_guard(c->rt,{id},(uint64_t[]){{{guards}}});check(c);").unwrap();}
        let int_barrier=if deferred{"int_check(c,overflow);"}else{""};let float_publish=if *float_local{"if(__builtin_expect(float_overflow,0))fault(c);"}else{""};writeln!(out,"{body}\n{int_barrier}{float_publish}{cleanup}{}\n}}",f.ret.map_or("return;".into(),|t|format!("fault(c);return ({}){{0}};",ty(t)))).unwrap();}}}
    out.push_str("static int dispatch(void*rt,uint32_t id,const uint64_t *restrict args,uint64_t *restrict result,uint32_t depth){if(!rt){switch(id){");
    for id in bodies.keys(){writeln!(out,"case {id}:return 0;").unwrap();}
    out.push_str("default:return 2;}}Context context={.rt=rt,.depth=depth};Context*c=&context;if(setjmp(c->trap))return 1;switch(id){\n");
    let mut native=vec![];for(id,f)in m.funcs.iter().enumerate(){if !bodies.contains_key(&id){continue}native.push(f.name.clone());writeln!(out,"case {id}:{{").unwrap();let mut offset=0;let vs=f.param_types().iter().map(|t|decode(m,*t,"args",&mut offset)).collect::<Vec<_>>();let call=format!("fn{id}(c,depth+1{}{})",if vs.is_empty(){""}else{","},vs.join(","));if let Some(t)=f.ret {writeln!(out,"{} ret={call};",ty(t)).unwrap();if ret_unchecked[id]{out.push_str("c->float_fault|=!isfinite(ret);\n");}for(k,(t,v))in slots(m,t,"ret").iter().enumerate(){writeln!(out,"result[{k}]={};",encode(*t,v)).unwrap();}}else{writeln!(out,"{call};").unwrap();}for (k,t) in f.param_types().iter().enumerate() {if borrowed[id].contains(&LocalId(k as u32)) {out.push_str(&drop(*t,&vs[k]));}}
        if float_deferred {out.push_str("float_check(c);");}out.push_str("return 0;}\n");}
    let fast_entry=m.funcs.iter().enumerate().find(|(id,f)|f.name=="$p5_module"&&bodies.contains_key(id))
        .filter(|_| lower.entries.iter().all(|e|e.shape_guards.is_empty())&&lower.hosts.iter().all(|h|h.tensor.is_none()))
        .map(|(id,_)|id);
    let (metadata,len,entry)=if let Some(id)=fast_entry {
        let data=aot::encode_metadata(lower); (format!("(const unsigned char*){}",bytes(&data)),data.len(),id)
    }else{("NULL".into(),0,0)};
    writeln!(out,"default:return 2;}}}}\nint main(void){{return ptl_aot_run({}, {}, {}, dispatch, {metadata}, {len}, {entry});}}",quote(source),source.len(),quote(file)).unwrap();
    Ok(Emitted{code:out,native,fallback})
}

/// Link the shared runtime archive shipped alongside potato. No compiler invocation at run time.
pub fn compile(c:&Path,out:&Path)->Result<(),String>{
    compile_extra(c,out,&[])
}
fn compile_extra(c:&Path,out:&Path,extra:&[String])->Result<(),String>{
    let exe=std::env::current_exe().map_err(|e|e.to_string())?;
    let dir=exe.parent().unwrap();
    let archive=if let Some(path)=std::env::var_os("PTL_AOT_RUNTIME") {PathBuf::from(path)}else{
        // Cargo test/build --bin refreshes the hashed archive before linking potato;
        // an older published --lib archive must not shadow that matching runtime.
        let executable_time=std::fs::metadata(&exe).and_then(|m|m.modified()).ok();
        let mut candidates=vec![];
        for root in [dir,dir.parent().unwrap_or(dir)] {
            for folder in [root.to_path_buf(),root.join("deps")] {
                if let Ok(files)=std::fs::read_dir(folder) {for path in files.flatten().map(|e|e.path()) {
                    if path.file_name().is_some_and(|n|n=="libpotatolang.a"||(n.to_string_lossy().starts_with("libpotatolang-")&&n.to_string_lossy().ends_with(".a"))) {
                        if let Ok(time)=std::fs::metadata(&path).and_then(|m|m.modified()) {
                            if executable_time.is_none_or(|t|time<=t) {candidates.push((time,path));}
                        }
                    }
                }}
            }
        }
        candidates.into_iter().max_by_key(|(time,_)|*time).map(|(_,path)|path).ok_or("C AOT runtime archive not found: build with cargo build --release --lib --bin potato or set PTL_AOT_RUNTIME")?
    };
    let mut cmd=Command::new("nice");cmd.args(["-n","10","gcc","-std=gnu11","-O3","-march=native","-fomit-frame-pointer","-ffp-contract=off","-fno-fast-math","-fno-math-errno","-fno-semantic-interposition","-fno-plt","-ffunction-sections","-fdata-sections","-no-pie","-static-libgcc"]).args(extra).arg(c);
    // W-FFI: resolve requested libraries before weak compiler-builtins in the runtime archive.
    cmd.args(ffi::link_args(&std::fs::read_to_string(c).map_err(|e|e.to_string())?)?).arg(&archive);
    let root=archive.parent().unwrap();
    let direct=root.join("libptl_rt.a");
    let rt=if direct.exists(){Some(direct)}else{[root.to_path_buf(),root.join("deps")].into_iter().flat_map(|p|std::fs::read_dir(p).into_iter().flatten().flatten()).map(|f|f.path()).filter(|p|p.file_name().is_some_and(|n|n.to_string_lossy().starts_with("libptl_rt-")&&n.to_string_lossy().ends_with(".a"))).max_by_key(|p|std::fs::metadata(p).and_then(|m|m.modified()).ok())};
    if let Some(rt)=rt{cmd.arg(rt);}
    let r=cmd.args(["-Wl,--gc-sections","-Wl,-s","-lm","-ldl","-lpthread","-o"]).arg(out).output().map_err(|e|e.to_string())?;
    if !r.status.success(){return Err(String::from_utf8_lossy(&r.stderr).into_owned())}Ok(())
}
fn compile_pgo(c:&Path,out:&Path)->Result<(),String>{
    let pid=std::process::id();
    let pgo_dir=out.with_extension(format!("pgo_{pid}.d"));
    let gen_bin=out.with_extension(format!("pgo_{pid}.gen"));
    std::fs::create_dir_all(&pgo_dir).map_err(|e|e.to_string())?;
    let pgo_arg=format!("-fprofile-generate={}",pgo_dir.display());
    let use_arg=format!("-fprofile-use={}",pgo_dir.display());
    let res=(||->Result<(),String>{
        compile_extra(c,&gen_bin,&[pgo_arg])?;
        let run=Command::new(std::fs::canonicalize(&gen_bin).map_err(|e|e.to_string())?).output().map_err(|e|e.to_string())?;
        if !run.status.success(){return Err(format!("--pgo training run failed: {}",String::from_utf8_lossy(&run.stderr)))}
        compile_extra(c,out,&[use_arg,"-fprofile-correction".into()])
    })();
    let _=std::fs::remove_file(&gen_bin);
    let _=std::fs::remove_dir_all(&pgo_dir);
    res
}
pub fn dispatch(args:&[String])->Option<i32>{
    if let Some(code)=ffi::library_cli(args) { return Some(code); }
    if args.first().map(String::as_str)!=Some("bake")||!args.windows(2).any(|w|w[0]=="--to"&&matches!(w[1].as_str(),"exe"|"c")){return None}
    let mut file=None;let mut output=None;let mut dialect:Option<crate::py_dialect::Dialect>=None;let(mut stdout,mut run,mut json,mut pgo)=(false,false,false,false);let mut i=1;
    while i<args.len(){match args[i].as_str(){"--to"=>i+=1,"-o"|"--out"=>{i+=1;output=args.get(i).cloned()},"--dialect"=>{i+=1;let Some(val)=args.get(i) else{eprintln!("bake: --dialect needs py, ptl, or auto");return Some(2)};if val!="auto"{let Some(d)=crate::py_dialect::Dialect::parse(val) else{eprintln!("bake: unknown dialect {val}");return Some(2)};dialect=Some(d);}},"--py"|"--python"=>dialect=Some(crate::py_dialect::Dialect::Python),"--ptl"|"--yukon"=>dialect=Some(crate::py_dialect::Dialect::Yukon),"--pgo"=>pgo=true,"--stdout"=>stdout=true,"--run"=>run=true,"--json"=>json=true,"--format"=>{i+=1;},"--keep"|"--no-color"=>(),s if !s.starts_with('-')&&file.is_none()=>file=Some(s.to_string()),_=>{eprintln!("bake: unknown or incomplete option {}",args[i]);return Some(2)}}i+=1}
    let result=(||->Result<i32,String>{let file=file.ok_or("bake needs a file")?;let source=std::fs::read_to_string(&file).map_err(|e|e.to_string())?;let emitted=match emit_with_dialect(&source,&file,dialect) {Ok(e)=>e,Err(d)=>{if json{println!("{{\"exit\":1,\"stdout\":\"\",\"error\":{}}}",d.to_json_detailed(&crate::error::SourceMap::single(&file,&source)));return Ok(1)}return Err(d.one_line())}};if stdout{print!("{}",emitted.code);return Ok(0)}let c_only=args.windows(2).any(|w|w[0]=="--to"&&w[1]=="c");let out=output.map(PathBuf::from).unwrap_or_else(||Path::new(&file).with_extension(if c_only{"c"}else{""}));let c=if c_only{out.clone()}else{out.with_extension("c")};if c==Path::new(&file)||out==Path::new(&file){return Err("output would overwrite source".into())}std::fs::write(&c,&emitted.code).map_err(|e|e.to_string())?;if !c_only{if pgo{compile_pgo(&c,&out)?;}else{compile(&c,&out)?;}}if std::env::var_os("PTL_AOT_STATS").is_some(){eprintln!("AOT native={:?} fallback={:?}",emitted.native,emitted.fallback);}if run{if c_only{return Err("--run requires --to exe".into())}return Ok(Command::new(std::fs::canonicalize(&out).map_err(|e|e.to_string())?).status().map_err(|e|e.to_string())?.code().unwrap_or(1))}Ok(0)})();Some(match result{Ok(n)=>n,Err(e)=>{eprintln!("{e}");2}})
}
