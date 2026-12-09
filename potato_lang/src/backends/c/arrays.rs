//! P8c: fixed-length scalar lists that never escape become plain C arrays.
//! A candidate local is built only by `[a, b, ...]` or `[v] * N` (constant N),
//! and is otherwise used only through `xs[i]`, `len(xs)` and `xs[i] = v`.
//! It is never aliased, passed, returned, grown or shrunk, so it has exactly one
//! owner and no copy-on-write or reference counting is needed.
use super::*;
pub(super) const LIMIT:usize=64;

#[derive(Default)]
struct Info { sets:Vec<usize>, bad:bool, shapes:Vec<usize> }

fn constant_length(e:&Expr)->Option<usize> {
    match &e.kind {
        ExprKind::List(_,args) if (1..=LIMIT).contains(&args.len())=>Some(args.len()),
        ExprKind::ListRepeat(_,_,n) => match n.kind {ExprKind::I64(n) if (1..=LIMIT as i64).contains(&n)=>Some(n as usize),_=>None},
        _=>None,
    }
}

fn walk_expr(e:&Expr,cands:&HashMap<LocalId,Info>,bad:&mut HashSet<LocalId>) {
    use ExprKind::*;
    let direct=|a:&Expr|->bool {matches!(a.kind,Local(l) if cands.contains_key(&l))};
    match &e.kind {
        Local(l)=>{if cands.contains_key(l){bad.insert(*l);}},
        Index(a,b)=>{if !direct(a){walk_expr(a,cands,bad);}walk_expr(b,cands,bad);},
        Len(a)=>{if !direct(a){walk_expr(a,cands,bad);}},
        Unary(_,a)|Some(_,a)|IsNone(a)|Unwrap(a)|Field(a,_)=>walk_expr(a,cands,bad),
        Binary(_,a,b)|ListRepeat(_,a,b)|TensorDim(a,b)=>{walk_expr(a,cands,bad);walk_expr(b,cands,bad);},
        Cond(c,a,b)=>{walk_expr(c,cands,bad);walk_expr(a,cands,bad);walk_expr(b,cands,bad);},
        Call(_,args)|CallHost(_,args)|Record(_,args)|List(_,args)=>for a in args{walk_expr(a,cands,bad);},
        TensorGet(a,ix)=>{walk_expr(a,cands,bad);for k in ix{walk_expr(k,cands,bad);}},
        I64(_)|F64(_)|Bool(_)|NoneOf(_)|Static(..)=>{}
    }
}

fn walk_block(ss:&[Stmt],cands:&mut HashMap<LocalId,Info>,bad:&mut HashSet<LocalId>) {
    for s in ss {match &s.kind {
        StmtKind::Set(l,e)=>{
            if let Some(info)=cands.get_mut(l) {
                match constant_length(e) {Some(n)=>{info.shapes.push(n);info.sets.push(0);},None=>info.bad=true}
                // The initializer's own element expressions may read other candidates.
                match &e.kind {
                    ExprKind::List(_,args)=>for a in args{walk_expr(a,cands,bad);},
                    ExprKind::ListRepeat(_,a,n)=>{walk_expr(a,cands,bad);walk_expr(n,cands,bad);},
                    _=>walk_expr(e,cands,bad),
                }
            }else{walk_expr(e,cands,bad);}
        },
        StmtKind::Assign(p,e)=>{
            walk_expr(e,cands,bad);
            if cands.contains_key(&p.local) {
                if p.path.len()!=1||!matches!(p.path[0],PlaceElem::Index(_)) {bad.insert(p.local);}
            }
            for el in &p.path {if let PlaceElem::Index(i)=el {walk_expr(i,cands,bad);}}
        },
        StmtKind::Push(p,e)=>{walk_expr(e,cands,bad);bad.insert(p.local);for el in &p.path {if let PlaceElem::Index(i)=el {walk_expr(i,cands,bad);}}},
        StmtKind::Pop(p,_)=>{bad.insert(p.local);for el in &p.path {if let PlaceElem::Index(i)=el {walk_expr(i,cands,bad);}}},
        StmtKind::Expr(e)=>walk_expr(e,cands,bad),
        StmtKind::Return(Some(e))=>walk_expr(e,cands,bad),
        StmtKind::If(e,a,b)=>{walk_expr(e,cands,bad);walk_block(a,cands,bad);walk_block(b,cands,bad);},
        StmtKind::While(e,b)=>{walk_expr(e,cands,bad);walk_block(b,cands,bad);},
        StmtKind::ForRange{var,start,end,step,body}=>{
            bad.insert(*var);walk_expr(start,cands,bad);walk_expr(end,cands,bad);
            if let Some(e)=step{walk_expr(e,cands,bad);}walk_block(body,cands,bad);
        },
        StmtKind::Break|StmtKind::Continue|StmtKind::Return(None)=>{}
    }}
}

pub(super) fn promotable(m:&Module,f:&Function,borrowed:&HashSet<LocalId>)->HashMap<LocalId,usize> {
    if std::env::var_os("PTL_AOT_NO_ARRAYS").is_some() {return HashMap::new();}
    let mut cands=HashMap::new();
    for (k,l) in f.locals.iter().enumerate().skip(f.n_params) {
        if let Ty::List(el)=l.ty {
            if matches!(m.ty(el),Ty::I64|Ty::F64|Ty::Bool)&&!borrowed.contains(&LocalId(k as u32)) {cands.insert(LocalId(k as u32),Info::default());}
        }
    }
    if cands.is_empty() {return HashMap::new();}
    let mut bad=HashSet::new();
    walk_block(&f.body,&mut cands,&mut bad);
    cands.into_iter().filter_map(|(l,i)|{
        let n=*i.shapes.first()?;
        (!i.bad&&!bad.contains(&l)&&i.shapes.iter().all(|s|*s==n)).then_some((l,n))
    }).collect()
}

/// Same simple index in both places: `v[i] = v[i] + ...` is a read-modify-write of one element.
fn same_index(a:&Expr,b:&Expr)->bool {
    match(&a.kind,&b.kind){(ExprKind::Local(x),ExprKind::Local(y))=>x==y,(ExprKind::I64(x),ExprKind::I64(y))=>x==y,_=>false}
}
pub(super) fn absorbs_elem(e:&Expr,array:LocalId,index:&Expr)->bool {
    use ExprKind::*;
    match &e.kind {
        Index(a,j)=>matches!(a.kind,Local(l) if l==array)&&same_index(j,index),
        Binary(BinOp::Add|BinOp::Sub|BinOp::Mul,a,b)=>absorbs_elem(a,array,index)||absorbs_elem(b,array,index),
        Binary(BinOp::Div,a,_)=>absorbs_elem(a,array,index),
        Unary(UnOp::Neg|UnOp::Abs|UnOp::Sqrt,a)=>absorbs_elem(a,array,index),
        _=>false,
    }
}
/// Float arrays whose elements are only ever updated read-modify-write with an absorbing operation never
/// lose a pending NaN/Inf, so their stores need no check: the elements are scanned before every effect and
/// at function exit, and read where a value reaches a non-propagating use.
pub(super) fn lazy_arrays(m:&Module,f:&Function,arrays:&HashMap<LocalId,usize>,effectful:&[bool])->HashSet<LocalId> {
    if std::env::var_os("PTL_AOT_NO_LAZY_ARRAYS").is_some() {return HashSet::new();}
    let mut ok:HashSet<LocalId>=arrays.keys().copied().filter(|l|{let Ty::List(el)=f.local_ty(*l) else{return false};m.ty(el)==Ty::F64}).collect();
    fn walk(ss:&[Stmt],depth:usize,ok:&mut HashSet<LocalId>,sets:&mut HashMap<LocalId,usize>,effectful:&[bool]) {
        for s in ss {match &s.kind {
            StmtKind::Set(l,_)=>{if ok.contains(l){if depth>0{ok.remove(l);}*sets.entry(*l).or_insert(0)+=1;}},
            StmtKind::Assign(p,e)=>{
                if ok.contains(&p.local) {
                    let good=match p.path.first() {Some(PlaceElem::Index(ie))=>lazy::absorbs_array(e,p.local,ie,effectful),_=>false};
                    if !good {ok.remove(&p.local);}
                }
            },
            StmtKind::If(_,a,b)=>{walk(a,depth,ok,sets,effectful);walk(b,depth,ok,sets,effectful);},
            StmtKind::While(_,b)|StmtKind::ForRange{body:b,..}=>walk(b,depth+1,ok,sets,effectful),
            _=>{}
        }}
    }
    let mut sets=HashMap::new();
    walk(&f.body,0,&mut ok,&mut sets,effectful);
    ok.retain(|l|sets.get(l)==Some(&1));
    ok
}
