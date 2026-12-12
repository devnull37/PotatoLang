//! Conservative successful-path integer intervals, before CLIF lowering.
//!
//! A checked operation narrows its result only on the path where its check
//! succeeds. Loop heads use widening, never the first iteration's values.
//! OSR snapshots obey the same invariants: cold code executes the same guards.
use crate::ir::*;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Range { pub lo: i64, pub hi: i64 }
impl Range {
    pub const FULL: Self = Self { lo: i64::MIN, hi: i64::MAX };
    pub(crate) fn point(n: i64) -> Self { Self { lo: n, hi: n } }
    fn join(self, b: Self) -> Self { Self { lo: self.lo.min(b.lo), hi: self.hi.max(b.hi) } }
    fn widen(self, b: Self) -> Self {
        Self { lo: if b.lo < self.lo { i64::MIN } else { self.lo },
               hi: if b.hi > self.hi { i64::MAX } else { self.hi } }
    }
    pub fn arithmetic(self, op: BinOp, b: Self) -> (i128, i128) {
        let (a, z, b, y) = (self.lo as i128, self.hi as i128, b.lo as i128, b.hi as i128);
        match op {
            BinOp::Add => (a + b, z + y),
            BinOp::Sub => (a - y, z - b),
            BinOp::Mul => {
                let xs = [a * b, a * y, z * b, z * y];
                (*xs.iter().min().unwrap(), *xs.iter().max().unwrap())
            }
            _ => (i64::MIN as i128, i64::MAX as i128),
        }
    }
    pub fn safe(self, op: BinOp, b: Self) -> bool {
        let (lo, hi) = self.arithmetic(op, b);
        lo >= i64::MIN as i128 && hi <= i64::MAX as i128
    }
    /// Python `a % b` (the sign of the divisor), on the path where `b != 0`.
    pub fn modulo(a: Self, b: Self) -> Self {
        if b.lo > 0 {
            // [0, b.hi - 1]; a non-negative dividend below every divisor is unchanged.
            if a.lo >= 0 && a.hi < b.lo { a } else { Self { lo: 0, hi: if a.lo >= 0 { a.hi.min(b.hi - 1) } else { b.hi - 1 } } }
        } else if b.hi < 0 {
            Self { lo: b.lo + 1, hi: 0 }
        } else {
            Self::FULL
        }
    }
    /// Python `a // b` (rounds toward negative infinity) for positive divisors.
    pub fn floordiv(a: Self, b: Self) -> Self {
        if b.lo <= 0 {
            return Self::FULL;
        }
        // Monotonic in `a` for a fixed positive `b`, and in `b` for a fixed sign of `a`.
        let qs = [a.lo.div_euclid(b.lo), a.lo.div_euclid(b.hi), a.hi.div_euclid(b.lo), a.hi.div_euclid(b.hi)];
        Self { lo: *qs.iter().min().unwrap(), hi: *qs.iter().max().unwrap() }
    }
    /// `a & b`: a non-negative operand bounds the result.
    pub fn bitand(a: Self, b: Self) -> Self {
        match (a.lo >= 0, b.lo >= 0) {
            (true, true) => Self { lo: 0, hi: a.hi.min(b.hi) },
            (true, false) => Self { lo: 0, hi: a.hi },
            (false, true) => Self { lo: 0, hi: b.hi },
            (false, false) => Self::FULL,
        }
    }
    fn result(self, op: BinOp, b: Self) -> Self {
        let (lo, hi) = self.arithmetic(op, b);
        let (lo, hi) = (lo.max(i64::MIN as i128), hi.min(i64::MAX as i128));
        if lo > hi { Self::FULL } else { Self { lo: lo as i64, hi: hi as i64 } }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Val { Int(Range), ListLen(Range), Fields(Vec<Val>), Other }
impl Val {
    fn range(&self) -> Range { if let Self::Int(r) = self { *r } else { Range::FULL } }
    fn merge(&self, b: &Self, widen: bool) -> Self {
        match (self, b) {
            (Self::Int(a), Self::Int(b)) => Self::Int(if widen { a.widen(*b) } else { a.join(*b) }),
            (Self::ListLen(a), Self::ListLen(b)) => Self::ListLen(if widen { a.widen(*b) } else { a.join(*b) }),
            (Self::Fields(a), Self::Fields(b)) if a.len() == b.len() =>
                Self::Fields(a.iter().zip(b).map(|(a, b)| a.merge(b, widen)).collect()),
            _ => Self::Other,
        }
    }
}
#[derive(Clone)]
struct Flow { vals: Vec<Val>, predicates: HashMap<LocalId, Expr>, aliases: HashMap<LocalId, LocalId> }
impl Flow {
    fn root(&self, mut l: LocalId) -> LocalId {
        for _ in 0..32 { match self.aliases.get(&l) { Some(r)=>l=*r,None=>break } }
        l
    }
    fn invalidate(&mut self, l: LocalId) {
        self.predicates.retain(|_, e| !uses(e, l));
        self.predicates.remove(&l);
        self.aliases.retain(|a,b| *a!=l && *b!=l);
    }
    fn write(&mut self, l: LocalId, v: Val) {
        self.vals[l.0 as usize] = v;
        // A saved comparison cannot narrow a subsequently changed operand.
        self.invalidate(l);
    }
    fn copy(&mut self, l: LocalId, e: &Expr) {
        if let ExprKind::Local(r)=e.kind {
            let r=self.root(r);
            if l!=r { self.aliases.insert(l,r); }
        }
    }
    fn merge(&self, b: &Self, widen: bool) -> Self {
        Self { vals: self.vals.iter().zip(&b.vals).map(|(a,b)| a.merge(b, widen)).collect(),
               predicates: HashMap::new(), aliases: HashMap::new() }
    }
}
fn uses(e: &Expr, l: LocalId) -> bool {
    match &e.kind {
        ExprKind::Local(a) => *a == l,
        ExprKind::Unary(_, a) => uses(a, l),
        ExprKind::Binary(_, a, b) => uses(a, l) || uses(b, l),
        _ => true, // Only retain simple comparisons and boolean predicates.
    }
}
fn unknown(m: &Module, t: Ty, zero: bool) -> Val {
    match t {
        Ty::I64 => Val::Int(if zero { Range::point(0) } else { Range::FULL }),
        Ty::Rec(r) => Val::Fields(m.record(r).fields.iter().map(|(_, t)| unknown(m, *t, zero)).collect()),
        _ => Val::Other,
    }
}

pub(crate) struct Facts {
    exprs: HashMap<usize, Range>,
    lengths: HashMap<usize, Range>,
    places: HashMap<usize, Range>,
    loop_entries: HashMap<usize, Flow>,
}
impl Facts {
    pub fn empty() -> Self {
        Self {
            exprs: HashMap::new(),
            lengths: HashMap::new(),
            places: HashMap::new(),
            loop_entries: HashMap::new(),
        }
    }
    pub fn get(&self, e: &Expr) -> Range {
        self.exprs.get(&(e as *const Expr as usize)).copied().unwrap_or(Range::FULL)
    }
    pub fn index_safe(&self, list: &Expr, index: &Expr) -> bool {
        let r=self.get(index);
        self.lengths.get(&(list as *const Expr as usize)).is_some_and(|n| r.lo>=0 && r.hi<n.lo)
    }
    pub fn place_index_safe(&self, p: &Place, index: &Expr) -> bool {
        let r=self.get(index);
        self.places.get(&(p as *const Place as usize)).is_some_and(|n| r.lo>=0 && r.hi<n.lo)
    }
    pub fn analyze(m: &Module, f: &Function) -> Self {
        let mut a = Analysis { m, f, facts: Self::empty() };
        let mut flow = Flow { vals: f.locals.iter().enumerate().map(|(k,l)| unknown(m,l.ty,k >= f.n_params)).collect(),
                              predicates: HashMap::new(), aliases: HashMap::new() };
        a.block(&f.body, &mut flow);
        a.facts
    }
    /// Re-analyze a `ForRange` body under a runtime-guarded counter interval `counter_range`.
    /// Preserves pre-loop facts for outer expressions (needed when resolving `$tmp` aliases)
    /// while recomputing sound widened facts for every expression and nested loop inside `target_body`.
    pub fn specialize_loop_body(
        &self,
        m: &Module,
        f: &Function,
        var: LocalId,
        counter_range: Range,
        orig_body: &[Stmt],
        target_body: &[Stmt],
    ) -> Option<Self> {
        let mut flow = self.loop_entries.get(&(orig_body.as_ptr() as usize))?.clone();
        let mut seed = Self {
            exprs: self.exprs.clone(),
            lengths: self.lengths.clone(),
            places: self.places.clone(),
            loop_entries: HashMap::new(),
        };
        seed.loop_entries.insert(target_body.as_ptr() as usize, flow.clone());
        let mut a = Analysis { m, f, facts: seed };
        a.loop_body(None, Some((var, counter_range)), target_body, &mut flow);
        Some(a.facts)
    }
    /// Conservative pre-loop integer interval for a local entering a `ForRange` body.
    pub fn local_at_loop_entry(&self, body: &[Stmt], l: LocalId) -> Option<Range> {
        let flow = self.loop_entries.get(&(body.as_ptr() as usize))?;
        match flow.vals.get(l.0 as usize) {
            Option::Some(Val::Int(r)) => Option::Some(*r),
            _ => Option::None,
        }
    }
    /// Copy a loop's pre-entry flow snapshot to a cloned/specialized body slice (e.g. unswitching).
    pub fn alias_loop_entry(&mut self, orig: &[Stmt], cloned: &[Stmt]) {
        if let Option::Some(flow) = self.loop_entries.get(&(orig.as_ptr() as usize)).cloned() {
            self.loop_entries.insert(cloned.as_ptr() as usize, flow);
        }
    }
}
struct Analysis<'a> { m: &'a Module, f: &'a Function, facts: Facts }
impl Analysis<'_> {
    fn expr(&mut self, e: &Expr, flow: &Flow) -> Val {
        use ExprKind::*;
        let v = match &e.kind {
            I64(n) => Val::Int(Range::point(*n)),
            Local(l) => flow.vals[l.0 as usize].clone(),
            Binary(op @ (BinOp::Add | BinOp::Sub | BinOp::Mul), a, b) => {
                let a = self.expr(a, flow).range();
                let b = self.expr(b, flow).range();
                Val::Int(a.result(*op, b))
            }
            Binary(op @ (BinOp::And | BinOp::Or), a, b) => {
                self.expr(a, flow);
                let mut right = flow.clone();
                self.refine(a, *op == BinOp::And, &mut right, 0);
                self.expr(b, &right);
                Val::Other
            }
            Binary(op @ (BinOp::Mod | BinOp::FloorDiv | BinOp::BitAnd), a, b) => {
                // Integer operands only (float `%` and `//` share the opcodes).
                match (self.expr(a, flow), self.expr(b, flow)) {
                    (Val::Int(x), Val::Int(y)) => match op {
                        BinOp::Mod => Val::Int(Range::modulo(x, y)),
                        BinOp::FloorDiv => Val::Int(Range::floordiv(x, y)),
                        _ => Val::Int(Range::bitand(x, y)),
                    },
                    _ => Val::Other,
                }
            }
            Binary(_, a, b) | Index(a, b) | TensorDim(a, b) => {
                self.expr(a, flow); self.expr(b, flow); Val::Other
            }
            Unary(UnOp::Neg, a) => Val::Int(Range::point(0).result(BinOp::Sub, self.expr(a, flow).range())),
            Unary(_, a) | Some(_, a) | IsNone(a) | Unwrap(a) => { self.expr(a, flow); Val::Other }
            Len(a) => {
                let v = self.expr(a, flow);
                let default_hi = match crate::verify::type_of(self.m, self.f, a)
                    .and_then(|t| self.m.elem_of(t))
                {
                    Option::Some(el) => {
                        let sz = crate::layout::elem_size(self.m, el);
                        (crate::abi::MAX_LIST_BYTES / sz) as i64
                    }
                    Option::None => i64::MAX,
                };
                Val::Int(match v {
                    Val::ListLen(n) => Range { lo: n.lo.max(0), hi: n.hi.min(default_hi) },
                    _ => Range { lo: 0, hi: default_hi },
                })
            }
            List(_, es) => { for e in es { self.expr(e,flow); } Val::ListLen(Range::point(es.len() as i64)) }
            ListRepeat(_, a, b) => {
                self.expr(a,flow);let n=self.expr(b,flow).range();
                Val::ListLen(Range { lo:n.lo.max(0),hi:n.hi.max(0) })
            }
            Record(_, es) => Val::Fields(es.iter().map(|e| self.expr(e,flow)).collect()),
            Field(a, k) => match self.expr(a, flow) {
                Val::Fields(fs) => fs.get(*k as usize).cloned().unwrap_or(Val::Other),
                _ => Val::Other,
            },
            Cond(c, yes, no) => {
                self.expr(c, flow);
                let mut y = flow.clone(); self.refine(c, true, &mut y, 0);
                let mut n = flow.clone(); self.refine(c, false, &mut n, 0);
                self.expr(yes, &y).merge(&self.expr(no, &n), false)
            }
            Call(_, es) | CallHost(_, es) => {
                for e in es { self.expr(e, flow); } Val::Other
            }
            TensorGet(a, es) => { self.expr(a, flow); for e in es { self.expr(e, flow); } Val::Other }
            F64(_) | Bool(_) | NoneOf(_) | Static(..) => Val::Other,
        };
        self.facts.exprs.insert(e as *const Expr as usize, v.range());
        // Always overwrite, including unknowns: a preliminary loop iteration
        // must never leave a length fact behind after widening forgets it.
        if let Val::ListLen(n)=v { self.facts.lengths.insert(e as *const Expr as usize,n); }
        else { self.facts.lengths.remove(&(e as *const Expr as usize)); }
        v
    }
    fn refine(&self, e: &Expr, yes: bool, flow: &mut Flow, depth: usize) {
        if depth >= 32 { return; }
        use ExprKind::{Local, Unary, Binary, I64, Bool, Cond};
        match &e.kind {
            Local(l) => if let Some(e) = flow.predicates.get(l).cloned() { self.refine(&e,yes,flow,depth+1); },
            Unary(UnOp::Not, a) => self.refine(a,!yes,flow,depth+1),
            Binary(BinOp::And, a, b) if yes => { self.refine(a,yes,flow,depth+1); self.refine(b,yes,flow,depth+1); }
            Binary(BinOp::Or, a, b) if !yes => { self.refine(a,yes,flow,depth+1); self.refine(b,yes,flow,depth+1); }
            Cond(a, b, c) if yes && matches!(c.kind, Bool(false)) => {
                self.refine(a, true, flow, depth + 1);
                self.refine(b, true, flow, depth + 1);
            }
            Cond(a, b, c) if !yes && matches!(b.kind, Bool(true)) => {
                self.refine(a, false, flow, depth + 1);
                self.refine(c, false, flow, depth + 1);
            }
            Binary(op, a, b) if op.is_compare() => {
                let range_of = |e: &Expr| -> Option<Range> {
                    match e.kind {
                        I64(k) => Some(Range::point(k)),
                        Local(l) if self.f.local_ty(l) == Ty::I64 => Some(flow.vals[l.0 as usize].range()),
                        _ => self.facts.exprs.get(&(e as *const Expr as usize)).copied(),
                    }
                };
                let (l, rb, op) = match (&a.kind, &b.kind) {
                    (Local(l), _) if range_of(b).is_some() => (*l, range_of(b).unwrap(), *op),
                    (_, Local(l)) if range_of(a).is_some() => (*l, range_of(a).unwrap(), match op {
                        BinOp::Lt => BinOp::Gt, BinOp::Le => BinOp::Ge,
                        BinOp::Gt => BinOp::Lt, BinOp::Ge => BinOp::Le,
                        other => *other,
                    }),
                    _ => return,
                };
                if self.f.local_ty(l) != Ty::I64 { return; }
                let op = if yes { op } else { match op { BinOp::Lt=>BinOp::Ge,BinOp::Le=>BinOp::Gt,
                    BinOp::Gt=>BinOp::Le,BinOp::Ge=>BinOp::Lt,BinOp::Eq=>BinOp::Ne,_=>BinOp::Eq } };
                let r = flow.vals[l.0 as usize].range();
                let next = match op {
                    BinOp::Lt => Range { hi: r.hi.min(rb.hi.saturating_sub(1)), ..r },
                    BinOp::Le => Range { hi: r.hi.min(rb.hi), ..r },
                    BinOp::Gt => Range { lo: r.lo.max(rb.lo.saturating_add(1)), ..r },
                    BinOp::Ge => Range { lo: r.lo.max(rb.lo), ..r },
                    BinOp::Eq => Range { lo: r.lo.max(rb.lo), hi: r.hi.min(rb.hi) },
                    _ => r,
                };
                // Unreachable paths stay conservative rather than inventing a value.
                if next.lo <= next.hi {
                    let root=flow.root(l);
                    for k in 0..flow.vals.len() {
                        let id=LocalId(k as u32);
                        if flow.root(id)==root && self.f.local_ty(id)==Ty::I64 {
                            let r=flow.vals[k].range();let (lo,hi)=(r.lo.max(next.lo),r.hi.min(next.hi));
                            if lo<=hi { flow.vals[k]=Val::Int(Range { lo,hi }); }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    fn writes(&self, body: &[Stmt], out: &mut Vec<LocalId>) {
        for s in body { match &s.kind {
            StmtKind::Set(l,_) => out.push(*l),
            StmtKind::Assign(p,_) | StmtKind::Push(p,_) => out.push(p.local),
            StmtKind::Pop(p,d) => { out.push(p.local); out.extend(d); }
            StmtKind::If(_,y,n) => { self.writes(y,out); self.writes(n,out); }
            StmtKind::While(_,b) => self.writes(b,out),
            StmtKind::ForRange { var,body,.. } => { out.push(*var); self.writes(body,out); }
            _ => {}
        } }
    }
    fn loop_body(&mut self, cond: Option<&Expr>, counter: Option<(LocalId, Range)>, body: &[Stmt], flow: &mut Flow) {
        let seed = flow.clone();
        let mut head = seed.clone();
        let mut writes = vec![]; self.writes(body,&mut writes);
        if let Some((l,_)) = counter { writes.push(l); }
        for l in &writes { head.invalidate(*l); }
        // Non-local exits need an exit environment; conservatively forget modified locals.
        fn escapes(body: &[Stmt]) -> bool { body.iter().any(|s| match &s.kind {
            StmtKind::Break | StmtKind::Continue | StmtKind::Return(_) => true,
            StmtKind::If(_,y,n) => escapes(y) || escapes(n),
            StmtKind::While(_,b) | StmtKind::ForRange { body:b,.. } => escapes(b),
            _ => false,
        }) }
        if escapes(body) {
            for l in &writes { head.write(*l,unknown(self.m,self.f.local_ty(*l),false)); }
        }
        // Widening gives every changing endpoint an unbounded side. Nested loops and
        // record fields share the same lattice; a hard cap falls back to unknowns.
        for round in 0..16 {
            let mut iteration = head.clone();
            if let Some(c) = cond { self.expr(c,&iteration); self.refine(c,true,&mut iteration,0); }
            if let Some((l,r)) = counter { iteration.write(l,Val::Int(r)); }
            self.block(body,&mut iteration);
            let next = head.merge(&seed.merge(&iteration,false), round > 0);
            if next.vals == head.vals || escapes(body) { break; }
            head = next;
            if round == 15 { for l in &writes { head.write(*l,unknown(self.m,self.f.local_ty(*l),false)); } }
        }
        // Only this final, conservative pass supplies expression facts to codegen.
        // The state after the loop is the head invariant (zero iterations and every
        // back-edge); with a non-local exit the written locals are already unknown in it.
        let exit = head.clone();
        if let Some(c) = cond { self.expr(c,&head); self.refine(c,true,&mut head,0); }
        if let Some((l,r)) = counter { head.write(l,Val::Int(r)); }
        self.block(body,&mut head);
        for l in writes {
            let v=match &exit.vals[l.0 as usize] { Val::ListLen(n)=>Val::ListLen(*n),_=>unknown(self.m,self.f.local_ty(l),false) };
            flow.write(l,v);
        }
    }
    fn block(&mut self, body: &[Stmt], flow: &mut Flow) -> bool {
        for s in body { match &s.kind {
            StmtKind::Set(l,e) => {
                let v = self.expr(e,flow); flow.write(*l,v);
                flow.copy(*l,e);
                if self.f.local_ty(*l) == Ty::Bool { flow.predicates.insert(*l,e.clone()); }
            }
            StmtKind::Assign(p,e) => {
                let v = self.expr(e,flow);
                let old=flow.vals[p.local.0 as usize].clone();
                if let Val::ListLen(n)=old { self.facts.places.insert(p as *const Place as usize,n); }
                else { self.facts.places.remove(&(p as *const Place as usize)); }
                for el in &p.path { if let PlaceElem::Index(e) = el { self.expr(e,flow); } }
                let next=if p.path.is_empty() { v }
                    else if matches!(p.path.first(),Some(PlaceElem::Index(_))) && matches!(old,Val::ListLen(_)) { old }
                    else { unknown(self.m,self.f.local_ty(p.local),false) };
                flow.write(p.local,next);
                if p.path.is_empty() { flow.copy(p.local,e); }
            }
            StmtKind::Push(p,e) => { self.expr(e,flow); flow.write(p.local,Val::Other); }
            StmtKind::Pop(p,d) => { flow.write(p.local,Val::Other); if let Some(l)=d { flow.write(*l,unknown(self.m,self.f.local_ty(*l),false)); } }
            StmtKind::Expr(e) => { self.expr(e,flow); }
            StmtKind::Return(e) => { if let Some(e)=e { self.expr(e,flow); } return false; }
            StmtKind::Break | StmtKind::Continue => return false,
            StmtKind::If(c,y,n) => {
                self.expr(c,flow);
                let mut yes=flow.clone(); self.refine(c,true,&mut yes,0);
                let mut no=flow.clone(); self.refine(c,false,&mut no,0);
                let (yf,nf)=(self.block(y,&mut yes),self.block(n,&mut no));
                *flow=match (yf,nf) { (true,true)=>yes.merge(&no,false),(true,false)=>yes,
                    (false,true)=>no,(false,false)=>return false };
            }
            StmtKind::While(c,b) => self.loop_body(Some(c),None,b,flow),
            StmtKind::ForRange { var,start,end,step,body } => {
                let start=self.expr(start,flow).range(); let end=self.expr(end,flow).range();
                let step=step.as_ref().map(|e| self.expr(e,flow).range()).unwrap_or(Range::point(1));
                self.facts.loop_entries.insert(body.as_ptr() as usize, flow.clone());
                let r=if step.lo>0 { Range { lo:start.lo,hi:end.hi.saturating_sub(1) } }
                    else if step.hi<0 { Range { lo:end.lo.saturating_add(1),hi:start.hi } } else { Range::FULL };
                self.loop_body(None,Some((*var,if r.lo<=r.hi { r } else { Range::FULL })),body,flow);
            }
        } }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::Range;

    fn r(lo: i64, hi: i64) -> Range {
        Range { lo, hi }
    }

    /// Every result of `f` over small operand ranges lies in the computed interval.
    fn check(f: fn(i64, i64) -> Option<i64>, interval: fn(Range, Range) -> Range) {
        let ends = [-9i64, -7, -3, -1, 0, 1, 2, 5, 7, 11];
        for &alo in &ends {
            for &ahi in ends.iter().filter(|h| **h >= alo) {
                for &blo in &ends {
                    for &bhi in ends.iter().filter(|h| **h >= blo) {
                        let got = interval(r(alo, ahi), r(blo, bhi));
                        for x in alo..=ahi {
                            for y in blo..=bhi {
                                if let Some(v) = f(x, y) {
                                    assert!(got.lo <= v && v <= got.hi, "{x} op {y} = {v} outside {got:?}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn modulo_floordiv_and_bitand_intervals_are_sound() {
        check(|x, y| (y != 0).then(|| {
            // Python modulo: the sign of the divisor.
            let m = x % y;
            if m != 0 && (m < 0) != (y < 0) { m + y } else { m }
        }), Range::modulo);
        check(|x, y| (y != 0).then(|| {
            let q = x / y;
            if (x % y != 0) && ((x < 0) != (y < 0)) { q - 1 } else { q }
        }), Range::floordiv);
        check(|x, y| Some(x & y), Range::bitand);
        assert_eq!(Range::modulo(r(0, i64::MAX), r(1000003, 1000003)), r(0, 1000002));
        assert_eq!(Range::modulo(r(0, 5), r(7, 7)), r(0, 5));
        assert_eq!(Range::floordiv(r(i64::MIN, i64::MAX), r(7, 7)), r(i64::MIN.div_euclid(7), i64::MAX / 7));
    }
}
