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
pub(super) enum Bound { Counter{param:usize,base:i64,step:i64}, Doubling{param:usize,list:usize} }

impl Bound {
    /// C condition (over parameters `l<k>` and the incoming `depth`) under which the unguarded copy cannot
    /// reach the logical recursion limit (the guard trips when depth exceeds 1001).
    pub fn condition(&self)->String {
        match self {
            Bound::Counter{param,base,step}=>format!("(l{p}<INT64_C({b})||(depth<=999&&l{p}<(INT64_C(1)<<40)&&l{p}-INT64_C({b})<=(int64_t)(999-depth)*INT64_C({s})))",p=param,b=base,s=step),
            Bound::Doubling{param,..}=>format!("(l{p}>=0&&depth<=950)",p=param),
        }
    }
}

/// Overflow-proven additive tree-sum specialization for a `Bound::Doubling` leaf-recursive
/// function over a borrowed `list[int]`, where every node visits a disjoint index `0 <= i < len`
/// and combines `list[i]`, self-calls, and small constants via `+`/`-`.
#[derive(Clone,Debug)]
pub(super) struct ProvenAdditive {
    pub list_param: usize,
    pub idx_param: usize,
    pub base_val: i64,
    pub body_expr: String,         // C expression over `data`, `len`, `i`, and `fn{id}p(data, len, ...)`
    /// `(branch, data_coeff, node_const)` when `base_val == 0` and the body is purely additive
    /// over `data[i]` + constants + all `branch` children `branch*i + 1..=branch*i + branch`.
    pub linear_sum: Option<(i64, i64, i64)>,
}

/// Analyze whether a `Bound::Doubling` function is a purely additive int-list reduction with
/// disjoint child subtrees (`a >= 2`, distinct `c` in `1..=a`), so that when `len <= 1e9` and
/// every element lies in `[-2^30, 2^30]`, no integer overflow or out-of-bounds access can occur.
pub(super) fn proven_additive(m: &Module, f: &Function, id: usize, bound: &Bound) -> Option<ProvenAdditive> {
    if std::env::var_os("PTL_AOT_NO_PROVEN_TREE").is_some() { return None; }
    let Bound::Doubling { param: idx_param, list: list_param } = *bound else { return None; };
    if f.n_params != 2 || f.ret != Some(Ty::I64) { return None; }
    let Ty::List(el) = f.locals[list_param].ty else { return None; };
    if m.ty(el) != Ty::I64 { return None; }

    let w = writes(f);
    let mut defs: HashMap<LocalId, &Expr> = HashMap::new();
    for s in &f.body {
        if let StmtKind::Set(l, e) = &s.kind {
            if w[l.0 as usize] == 1 && l.0 as usize >= f.n_params {
                defs.insert(*l, e);
            }
        }
    }
    let idx_id = LocalId(idx_param as u32);
    let list_id = LocalId(list_param as u32);

    // Find the base-case guard and the final straight-line return after it.
    let mut base_val = None;
    let mut ret_expr = None;
    let mut seen_guard = false;
    fn pre_guard_safe(e: &Expr) -> bool {
        let mut ok = true;
        crate::jit::walk::visit_block(
            &mut [Stmt { kind: StmtKind::Expr(e.clone()), line: e.line }],
            &mut |x| if matches!(x.kind, ExprKind::Call(..) | ExprKind::CallHost(..) | ExprKind::Index(..)) { ok = false; },
        );
        ok
    }
    for s in &f.body {
        match &s.kind {
            StmtKind::Set(_, e) => {
                if !seen_guard && !pre_guard_safe(e) { return None; }
                continue;
            }
            StmtKind::If(_, a, b) if !seen_guard && b.is_empty() => {
                let Some(Stmt { kind: StmtKind::Return(Some(re)), .. }) = a.last() else { return None; };
                if a.len() > 1 && a[..a.len()-1].iter().any(|s| !matches!(s.kind, StmtKind::Set(..))) { return None; }
                let ExprKind::I64(c0) = re.kind else { return None; };
                if c0.abs() > 1024 { return None; }
                base_val = Some(c0);
                seen_guard = true;
            }
            StmtKind::Return(Some(e)) if seen_guard => {
                ret_expr = Some(e);
                break;
            }
            _ => return None,
        }
    }
    let (base_val, ret_expr) = (base_val?, ret_expr?);

    // Walk ret_expr, resolving single-def temporaries, checking only +, -, data[i], small consts, and self-calls.
    let mut children: Vec<(i64, i64)> = vec![];
    let mut ops = 0usize;
    let mut all_add = true;
    let mut data_count = 0i64;
    let mut const_sum = 0i64;
    fn emit_pure(
        e: &Expr,
        id: usize,
        list_id: LocalId,
        idx_id: LocalId,
        list_param: usize,
        idx_param: usize,
        defs: &HashMap<LocalId, &Expr>,
        children: &mut Vec<(i64, i64)>,
        ops: &mut usize,
        all_add: &mut bool,
        data_count: &mut i64,
        const_sum: &mut i64,
        depth: usize,
    ) -> Option<String> {
        if depth > 24 || *ops > 16 { return None; }
        match &e.kind {
            ExprKind::I64(n) if n.abs() <= 1024 => {
                *const_sum = const_sum.saturating_add(*n);
                Some(format!("INT64_C({n})"))
            }
            ExprKind::Local(l) => {
                let d = defs.get(l)?;
                emit_pure(d, id, list_id, idx_id, list_param, idx_param, defs, children, ops, all_add, data_count, const_sum, depth + 1)
            }
            ExprKind::Index(a, b) => {
                let al = copy_of(a, defs).or(match &a.kind { ExprKind::Local(l) => Some(*l), _ => None })?;
                let bl = copy_of(b, defs).or(match &b.kind { ExprKind::Local(l) => Some(*l), _ => None })?;
                if al == list_id && bl == idx_id {
                    *data_count += 1;
                    Some("data[i]".into())
                } else { None }
            }
            ExprKind::Call(c, args) if c.0 as usize == id && args.len() == 2 => {
                let fl = copy_of(&args[list_param], defs).or(match &args[list_param].kind { ExprKind::Local(l) => Some(*l), _ => None })?;
                if fl != list_id { return None; }
                let (a, c_off) = linear(&args[idx_param], idx_id, defs, 0)?;
                if a < 2 || a > 16 || c_off < 1 || c_off > a { return None; }
                let (a, c_off) = (a as i64, c_off as i64);
                children.push((a, c_off));
                *ops += 1;
                Some(format!("fn{id}p(data,len,i*INT64_C({a})+INT64_C({c_off}))"))
            }
            ExprKind::Binary(op @ (BinOp::Add | BinOp::Sub), a, b) => {
                *ops += 1;
                if *op == BinOp::Sub { *all_add = false; }
                let x = emit_pure(a, id, list_id, idx_id, list_param, idx_param, defs, children, ops, all_add, data_count, const_sum, depth + 1)?;
                let y = emit_pure(b, id, list_id, idx_id, list_param, idx_param, defs, children, ops, all_add, data_count, const_sum, depth + 1)?;
                Some(format!("({x}{}{y})", if *op == BinOp::Add { "+" } else { "-" }))
            }
            _ => None,
        }
    }
    let body_expr = emit_pure(
        ret_expr, id, list_id, idx_id, list_param, idx_param, &defs,
        &mut children, &mut ops, &mut all_add, &mut data_count, &mut const_sum, 0,
    )?;
    if children.is_empty() { return None; }
    // All children must share the same branching factor `a` and have distinct offsets `c` in `1..=a`
    // so that every subtree visits strictly disjoint indices in `0..len`.
    let branch = children[0].0;
    let mut seen_c = HashSet::new();
    for &(a, c_off) in &children {
        if a != branch || !seen_c.insert(c_off) { return None; }
    }
    let linear_sum = if base_val == 0
        && all_add
        && children.len() as i64 == branch
        && (0..=4).contains(&data_count)
        && const_sum.abs() <= 1024
    {
        Some((branch, data_count, const_sum))
    } else {
        None
    };
    Some(ProvenAdditive { list_param, idx_param, base_val, body_expr, linear_sum })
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
                    if ok {return Some(Bound::Doubling{param:k,list:li});}
                }
            }
        }
    }
    None
}
