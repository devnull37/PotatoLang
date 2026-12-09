//! Prove short monotone while loops terminate without polling deferred flags.
use super::*;
#[derive(Clone,Copy,PartialEq)]
enum V { Counter, Int(i64), Bool(Option<bool>,Option<i64>), Other }
fn limit(a:Option<i64>,b:Option<i64>)->Option<i64> {match(a,b){(Some(a),Some(b))=>Some(a.min(b)),(a,b)=>a.or(b)}}
fn eval(e:&Expr,env:&HashMap<LocalId,V>)->V {
    match &e.kind {
        ExprKind::Local(l)=>env.get(l).copied().unwrap_or(V::Other),ExprKind::I64(n)=>V::Int(*n),ExprKind::Bool(b)=>V::Bool(Some(*b),None),
        ExprKind::Unary(UnOp::Not,e)=>if let V::Bool(b,_)=eval(e,env){V::Bool(b.map(|b|!b),None)}else{V::Other},
        ExprKind::Binary(BinOp::Lt,a,b) if eval(a,env)==V::Counter=>if let V::Int(n)=eval(b,env){V::Bool(None,Some(n))}else{V::Other},
        ExprKind::Binary(op,_,_) if op.is_compare()=>V::Bool(None,None),_=>V::Other,
    }
}
fn merge(a:V,b:V)->V {
    if a==b{return a;}
    match(a,b){
        (V::Bool(Some(false),_),V::Bool(v,l))|(V::Bool(v,l),V::Bool(Some(false),_))=>V::Bool(if v==Some(false){v}else{None},l),
        (V::Bool(_,Some(a)),V::Bool(_,Some(b)))=>V::Bool(None,Some(a.max(b))),
        (V::Bool(..),V::Bool(..))=>V::Bool(None,None),_=>V::Other,
    }
}
fn block(ss:&[Stmt],env:&mut HashMap<LocalId,V>,guard:Option<i64>,mandatory:bool,found:&mut Option<i64>) {
    for s in ss {match &s.kind {
        StmtKind::Set(l,e)|StmtKind::Assign(Place {local:l,path:_,},e)=>{
            let mut v=eval(e,env);if let V::Bool(b,l)=v {v=V::Bool(b,limit(l,guard));}env.insert(*l,v);
        },
        StmtKind::If(e,a,b)=>{
            if mandatory&&b.is_empty()&&a.len()==1&&matches!(a[0].kind,StmtKind::Break) {
                if let ExprKind::Unary(UnOp::Not,e)=&e.kind {if let V::Bool(_,Some(n))=eval(e,env){*found=limit(*found,Some(n));}}
            }
            let (known,l)=if let V::Bool(v,l)=eval(e,env){(v,l)}else{(None,None)};
            if known==Some(true){block(a,env,limit(guard,l),mandatory,found);}
            else if known==Some(false){block(b,env,guard,mandatory,found);}
            else {
                let mut yes=env.clone();let mut no=env.clone();
                if let ExprKind::Local(k)=e.kind {yes.insert(k,V::Bool(Some(true),l));no.insert(k,V::Bool(Some(false),None));}
                block(a,&mut yes,limit(guard,l),false,found);block(b,&mut no,guard,false,found);
                for k in yes.keys().chain(no.keys()) {env.insert(*k,merge(yes.get(k).copied().unwrap_or(V::Other),no.get(k).copied().unwrap_or(V::Other)));}
            }
        },_=>()
    }}
}
pub(super) fn short(g:&Gen<'_>,condition:&Expr,body:&[Stmt])->Option<(LocalId,i64,i64)> {
    if !matches!(condition.kind,ExprKind::Bool(true)){return None;}
    let Some(Stmt {kind:StmtKind::Assign(p,Expr {kind:ExprKind::Binary(BinOp::Add,a,b),..}),..})=body.last() else{return None};
    if !p.path.is_empty()||!matches!(a.kind,ExprKind::Local(l) if l==p.local)||!matches!(b.kind,ExprKind::I64(1)){return None;}
    let Some(initial)=g.ints.get(&p.local).copied() else{return None};
    let mut writes=0;let mut safe=true;
    for s in body {stmt_locals(s,&mut |l,write|if l==p.local&&write {writes+=1;});}
    fn control(ss:&[Stmt],safe:&mut bool) {for s in ss {match &s.kind {
        StmtKind::Continue|StmtKind::While(..)|StmtKind::ForRange{..}=>*safe=false,
        StmtKind::If(_,a,b)=>{control(a,safe);control(b,safe);},_=>()
    }}}
    control(body,&mut safe);if !safe||writes!=1{return None;}
    let mut env=g.ints.iter().map(|(l,n)|(*l,V::Int(*n))).collect::<HashMap<_,_>>();env.insert(p.local,V::Counter);
    let mut bound=None;block(body,&mut env,None,true,&mut bound);
    bound.filter(|n|*n>initial&&(*n as i128-initial as i128)<=1024).map(|n|(p.local,initial,n))
}
