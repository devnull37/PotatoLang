//! Closed-form elimination of pure integer affine reductions. Runtime endpoint
//! and prefix bounds prove every original checked operation safe before skipping
//! iterations. Execute the final iteration to preserve all loop-local values.
use super::*;
#[derive(Clone,PartialEq)]
enum Symbol { Linear(i128,i128), Acc, Sum(i128,i128), ModSum(i128,i128,i64), Record(Vec<Symbol>) }
fn expr(e:&Expr, values:&HashMap<LocalId,Symbol>, bounds:&mut Vec<(i128,i128)>)->Option<Symbol> {
    use Symbol::*;
    let v=match &e.kind {
        ExprKind::I64(n)=>Linear(0,*n as i128),ExprKind::Local(l)=>values.get(l)?.clone(),
        ExprKind::Record(_,args)=>Record(args.iter().map(|e|expr(e,values,bounds)).collect::<Option<_>>()?),
        ExprKind::Field(e,n)=>{let Record(fields)=expr(e,values,bounds)? else{return None};fields.get(*n as usize)?.clone()},
        ExprKind::Binary(op,a,b)=>{
            let (a,b)=(expr(a,values,bounds)?,expr(b,values,bounds)?);
            match (op,a,b) {
                (BinOp::Add,Acc,Linear(a,b))|(BinOp::Add,Linear(a,b),Acc)=>Sum(a,b),
                (BinOp::Mod,Sum(a,b),Linear(0,m)) if m>0 && i64::try_from(m).is_ok()=>ModSum(a,b,m as i64),
                (BinOp::Add,Linear(a,b),Linear(c,d))=>Linear(a.checked_add(c)?,b.checked_add(d)?),
                (BinOp::Sub,Linear(a,b),Linear(c,d))=>Linear(a.checked_sub(c)?,b.checked_sub(d)?),
                (BinOp::Mul,Linear(a,b),Linear(0,d))|(BinOp::Mul,Linear(0,d),Linear(a,b))=>Linear(a.checked_mul(d)?,b.checked_mul(d)?),
                _=>return None,
            }
        },
        _=>return None,
    };
    if let Linear(a,b)=v {if i64::try_from(a).is_err()||i64::try_from(b).is_err(){return None;}bounds.push((a,b));}
    Some(v)
}
pub(super) struct Reduction { pub local:LocalId, pub initial:i64, pub a:i128, pub b:i128, pub bounds:Vec<(i128,i128)>, pub modulus:Option<i64> }
pub(super) fn reduction(m:&Module,f:&Function,var:LocalId,body:&[Stmt],constants:&HashMap<LocalId,i64>)->Option<Reduction> {
    let mut assigned=HashSet::new();
    let mut defined=HashSet::from([var]);
    let mut carried=HashSet::new();
    for s in body {
        let l=match &s.kind {StmtKind::Set(l,_)=>*l,StmtKind::Assign(p,_) if p.path.is_empty()=>p.local,_=>return None};
        stmt_locals(s,&mut |l,write|if !write&&!defined.contains(&l) {carried.insert(l);});
        defined.insert(l);
        if m.has_rc(f.local_ty(l)){return None;}assigned.insert(l);
    }
    for (&local,&initial) in constants {
        if !assigned.contains(&local)||f.local_ty(local)!=Ty::I64 {continue;}
        let mut values=constants.iter().map(|(l,n)|(*l,Symbol::Linear(0,*n as i128))).collect::<HashMap<_,_>>();
        values.insert(local,Symbol::Acc);values.insert(var,Symbol::Linear(1,0));
        let mut bounds=vec![];let mut valid=true;let mut writes=0;
        for s in body {
            let (l,e)=match &s.kind {StmtKind::Set(l,e)=>(*l,e),StmtKind::Assign(p,e)=>(p.local,e),_=>unreachable!()};
            if let Some(v)=expr(e,&values,&mut bounds) {values.insert(l,v);}else{valid=false;break;}
            if l==local {writes+=1;}
        }
        let invariant=carried.iter().filter(|l|**l!=local).all(|l| {
            constants.get(l).is_some_and(|n|values.get(l)==Some(&Symbol::Linear(0,*n as i128)))
        });
        if valid&&invariant&&writes==1 {
            match values.get(&local) {
                Some(Symbol::Sum(a,b))=>return Some(Reduction {local,initial,a:*a,b:*b,bounds,modulus:None}),
                Some(Symbol::ModSum(a,b,modulus)) if initial>=0&&initial<*modulus&&*a>=0&&*b>=0=>
                    return Some(Reduction {local,initial,a:*a,b:*b,bounds,modulus:Some(*modulus)}),
                _=>{}
            }
        }
    }
    None
}
