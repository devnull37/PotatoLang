//! P8c: lazily checked float locals.
//!
//! In closed finite-input programs a NaN/Inf is created only by an operation, and +, -, *, /
//! (numerator), neg, abs, sqrt and friends never turn a nonfinite operand back into a finite
//! value. A local such as `dx = x[i] - x[j]` therefore does not need its own finite check if every
//! later use either propagates it into a value that is checked, or is checked at the read. The
//! analysis keeps that obligation visible and simple:
//!   * the local has one write, a straight-line `Set` whose value is a pure arithmetic tree;
//!   * all its reads are in top-level expressions of later statements of the same list, never in
//!     nested bodies (so a skipped branch cannot lose the value) and never elsewhere;
//!   * no call, import, return, break or continue lies between the definition and its last use
//!     (so no effect can happen, and control cannot leave, while a fault is pending).
//! A lazy local feeding another lazy local extends the window of the first.
use super::*;

fn pure_tree(e:&Expr)->bool {
    use ExprKind::*;
    match &e.kind {
        F64(v)=>v.is_finite(),I64(_)|Bool(_)|Local(_)=>true,
        Unary(op,a)=>matches!(op,UnOp::Neg|UnOp::Abs|UnOp::IntToFloat|UnOp::Sqrt|UnOp::Floor|UnOp::Ceil|UnOp::Sin|UnOp::Cos|UnOp::Tan|UnOp::Ln|UnOp::Log2|UnOp::Log10)&&pure_tree(a),
        Binary(op,a,b)=>matches!(op,BinOp::Add|BinOp::Sub|BinOp::Mul|BinOp::Div)&&pure_tree(a)&&pure_tree(b),
        Index(a,b)=>matches!(a.kind,Local(_))&&pure_int(b),
        _=>false,
    }
}
// Index expressions: integer arithmetic over locals/constants (cannot contain calls).
fn pure_int(e:&Expr)->bool {
    use ExprKind::*;
    match &e.kind {I64(_)|Local(_)=>true,Binary(_,a,b)=>pure_int(a)&&pure_int(b),Unary(_,a)=>pure_int(a),_=>false}
}
fn has_op(e:&Expr)->bool {
    use ExprKind::*;
    match &e.kind {Binary(..)=>true,Unary(op,_)=>!matches!(op,UnOp::IntToFloat),_=>false}
}
fn has_call(ss:&[Stmt],eff:&[bool])->bool {
    fn expr(e:&Expr,eff:&[bool])->bool {
        use ExprKind::*;
        match &e.kind {
            CallHost(..)=>true,
            // A non-effectful callee performs no import and prints nothing; if it faults, the whole run replays
            // in the VM, which reports the first fault in program order.
            Call(id,args)=>eff[id.0 as usize]||args.iter().any(|a|expr(a,eff)),
            Unary(_,a)|Some(_,a)|IsNone(a)|Unwrap(a)|Field(a,_)|Len(a)=>expr(a,eff),
            Binary(_,a,b)|ListRepeat(_,a,b)|Index(a,b)|TensorDim(a,b)=>expr(a,eff)||expr(b,eff),
            Cond(c,a,b)=>expr(c,eff)||expr(a,eff)||expr(b,eff),
            Record(_,args)|List(_,args)=>args.iter().any(|a|expr(a,eff)),
            TensorGet(..)=>true,
            I64(_)|F64(_)|Bool(_)|Local(_)|NoneOf(_)|Static(..)=>false,
        }
    }
    ss.iter().any(|s|match &s.kind {
        StmtKind::Set(_,e)|StmtKind::Expr(e)=>expr(e,eff),
        StmtKind::Assign(p,e)|StmtKind::Push(p,e)=>expr(e,eff)||p.path.iter().any(|x|matches!(x,PlaceElem::Index(i) if expr(i,eff))),
        StmtKind::Pop(..)=>true,
        StmtKind::Return(Some(e))=>expr(e,eff),
        StmtKind::If(e,a,b)=>expr(e,eff)||has_call(a,eff)||has_call(b,eff),
        StmtKind::While(e,b)=>expr(e,eff)||has_call(b,eff),
        StmtKind::ForRange{start,end,step,body,..}=>expr(start,eff)||expr(end,eff)||step.as_ref().is_some_and(|e|expr(e,eff))||has_call(body,eff),
        _=>false,
    })
}
fn has_exit(ss:&[Stmt])->bool {
    ss.iter().any(|s|match &s.kind {
        StmtKind::Break|StmtKind::Continue|StmtKind::Return(_)=>true,
        StmtKind::If(_,a,b)=>has_exit(a)||has_exit(b),
        StmtKind::While(_,b)|StmtKind::ForRange{body:b,..}=>has_exit(b),
        _=>false,
    })
}
fn count(e:&Expr,l:LocalId)->usize {let mut n=0;expr_locals(e,&mut |k,_|if k==l{n+=1;});n}
fn deep_reads(s:&Stmt,l:LocalId)->usize {let mut n=0;stmt_locals(s,&mut |k,w|if k==l&&!w{n+=1;});n}
/// Reads of `l` in the expressions evaluated unconditionally exactly once when `s` executes.
fn top_reads(s:&Stmt,l:LocalId)->usize {
    match &s.kind {
        StmtKind::Set(_,e)|StmtKind::Expr(e)|StmtKind::Return(Some(e))=>count(e,l),
        StmtKind::Assign(p,e)=>count(e,l)+p.path.iter().map(|x|if let PlaceElem::Index(i)=x{count(i,l)}else{0}).sum::<usize>(),
        StmtKind::If(e,..)=>count(e,l),
        StmtKind::ForRange{start,end,step,..}=>count(start,l)+count(end,l)+step.as_ref().map_or(0,|e|count(e,l)),
        _=>0,
    }
}

fn scan(f:&Function,ss:&[Stmt],access:&[(usize,usize)],accs:&HashSet<LocalId>,eff:&[bool],out:&mut HashSet<LocalId>) {
    // Structural candidates in this list: (index, local).
    let mut cands:Vec<(usize,LocalId)>=vec![];
    for (n,s) in ss.iter().enumerate() {
        if let StmtKind::Set(l,e)=&s.kind {
            let k=l.0 as usize;
            if f.local_ty(*l)==Ty::F64&&k>=f.n_params&&access[k].1==1&&access[k].0>0&&pure_tree(e)
                &&(has_op(e)||matches!(e.kind,ExprKind::Local(_))) {
                // A pure copy only helps when it forwards another lazy local; checked below via the set.
                cands.push((n,*l));
            }
        }
    }
    // A candidate must have all of its reads at the top level of later statements in this list.
    cands.retain(|(n,l)|{
        let total:usize=ss[n+1..].iter().map(|s|top_reads(s,*l)).sum();
        let deep:usize=ss[n+1..].iter().map(|s|deep_reads(s,*l)).sum();
        total>0&&total==deep&&total==access[l.0 as usize].0
    });
    loop {
        let before=cands.len();
        // Pure copies only help when they forward another lazy local.
        let set:HashSet<LocalId>=cands.iter().map(|(_,l)|*l).collect();
        cands.retain(|(n,_)|match &ss[*n].kind {
            StmtKind::Set(_,Expr{kind:ExprKind::Local(src),..})=>set.contains(src)||accs.contains(src),
            _=>true,
        });
        // Windows: last statement reading l, extended through lazy locals defined from l.
        let mut end:HashMap<LocalId,usize>=HashMap::new();
        for (n,l) in &cands {
            let mut last=*n;for (m,s) in ss.iter().enumerate().skip(n+1) {if top_reads(s,*l)>0{last=m;}}
            end.insert(*l,last);
        }
        loop {
            let mut changed=false;
            for (n,l) in &cands {
                for (n2,l2) in &cands {
                    // l2's definition (statement n2) reads l: taint flows into l2's window.
                    if n2>n&&top_reads(&ss[*n2],*l)>0 {
                        let e2=end[l2];if e2>end[l] {end.insert(*l,e2);changed=true;}
                    }
                }
            }
            if !changed {break;}
        }
        cands.retain(|(n,l)|{
            let last=end[l];
            let between=if last>*n+1 {&ss[n+1..last]}else{&ss[0..0]};
            !has_call(&ss[n+1..=last],eff)&&!has_exit(between)
        });
        if cands.len()==before {break;}
    }
    for (_,l) in cands {out.insert(l);}
    // Recurse into nested lists; a candidate in an inner list is analysed against that list only.
    for s in ss {match &s.kind {
        StmtKind::If(_,a,b)=>{scan(f,a,access,accs,eff,out);scan(f,b,access,accs,eff,out);},
        StmtKind::While(_,b)|StmtKind::ForRange{body:b,..}=>scan(f,b,access,accs,eff,out),
        _=>{}
    }}
}

pub(super) fn lazy_floats(f:&Function,effectful:&[bool])->HashSet<LocalId> {
    if std::env::var_os("PTL_AOT_NO_LAZY").is_some() {return HashSet::new();}
    let access=local_accesses(f);
    let everything:HashSet<LocalId>=(0..f.locals.len()).map(|k|LocalId(k as u32)).collect();
    // Locals that some loop accumulates into: a snapshot copy of one is lazy too.
    fn loops(ss:&[Stmt],f:&Function,effectful:&[bool],all:&HashSet<LocalId>,out:&mut HashSet<LocalId>) {
        for s in ss {match &s.kind {
            StmtKind::While(_,b)|StmtKind::ForRange{body:b,..}=>{out.extend(accumulators(f,b,effectful,all));loops(b,f,effectful,all,out);},
            StmtKind::If(_,a,b)=>{loops(a,f,effectful,all,out);loops(b,f,effectful,all,out);},
            _=>{}
        }}
    }
    let mut accs=HashSet::new();loops(&f.body,f,effectful,&everything,&mut accs);
    let mut out=HashSet::new();
    scan(f,&f.body,&access,&accs,effectful,&mut out);
    out
}

fn chain_root(e:&Expr)->bool {
    use ExprKind::*;
    match &e.kind {
        Binary(op,..)=>matches!(op,BinOp::Add|BinOp::Sub|BinOp::Mul|BinOp::Div),
        Unary(op,_)=>matches!(op,UnOp::Neg|UnOp::Abs|UnOp::Sqrt|UnOp::Floor|UnOp::Ceil|UnOp::Sin|UnOp::Cos|UnOp::Tan|UnOp::Ln|UnOp::Log2|UnOp::Log10),
        _=>false,
    }
}
/// Some `return` in f returns an arithmetic tree, so its root check can move to the callers.
pub(super) fn returns_chain(f:&Function)->bool {
    fn any(ss:&[Stmt])->bool {ss.iter().any(|s|match &s.kind {
        StmtKind::Return(Some(e))=>chain_root(e),
        StmtKind::If(_,a,b)=>any(a)||any(b),
        StmtKind::While(_,b)|StmtKind::ForRange{body:b,..}=>any(b),_=>false})}
    any(&f.body)
}

/// `e` propagates a nonfinite `s` to its result: s appears as an operand of +, -, *, as a division
/// numerator, or under a negation/absolute value/math function.
pub(super) fn absorbs(e:&Expr,s:LocalId)->bool {absorbs_via(e,s,&|x|x==s,&|_|None)}
/// Like `absorbs`, where `same(x)` says local x currently holds the same value as s (a snapshot copy) and
/// `def(x)` gives the single arithmetic definition of a temporary, whose own operands may carry s.
pub(super) fn absorbs_via(e:&Expr,s:LocalId,same:&dyn Fn(LocalId)->bool,def:&dyn Fn(LocalId)->Option<Expr>)->bool {
    use ExprKind::*;
    match &e.kind {
        Local(x)=>same(*x)||def(*x).is_some_and(|d|absorbs_via(&d,s,same,def)),
        Binary(BinOp::Add|BinOp::Sub|BinOp::Mul,a,b)=>absorbs_via(a,s,same,def)||absorbs_via(b,s,same,def),
        Binary(BinOp::Div,a,_)=>absorbs_via(a,s,same,def),
        Unary(UnOp::Neg|UnOp::Abs|UnOp::Sqrt|UnOp::Floor|UnOp::Ceil|UnOp::Sin|UnOp::Cos|UnOp::Tan|UnOp::Ln|UnOp::Log2|UnOp::Log10,a)=>absorbs_via(a,s,same,def),
        _=>false,
    }
}
fn acc_tree(e:&Expr,effectful:&[bool])->bool {
    use ExprKind::*;
    match &e.kind {
        F64(v)=>v.is_finite(),I64(_)|Bool(_)|Local(_)=>true,
        Unary(op,a)=>matches!(op,UnOp::Neg|UnOp::Abs|UnOp::IntToFloat|UnOp::Sqrt|UnOp::Floor|UnOp::Ceil|UnOp::Sin|UnOp::Cos|UnOp::Tan|UnOp::Ln|UnOp::Log2|UnOp::Log10)&&acc_tree(a,effectful),
        Binary(op,a,b)=>matches!(op,BinOp::Add|BinOp::Sub|BinOp::Mul|BinOp::Div)&&acc_tree(a,effectful)&&acc_tree(b,effectful),
        Index(a,b)=>matches!(a.kind,Local(_))&&pure_int(b),
        Call(id,args)=>!effectful[id.0 as usize]&&args.iter().all(|a|acc_tree(a,effectful)),
        _=>false,
    }
}
/// Return, import or effectful call anywhere inside: a pending fault could outlive the loop or precede an effect.
fn leaves_or_effects(ss:&[Stmt],effectful:&[bool])->bool {
    fn expr(e:&Expr,effectful:&[bool])->bool {
        use ExprKind::*;
        match &e.kind {
            CallHost(..)|TensorGet(..)|TensorDim(..)=>true,
            Call(id,args)=>effectful[id.0 as usize]||args.iter().any(|a|expr(a,effectful)),
            Unary(_,a)|Some(_,a)|IsNone(a)|Unwrap(a)|Field(a,_)|Len(a)=>expr(a,effectful),
            Binary(_,a,b)|ListRepeat(_,a,b)|Index(a,b)=>expr(a,effectful)||expr(b,effectful),
            Cond(c,a,b)=>expr(c,effectful)||expr(a,effectful)||expr(b,effectful),
            Record(_,args)|List(_,args)=>args.iter().any(|a|expr(a,effectful)),
            I64(_)|F64(_)|Bool(_)|Local(_)|NoneOf(_)|Static(..)=>false,
        }
    }
    ss.iter().any(|s|match &s.kind {
        StmtKind::Return(_)=>true,
        StmtKind::Set(_,e)|StmtKind::Expr(e)=>expr(e,effectful),
        StmtKind::Assign(p,e)|StmtKind::Push(p,e)=>expr(e,effectful)||p.path.iter().any(|x|matches!(x,PlaceElem::Index(i) if expr(i,effectful))),
        StmtKind::Pop(..)=>false,
        StmtKind::If(e,a,b)=>expr(e,effectful)||leaves_or_effects(a,effectful)||leaves_or_effects(b,effectful),
        StmtKind::While(e,b)=>expr(e,effectful)||leaves_or_effects(b,effectful),
        StmtKind::ForRange{start,end,step,body,..}=>expr(start,effectful)||expr(end,effectful)||step.as_ref().is_some_and(|e|expr(e,effectful))||leaves_or_effects(body,effectful),
        _=>false,
    })
}
/// Float locals updated in `body` only by absorbing accumulations (`s = s + ...`). Their per-iteration
/// root check is replaced by a single check when the loop exits.
pub(super) fn accumulators(f:&Function,body:&[Stmt],effectful:&[bool],initialized:&HashSet<LocalId>)->Vec<LocalId> {
    if std::env::var_os("PTL_AOT_NO_ACCUMULATORS").is_some()||leaves_or_effects(body,effectful) {return vec![];}
    let mut writes:HashMap<LocalId,(bool,usize)>=HashMap::new();
    let access=local_accesses(f);
    fn writes_to(s:&Stmt,l:LocalId)->bool {let mut w=false;stmt_locals(s,&mut |k,write|if k==l&&write{w=true;});w}
    fn visit(ss:&[Stmt],f:&Function,effectful:&[bool],access:&[(usize,usize)],writes:&mut HashMap<LocalId,(bool,usize)>) {
        // x -> s for single-write snapshot copies `x = s` earlier in this list with no write to s since.
        let mut copies:HashMap<LocalId,LocalId>=HashMap::new();
        let mut defs:HashMap<LocalId,Expr>=HashMap::new();
        for s in ss {
            match &s.kind {
                StmtKind::Set(l,e)|StmtKind::Assign(Place{local:l,path:_},e) if f.local_ty(*l)==Ty::F64=>{
                    let whole=matches!(&s.kind,StmtKind::Set(..))||matches!(&s.kind,StmtKind::Assign(p,_) if p.path.is_empty());
                    let ok=whole&&absorbs_via(e,*l,&|x|x==*l||copies.get(&x)==Some(l),&|x|defs.get(&x).cloned())&&acc_tree(e,effectful);
                    let w=writes.entry(*l).or_insert((true,0));w.0&=ok;w.1+=1;
                },
                StmtKind::If(_,a,b)=>{visit(a,f,effectful,access,writes);visit(b,f,effectful,access,writes);},
                StmtKind::While(_,b)|StmtKind::ForRange{body:b,..}=>visit(b,f,effectful,access,writes),
                _=>{}
            }
            // Writes (shallow or nested) invalidate copies of the written local.
            copies.retain(|x,src|!writes_to(s,*src)&&!writes_to(s,*x));
            if let StmtKind::Set(x,e)=&s.kind {
                if f.local_ty(*x)==Ty::F64&&access[x.0 as usize].1==1 {
                    if let ExprKind::Local(src)=&e.kind {copies.insert(*x,*src);}
                    if acc_tree(e,effectful) {defs.insert(*x,e.clone());}
                }
            }
        }
    }
    visit(body,f,effectful,&access,&mut writes);
    let mut out:Vec<LocalId>=writes.into_iter().filter(|(l,(ok,n))|*ok&&*n>0&&initialized.contains(l)).map(|(l,_)|l).collect();
    out.sort_by_key(|l|l.0);out
}

/// Pure arithmetic update of one array element that carries the element's own previous value.
pub(super) fn absorbs_array(e:&Expr,array:LocalId,index:&Expr,effectful:&[bool])->bool {
    fn arr_tree(e:&Expr,effectful:&[bool])->bool {
        use ExprKind::*;
        match &e.kind {
            Index(a,b)=>matches!(a.kind,Local(_))&&pure_int(b),
            Binary(op,a,b)=>matches!(op,BinOp::Add|BinOp::Sub|BinOp::Mul|BinOp::Div)&&arr_tree(a,effectful)&&arr_tree(b,effectful),
            Unary(op,a)=>matches!(op,UnOp::Neg|UnOp::Abs|UnOp::IntToFloat|UnOp::Sqrt)&&arr_tree(a,effectful),
            _=>acc_tree(e,effectful),
        }
    }
    arr_tree(e,effectful)&&super::arrays::absorbs_elem(e,array,index)
}
