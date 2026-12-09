//! P8c: undo the lowering's boolean-temporary encoding of short-circuit conditions so that
//! guards (`if i >= len(xs): return`) are visible as ordinary conditions, and join points do
//! not discard bounds/range facts.
//!   Set(t, true); If(t, B; Set(t, X), [])   ==>  B; Set(t, X)         (t is known true; B never reads t)
//!   Set(t, X);    If(t, A, E)               ==>  If(X, A, E)          (t written and read exactly once)
//! X is evaluated at the same point relative to every effect as before.
use super::*;

fn contains_exit(ss:&[Stmt])->bool {
    ss.iter().any(|s|match &s.kind {
        StmtKind::Break|StmtKind::Continue|StmtKind::Return(_)=>true,
        StmtKind::If(_,a,b)=>contains_exit(a)||contains_exit(b),
        StmtKind::While(_,b)|StmtKind::ForRange{body:b,..}=>contains_exit(b),
        _=>false,
    })
}
fn reads(ss:&[Stmt],t:LocalId)->usize {
    let mut n=0;for s in ss {stmt_locals(s,&mut |l,w|if l==t&&!w{n+=1;});}n
}

fn pass(f:&Function,ss:Vec<Stmt>,access:&[(usize,usize)],changed:&mut bool)->Vec<Stmt> {
    // Recurse first so inner temporaries are removed before the outer pattern is matched.
    let ss:Vec<Stmt>=ss.into_iter().map(|mut s|{
        match &mut s.kind {
            StmtKind::If(_,a,b)=>{*a=pass(f,std::mem::take(a),access,changed);*b=pass(f,std::mem::take(b),access,changed);},
            StmtKind::While(_,b)|StmtKind::ForRange{body:b,..}=>{*b=pass(f,std::mem::take(b),access,changed);},
            _=>{}
        }
        s
    }).collect();
    let mut out:Vec<Stmt>=Vec::with_capacity(ss.len());
    let mut iter=ss.into_iter().peekable();
    while let Some(s)=iter.next() {
        // Pattern 1: Set(t, true); If(t, B, []) where B ends by setting t.
        if let StmtKind::Set(t,Expr{kind:ExprKind::Bool(true),..})=&s.kind {
            let t=*t;
            if f.local_ty(t)==Ty::Bool&&t.0 as usize>=f.n_params {
                if let Some(Stmt{kind:StmtKind::If(Expr{kind:ExprKind::Local(c),..},b,e),..})=iter.peek() {
                    if *c==t&&e.is_empty()&&!b.is_empty() {
                        if let StmtKind::Set(w,_)=&b.last().unwrap().kind {
                            // B (including the final X) must not read t, and must always fall through.
                            if *w==t&&reads(b,t)==0&&!contains_exit(b) {
                                let Some(Stmt{kind:StmtKind::If(_,b,_),..})=iter.next() else{unreachable!()};
                                out.extend(b);*changed=true;continue;
                            }
                        }
                    }
                }
            }
        }
        // Pattern 2: Set(t, X); If(t, A, E) with t read exactly once.
        if let StmtKind::Set(t,_)=&s.kind {
            let t=*t;
            if f.local_ty(t)==Ty::Bool&&t.0 as usize>=f.n_params&&access[t.0 as usize]==(1,1) {
                if let Some(Stmt{kind:StmtKind::If(Expr{kind:ExprKind::Local(c),..},a,e),..})=iter.peek() {
                    if *c==t&&reads(a,t)==0&&reads(e,t)==0 {
                        let StmtKind::Set(_,x)=s.kind else{unreachable!()};
                        let Some(Stmt{kind:StmtKind::If(_,a,e),line})=iter.next() else{unreachable!()};
                        out.push(Stmt{kind:StmtKind::If(x,a,e),line});*changed=true;continue;
                    }
                }
            }
        }
        out.push(s);
    }
    out
}

/// Returns the function with temporaries removed. Locals are unchanged (dead ones are never emitted).
pub(super) fn function(f:&Function)->Function {
    if std::env::var_os("PTL_AOT_NO_NORMALIZE").is_some() {return f.clone();}
    let mut f=f.clone();
    for _ in 0..8 {
        let access=local_accesses(&f);
        let mut changed=false;
        let body=std::mem::take(&mut f.body);
        f.body=pass(&f.clone(),body,&access,&mut changed);
        if !changed {break;}
    }
    f
}
