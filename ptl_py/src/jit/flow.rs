//! What each instruction reads and writes, and which registers are live where.
use crate::comp::{Code, Op, Reg, CONST};

/// How an instruction uses an operand.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Use { Read, Write, /// Read, and left empty.
    Take }

/// Every operand of `op` (registers, constants and globals as encoded in the instruction).
/// `None`: the instruction looks at the frame as a whole.
pub fn operands(op: &Op, f: &mut dyn FnMut(Reg, Use)) -> Option<()> {
    use Use::*;
    let many = |f: &mut dyn FnMut(Reg, Use), s: Reg, n: u32, u: Use| for i in 0..n { f(s + i as Reg, u) };
    match *op {
        Op::Mov { d, a } => { f(a, Read); f(d, Write) }
        Op::LoadK { d, .. } => f(d, Write),
        Op::LoadDeref { d, c } => { f(c, Read); f(d, Write) }
        Op::StoreDeref { c, a } => { f(c, Read); f(a, Read) }
        Op::MakeCell { r } => { f(r, Read); f(r, Write) }
        Op::Check { r, .. } => f(r, Read),
        Op::Unset { r } => f(r, Write),
        Op::DelGlobal { g } => { f(g, Read); f(g, Write) }
        Op::DelDeref { c, .. } => f(c, Read),
        Op::Add { d, a, b } | Op::Sub { d, a, b } | Op::Mul { d, a, b } | Op::Bin { d, a, b, .. } | Op::Cmp { d, a, b, .. } => { f(a, Read); f(b, Read); f(d, Write) }
        // the left operand may be a copy of `d` that the instruction lets go
        Op::IAdd { d, a, b } | Op::IBin { d, a, b, .. } => { f(a, Read); f(b, Read); f(d, Read); f(d, Write) }
        Op::JCmp { a, b, .. } => { f(a, Read); f(b, Read) }
        Op::Not { d, a } | Op::Un { d, a, .. } => { f(a, Read); f(d, Write) }
        Op::Jmp { .. } | Op::Loop { .. } => {}
        Op::JT { a, .. } | Op::JF { a, .. } => f(a, Read),
        Op::GetAttr { d, a, .. } => { f(a, Read); f(d, Write) }
        Op::SetAttr { a, v, .. } => { f(a, Read); f(v, Read) }
        Op::DelAttr { a, .. } => f(a, Read),
        Op::GetItem { d, a, i } => { f(a, Read); f(i, Read); f(d, Write) }
        Op::SetItem { a, i, v } => { f(a, Read); f(i, Read); f(v, Read) }
        Op::DelItem { a, i } => { f(a, Read); f(i, Read) }
        Op::MkSlice { d, s } => { many(f, s, 3, Take); f(d, Write) }
        Op::List { d, s, n } | Op::Tuple { d, s, n } | Op::Set { d, s, n } => { many(f, s, n, Take); f(d, Write) }
        Op::Dict { d, s, n } => { many(f, s, n * 2, Take); f(d, Write) }
        Op::ListAppend { l, a } | Op::SetAdd { l, a } | Op::ListExtend { l, a } | Op::SetUpdate { l, a } => { f(l, Read); f(a, Read) }
        Op::DictPut { d, k, v } => { f(d, Read); f(k, Read); f(v, Read) }
        Op::DictMerge { d, a, .. } => { f(d, Read); f(a, Read) }
        Op::ListToTuple { d, a } => { f(a, Read); f(d, Write) }
        Op::Call { d, s, n } | Op::CallMethod { d, s, n, .. } | Op::CallKw { d, s, n, .. } => { many(f, s, n as u32 + 1, Take); f(d, Write) }
        Op::CallEx { d, f: g, a, k } => { f(g, Read); f(a, Read); f(k, Take); f(d, Write) }
        Op::Ret { a } => f(a, Read),
        Op::Yield { d, a } => { f(a, Read); f(d, Write) }
        Op::GetIter { d, a } | Op::GetAwaitable { d, a } | Op::GetYieldFromIter { d, a } | Op::GetAiter { d, a } | Op::GetAnext { d, a } => { f(a, Read); f(d, Write) }
        Op::ForIter { d, it, .. } => { f(it, Read); f(d, Write) }
        Op::ForPair { a, b, it, .. } => { f(it, Read); f(a, Write); f(b, Write) }
        Op::Unpack { s, n, a } => { f(a, Read); many(f, s, n as u32, Write) }
        Op::UnpackEx { s, before, after, a } => { f(a, Read); many(f, s, before as u32 + after as u32 + 1, Write) }
        Op::MakeFunc { d, s, .. } => { many(f, s, 3, Take); f(d, Write) }
        Op::Raise { a, .. } | Op::Reraise { a } | Op::AssertFail { a } | Op::PushExc { a } => f(a, Read),
        Op::RaiseFrom { a, c } => { f(a, Read); f(c, Read) }
        Op::RaiseBare | Op::PopExc => {}
        Op::ExcMatch { d, e, t } => { f(e, Read); f(t, Read); f(d, Write) }
        Op::Format { d, a, spec, .. } => { f(a, Read); f(spec, Read); f(d, Write) }
        Op::Concat { d, s, n } => { many(f, s, n as u32, Read); f(d, Write) }
        Op::MatchSeq { d, a, .. } | Op::MatchItem { d, a, .. } | Op::MatchStar { d, a, .. } | Op::MatchMapping { d, a } | Op::MatchAttr { d, a, .. } => { f(a, Read); f(d, Write) }
        Op::MatchKey { d, a, k } => { f(a, Read); f(k, Read); f(d, Write) }
        Op::MatchRest { d, a, s, n } => { f(a, Read); many(f, s, n as u32, Read); f(d, Write) }
        Op::MatchClass { d, a, c, .. } => { f(a, Read); f(c, Read); f(d, Write) }
        Op::IsUnset { d, a } => { f(a, Read); f(d, Write) }
        Op::Eats { a, .. } => f(a, Read),
        Op::Sum { s, a } => { f(s, Read); f(s + 1, Read); f(a, Read); f(s, Write); f(s + 1, Write) }
        Op::SumEnd { d, s } => { f(s, Read); f(s + 1, Read); f(d, Write) }
        Op::Best { s, a, .. } => { f(s, Read); f(a, Read); f(s, Write) }
        Op::BestEnd { d, s, b, .. } => { f(s, Read); f(b, Read); f(d, Write) }
        Op::WithEnter { d, m } => { f(m, Read); f(d, Write) }
        Op::WithExit { d, m, e } => { f(m, Read); f(e, Read); f(d, Write) }
        Op::SetCopy { d } => f(d, Read),
        Op::SetResult { a } => f(a, Read),
        _ => return None,
    }
    Some(())
}
/// Instructions about exceptions: they need the real frame.
pub fn framed(op: &Op) -> bool { matches!(op, Op::Raise { .. } | Op::RaiseFrom { .. } | Op::RaiseBare | Op::Reraise { .. } | Op::AssertFail { .. } | Op::PushExc { .. } | Op::PopExc | Op::ExcMatch { .. }) }
/// Whether the interpreter can do this one instruction for machine code and come back.
pub fn single(op: &Op) -> bool {
    !matches!(op, Op::Ret { .. } | Op::Yield { .. } | Op::GetAwaitable { .. } | Op::GetAiter { .. } | Op::GetAnext { .. } | Op::Jmp { .. } | Op::Loop { .. }) && !framed(op)
        && operands(op, &mut |_, _| {}).is_some()
}
/// Where `op` can jump to.
pub fn target(op: &Op) -> Option<u32> {
    match *op { Op::Jmp { t } | Op::Loop { t } | Op::JT { t, .. } | Op::JF { t, .. } | Op::JCmp { t, .. } | Op::ForIter { t, .. } | Op::ForPair { t, .. } | Op::Eats { t, .. } => Some(t), _ => None }
}
/// Control never goes on to the next instruction.
pub fn ends(op: &Op) -> bool { matches!(op, Op::Jmp { .. } | Op::Loop { .. } | Op::Ret { .. } | Op::Raise { .. } | Op::RaiseFrom { .. } | Op::RaiseBare | Op::Reraise { .. } | Op::AssertFail { .. }) }

/// Live registers before each instruction.
pub struct Live { words: usize, bits: Vec<u64> }
impl Live {
    pub fn new(c: &Code) -> Live {
        let n = c.ops.len();
        let words = (c.nregs as usize).div_ceil(64).max(1);
        let mut l = Live { words, bits: vec![0; words * (n + 1)] };
        let mut cur = vec![0u64; words];
        loop {
            let mut changed = false;
            for pc in (0..n).rev() {
                let op = &c.ops[pc];
                cur.iter_mut().for_each(|w| *w = 0);
                if !ends(op) { l.or(&mut cur, pc + 1) }
                // an exception can start in the middle of an instruction: what it writes stays live there
                let known = operands(op, &mut |r, u| if r < CONST && u != Use::Read { cur[r as usize / 64] &= !(1 << (r % 64)) }).is_some();
                if known { let _ = operands(op, &mut |r, u| if r < CONST && u != Use::Write { cur[r as usize / 64] |= 1 << (r % 64) }); } else { cur.iter_mut().for_each(|w| *w = !0) }
                // (a loop that ends writes nothing: the old values live on there)
                if let Some(t) = target(op) { l.or(&mut cur, t as usize) }
                for h in &c.handlers { if (h.start as usize) <= pc && pc < h.end as usize { l.or(&mut cur, h.target as usize) } }
                if c.open { for r in c.locals.iter().map(|l| &l.0).chain(c.comp_locals.iter().map(|l| &l.2)) { cur[*r as usize / 64] |= 1 << (r % 64) } }
                let at = &mut l.bits[pc * words..(pc + 1) * words];
                if at != &cur[..] { at.copy_from_slice(&cur); changed = true }
            }
            if !changed { return l }
        }
    }
    fn or(&self, cur: &mut [u64], pc: usize) { for (a, b) in cur.iter_mut().zip(&self.bits[pc * self.words..]) { *a |= b } }
    #[inline]
    pub fn at(&self, pc: usize, r: usize) -> bool { self.bits[pc * self.words + r / 64] >> (r % 64) & 1 != 0 }
}
