//! `--features vm-profile`: count executed instructions and instruction pairs.

use std::cell::RefCell;
use std::collections::HashMap;

use super::op::Op;

fn name(op: &Op) -> String {
    let s = format!("{:?}", op);
    s.split(|c: char| c == ' ' || c == '{').next().unwrap_or("").to_string()
}

thread_local! {
    static PAIRS: RefCell<HashMap<(std::mem::Discriminant<Op>, std::mem::Discriminant<Op>), (u64, Op, Op)>> = RefCell::new(HashMap::new());
    static SINGLE: RefCell<HashMap<std::mem::Discriminant<Op>, (u64, Op)>> = RefCell::new(HashMap::new());
}

pub fn record(prev: Option<Op>, op: Op) {
    SINGLE.with(|m| m.borrow_mut().entry(std::mem::discriminant(&op)).or_insert((0, op)).0 += 1);
    if let Some(p) = prev {
        PAIRS.with(|m| m.borrow_mut().entry((std::mem::discriminant(&p), std::mem::discriminant(&op))).or_insert((0, p, op)).0 += 1);
    }
}

pub fn dump() {
    let mut singles: Vec<(u64, String)> = SINGLE.with(|m| m.borrow().values().map(|(n, o)| (*n, name(o))).collect());
    singles.sort_by(|a, b| b.0.cmp(&a.0));
    let total: u64 = singles.iter().map(|s| s.0).sum();
    eprintln!("vm-profile: {} instructions", total);
    for (n, s) in singles.iter().take(25) {
        eprintln!("  {:>6.2}%  {:>12}  {}", *n as f64 * 100.0 / total.max(1) as f64, n, s);
    }
    let mut pairs: Vec<(u64, String)> = PAIRS.with(|m| m.borrow().values().map(|(n, a, b)| (*n, format!("{} -> {}", name(a), name(b)))).collect());
    pairs.sort_by(|a, b| b.0.cmp(&a.0));
    eprintln!("vm-profile: top pairs");
    for (n, s) in pairs.iter().take(25) {
        eprintln!("  {:>6.2}%  {:>12}  {}", *n as f64 * 100.0 / total.max(1) as f64, n, s);
    }
}
