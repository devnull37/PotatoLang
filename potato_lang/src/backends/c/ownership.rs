//! C-only borrowed parameters and aliases. The caller keeps the owner alive;
//! returning a borrowed value still copies it, and writable callees still own args.
use super::*;
pub(super) fn borrowed(m: &Module, f: &Function) -> HashSet<LocalId> {
    let accesses=local_accesses(f);
    let mut result=(0..f.n_params).filter(|k|m.has_rc(f.locals[*k].ty)&&accesses[*k].1==0)
        .map(|k|LocalId(k as u32)).collect::<HashSet<_>>();
    fn aliases(ss: &[Stmt], edges: &mut Vec<(LocalId,LocalId)>) {
        for s in ss {match &s.kind {
            StmtKind::Set(a,Expr {kind:ExprKind::Local(b),..})=>edges.push((*a,*b)),
            StmtKind::If(_,a,b)=>{aliases(a,edges);aliases(b,edges);},
            StmtKind::While(_,b)|StmtKind::ForRange {body:b,..}=>aliases(b,edges),_=>()
        }}
    }
    let mut edges=vec![];aliases(&f.body,&mut edges);
    // Lowering introduces snapshot temporaries for reads. Borrow those when
    // their entire lifetime precedes the next write to the owning binding.
    fn views(ss:&[Stmt],f:&Function,accesses:&[(usize,usize)],result:&mut HashSet<LocalId>) {
        for (definition,s) in ss.iter().enumerate() {
            if let StmtKind::Set(a,Expr {kind:ExprKind::Local(b),..})=&s.kind {
                if f.locals[a.0 as usize].name.starts_with("$tmp")&&accesses[a.0 as usize].1==1 {
                    let mut uses=0;let mut last=definition;
                    for (n,s) in ss.iter().enumerate() {stmt_locals(s,&mut |l,write|if l==*a&&!write {uses+=1;last=n;});}
                    let safe=uses>0&&uses==accesses[a.0 as usize].0&&last>definition&&ss[definition+1..=last].iter().enumerate().all(|(n,s)| {
                        let mut changes=false;stmt_locals(s,&mut |l,write|if l==*b&&write {changes=true;});
                        !changes||(definition+1+n==last&&matches!(&s.kind,StmtKind::Assign(p,_) if p.local==*b&&!p.path.is_empty()))
                    });
                    if safe {result.insert(*a);}
                }
            }
            match &s.kind {StmtKind::If(_,a,b)=>{views(a,f,accesses,result);views(b,f,accesses,result);},
                StmtKind::While(_,b)|StmtKind::ForRange {body:b,..}=>views(b,f,accesses,result),_=>()}
        }
    }
    views(&f.body,f,&accesses,&mut result);
    loop {let old=result.len();for (a,b) in &edges {
        if accesses[a.0 as usize].1==1&&result.contains(b) {result.insert(*a);}
    }if result.len()==old {break;}}
    result
}
pub(super) fn owners(f:&Function,borrowed:&HashSet<LocalId>)->HashSet<LocalId> {
    let mut result=HashSet::new();let mut body=f.body.clone();
    fn visit(ss:&[Stmt],borrowed:&HashSet<LocalId>,result:&mut HashSet<LocalId>) {
        for s in ss {match &s.kind {
            StmtKind::Set(a,Expr {kind:ExprKind::Local(b),..}) if borrowed.contains(a)&&!borrowed.contains(b)=>{result.insert(*b);},
            StmtKind::If(_,a,b)=>{visit(a,borrowed,result);visit(b,borrowed,result);},
            StmtKind::While(_,b)|StmtKind::ForRange {body:b,..}=>visit(b,borrowed,result),_=>()
        }}
    }
    visit(&mut body,borrowed,&mut result);result
}
