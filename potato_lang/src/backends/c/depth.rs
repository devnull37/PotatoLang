//! P8c: bounded-depth recursion. The VM raises a recursion error at a fixed logical depth, which the
//! native code reproduces by passing and comparing a depth counter. That counter makes every recursive
//! call differ from its caller, which blocks GCC's recursive inlining and tail-call transforms. For
//! leaf-recursive functions whose depth is provably bounded by an argument, a second copy without the
//! counter is generated, and the original dispatches to it when `depth + bound` cannot reach the limit.
//! Two shapes are proven:
//!   Counter  base case `if p < k: return`; every self call passes `p - c`, c >= 1.      depth <= (p-k)/cmin + 2
//!   Doubling base case `if p >= len(L): return`, L a list parameter passed on unchanged; every self call
//!            passes `a*p + c`, a >= 2, c >= 1, and p >= 0 on entry.    p_d >= 2^d - 1 and len <= 2^47: depth <= 50
use super::*;

#[derive(Clone,Debug)]
pub(super) enum Bound { Counter{param:usize,base:i64,step:i64}, Doubling{param:usize} }

impl Bound {
    /// C condition (over parameters `l<k>` and the incoming `depth`) under which the unguarded copy cannot
    /// reach the logical recursion limit (the guard trips when depth exceeds 1001).
    pub fn condition(&self)->String {
        match self {
            Bound::Counter{param,base,step}=>format!("(l{p}<INT64_C({b})||(depth<=999&&l{p}<(INT64_C(1)<<40)&&l{p}-INT64_C({b})<=(int64_t)(999-depth)*INT64_C({s})))",p=param,b=base,s=step),
            Bound::Doubling{param}=>format!("(l{p}>=0&&depth<=950)",p=param),
        }
    }
}

fn writes(f:&Function)->Vec<usize> {local_accesses(f).iter().map(|a|a.1).collect()}

/// Linear form a*p + c of an expression over parameter `p`, following single-definition temporaries.
fn linear(e:&Expr,p:LocalId,defs:&HashMap<LocalId,&Expr>,depth:usize)->Option<(i128,i128)> {
    if depth>16 {return None;}
    match &e.kind {
        ExprKind::I64(n)=>Some((0,*n as i128)),
        ExprKind::Local(l)=>if *l==p {Some((1,0))}else{defs.get(l).and_then(|d|linear(d,p,defs,depth+1))},
        ExprKind::Binary(BinOp::Add,a,b)=>{let(x,y)=(linear(a,p,defs,depth+1)?,linear(b,p,defs,depth+1)?);Some((x.0+y.0,x.1+y.1))},
        ExprKind::Binary(BinOp::Sub,a,b)=>{let(x,y)=(linear(a,p,defs,depth+1)?,linear(b,p,defs,depth+1)?);Some((x.0-y.0,x.1-y.1))},
        ExprKind::Binary(BinOp::Mul,a,b)=>{let(x,y)=(linear(a,p,defs,depth+1)?,linear(b,p,defs,depth+1)?);if x.0==0{Some((y.0*x.1,y.1*x.1))}else if y.0==0{Some((x.0*y.1,x.1*y.1))}else{None}},
        _=>None,
    }
}
/// The local an expression is a plain copy of, following single-definition copies.
fn copy_of(e:&Expr,defs:&HashMap<LocalId,&Expr>)->Option<LocalId> {
    let mut cur=match &e.kind {ExprKind::Local(l)=>*l,_=>return None};
    for _ in 0..16 {match defs.get(&cur).map(|d|&d.kind) {Some(ExprKind::Local(n))=>cur=*n,_=>return Some(cur)}}
    None
}

pub(super) fn analyze(f:&Function,id:usize)->Option<Bound> {
    if std::env::var_os("PTL_AOT_NO_DEPTH_BOUND").is_some() {return None;}
    // Single-definition temporaries.
    let w=writes(f);
    let mut defs:HashMap<LocalId,&Expr>=HashMap::new();
    fn collect<'a>(ss:&'a [Stmt],w:&[usize],n_params:usize,defs:&mut HashMap<LocalId,&'a Expr>) {
        for s in ss {match &s.kind {
            StmtKind::Set(l,e) if w[l.0 as usize]==1&&l.0 as usize>=n_params=>{defs.insert(*l,e);},
            StmtKind::If(_,a,b)=>{collect(a,w,n_params,defs);collect(b,w,n_params,defs);},
            StmtKind::While(_,b)|StmtKind::ForRange{body:b,..}=>collect(b,w,n_params,defs),_=>{}
        }}
    }
    collect(&f.body,&w,f.n_params,&mut defs);
    // Leaf recursion: only self calls, no imports; collect the self calls' arguments.
    let mut calls:Vec<Vec<Expr>>=vec![];let mut other=false;
    let mut body=f.body.clone();
    crate::jit::walk::visit_block(&mut body,&mut |e|match &e.kind {
        ExprKind::Call(c,args)=>if c.0 as usize==id {calls.push(args.clone());}else{other=true;},
        ExprKind::CallHost(..)|ExprKind::TensorGet(..)|ExprKind::TensorDim(..)=>other=true,
        _=>{}
    });
    if other||calls.is_empty() {return None;}
    // Candidate guard: a top-level `If(cond, [.., Return], [])` before any other control flow, preceded only by Sets.
    let mut guard=None;
    fn call_free(e:&Expr)->bool {let mut c=e.clone();let mut any=false;crate::jit::walk::visit_block(&mut [Stmt{kind:StmtKind::Expr(c.clone()),line:e.line}],&mut |x|if matches!(x.kind,ExprKind::Call(..)){any=true;});let _=&mut c;!any}
    for s in &f.body {match &s.kind {
        StmtKind::Set(_,e) if call_free(e)=>continue,
        StmtKind::If(c,a,b) if b.is_empty()&&matches!(a.last().map(|s|&s.kind),Some(StmtKind::Return(_))) => {guard=Some(c);break;},
        _=>break,
    }}
    let guard=guard?;
    // Parameters are never reassigned.
    let param_ok=|k:usize|w[k]==0&&f.local_ty(LocalId(k as u32))==Ty::I64;
    // Resolve guard operands.
    let cond=match &guard.kind {ExprKind::Binary(op,a,b)=>(op,a,b),_=>return None};
    // Counter: p < k  (or p <= k).
    for (k,l) in f.locals[..f.n_params].iter().enumerate() {
        if l.ty!=Ty::I64||!param_ok(k) {continue;}
        let p=LocalId(k as u32);
        if copy_of(cond.1,&defs).or(match &cond.1.kind {ExprKind::Local(l)=>Some(*l),_=>None})==Some(p) {
            let literal=match &cond.2.kind {ExprKind::I64(n)=>Some(*n),ExprKind::Local(x)=>defs.get(x).and_then(|d|if let ExprKind::I64(n)=d.kind {Some(n)}else{None}),_=>None};
            if let Some(base)=literal {
                let base_limit=match cond.0 {BinOp::Lt=>Some(base),BinOp::Le=>base.checked_add(1),_=>None};
                if let Some(base)=base_limit {
                    // Every self call passes p - c, c >= 1.
                    let mut step=i128::MAX;let mut ok=true;
                    for args in &calls {
                        match linear(&args[k],p,&defs,0) {Some((1,c)) if c<0=>step=step.min(-c),_=>{ok=false;break}}
                    }
                    // Opt-in: with the counter removed, fib-style recursion loses the GCC call-collapsing that the
                    // counter-carrying shape happens to trigger (measured 21 ms versus ~540 ms for fib(41)).
                    if ok&&step>=1&&step<=1<<20&&std::env::var_os("PTL_AOT_COUNTER_DEPTH").is_some() {return Some(Bound::Counter{param:k,base,step:step as i64});}
                }
            }
        }
        // Doubling: p >= len(L) with L a list parameter forwarded unchanged.
        if matches!(cond.0,BinOp::Ge) && copy_of(cond.1,&defs).or(match &cond.1.kind {ExprKind::Local(l)=>Some(*l),_=>None})==Some(p) {
            let len_of=|e:&Expr|->Option<LocalId> {
                let n=match &e.kind {ExprKind::Local(n)=>*n,_=>return None};
                match defs.get(&n).map(|d|&d.kind) {Some(ExprKind::Len(a))=>copy_of(a,&defs).or(match &a.kind {ExprKind::Local(l)=>Some(*l),_=>None}),_=>None}
            };
            let list=match &cond.2.kind {ExprKind::Len(a)=>copy_of(a,&defs).or(match &a.kind {ExprKind::Local(l)=>Some(*l),_=>None}),_=>len_of(cond.2)};
            if let Some(list)=list {
                let li=list.0 as usize;
                if li<f.n_params&&matches!(f.locals[li].ty,Ty::List(_))&&w[li]==0 {
                    let mut ok=true;
                    for args in &calls {
                        let (a,c)=match linear(&args[k],p,&defs,0) {Some(x)=>x,None=>{ok=false;break}};
                        if a<2||c<1||a>1<<10||c>1<<10 {ok=false;break;}
                        let forwarded=copy_of(&args[li],&defs).or(match &args[li].kind {ExprKind::Local(l)=>Some(*l),_=>None});
                        if forwarded!=Some(list) {ok=false;break;}
                    }
                    if ok {return Some(Bound::Doubling{param:k});}
                }
            }
        }
    }
    None
}
