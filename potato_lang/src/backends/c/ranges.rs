//! Guarded small-input intervals. The guard is loop invariant, allowing GCC to
//! unswitch into ordinary arithmetic while the generic path remains checked.
use super::*;
#[derive(Clone,Copy)]
pub(super) struct Range(pub i128,pub i128);
impl Range {
    pub fn valid(self)->Option<Self> {(self.0>=i64::MIN as i128&&self.1<=i64::MAX as i128).then_some(self)}
}
pub(super) fn expr(g:&Gen<'_>,e:&Expr)->Option<Range> {
    use ExprKind::*;
    let r=match &e.kind {
        I64(n)=>Range(*n as i128,*n as i128),Local(l)=>*g.ranges.get(l)?,
        Len(e)=>*g.sizes.get(&g.local(e)?)?,
        Unary(UnOp::Neg,e)=>{let Range(a,b)=expr(g,e)?;Range(-b,-a)},
        Binary(BinOp::Mod,_,b)=>{let Range(a,b)=expr(g,b)?;if a!=b||a<=0{return std::option::Option::None;}Range(0,a-1)},
        Binary(op,a,b)=>{
            let (Range(a,b),Range(c,d))=(expr(g,a)?,expr(g,b)?);
            match op {
                BinOp::Add=>Range(a+c,b+d),BinOp::Sub=>Range(a-d,b-c),
                BinOp::Mul=>{let values=[a*c,a*d,b*c,b*d];Range(*values.iter().min()?,*values.iter().max()?)},
                BinOp::FloorDiv if c==d&&c>0=>Range(a.div_euclid(c),b.div_euclid(c)),
                _=>return std::option::Option::None,
            }
        },_=>return std::option::Option::None,
    };
    r.valid()
}
pub(super) fn guard(f:&Function)->String {
    let tests=f.locals[..f.n_params].iter().enumerate().filter_map(|(k,l)|match l.ty {
        Ty::I64=>Some(format!("(l{k}>=0&&l{k}<=INT64_C(1000000000))")),
        Ty::List(_)=>Some(format!("(l{k}->len<=INT64_C(1000000000))")),_=>None,
    }).collect::<Vec<_>>();
    if tests.is_empty(){"true".into()}else{tests.join("&&")}
}
pub(super) fn mod_invariants(g:&Gen<'_>,body:&[Stmt])->Vec<(LocalId,Range)> {
    let mut found:Vec<(LocalId,Range)>=body.iter().filter_map(|s|match &s.kind {
        StmtKind::Set(l,e)=>if matches!(e.kind,ExprKind::Binary(BinOp::Mod,..)){expr(g,e).map(|r|(*l,r))}else{None},
        StmtKind::Assign(p,e) if p.path.is_empty()=>if matches!(e.kind,ExprKind::Binary(BinOp::Mod,..)){expr(g,e).map(|r|(p.local,r))}else{None},_=>None,
    }).collect();
    // The lowering stores a remainder in a temporary and then copies it: `t = a % m; x = t`.
    let copies:Vec<(LocalId,Range)>=body.iter().filter_map(|s|match &s.kind {
        StmtKind::Set(l,Expr{kind:ExprKind::Local(x),..})=>found.iter().find(|(k,_)|k==x).map(|(_,r)|(*l,*r)),
        StmtKind::Assign(p,Expr{kind:ExprKind::Local(x),..}) if p.path.is_empty()=>found.iter().find(|(k,_)|k==x).map(|(_,r)|(p.local,*r)),
        _=>None,
    }).collect();
    found.extend(copies);
    found.into_iter()
    // Exactly one write in the loop, and the invariant also holds on entry (or the local is set before any read).
    .filter(|(l,_)|{let mut writes=0;for s in body{stmt_locals(s,&mut |k,w|if k==*l&&w{writes+=1;});}writes==1})
    .filter(|(l,r)|g.ranges.get(l).is_some_and(|before|before.0>=r.0&&before.1<=r.1)||!used_before_set(*l,body))
    .collect()
}

/// True when the loop body reads `l` before its first unconditional whole-local write.
fn used_before_set(l:LocalId,body:&[Stmt])->bool {
    for s in body {
        let mut read=false;let mut write=false;
        match &s.kind {
            StmtKind::Set(w,e)=>{expr_locals(e,&mut |k,_|if k==l{read=true;});write=*w==l;},
            StmtKind::Assign(p,e) if p.path.is_empty()=>{expr_locals(e,&mut |k,_|if k==l{read=true;});write=p.local==l;},
            _=>stmt_locals(s,&mut |k,w|if k==l&&!w{read=true;}),
        }
        if read {return true;}
        if write {return false;}
    }
    false
}
