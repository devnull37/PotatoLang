//! Bounded walks over nested values.
//!
//! Containers can nest without limit (`x = [x]` in a loop makes a list 50,000 levels deep), but
//! nothing that walks them may recurse that deep on the native stack:
//!
//! - dropping is iterative ([`drop_all`]): a uniquely owned container hands its items to a work
//!   list on the heap instead of dropping them in a nested call;
//! - `==` is iterative (`Value::py_eq`);
//! - every other recursive walk (`repr`/`str`, `<`, `hash`, JSON, thread packets, tensor data)
//!   enters one [`Level`] per container. Past [`MAX_DEPTH`] levels, or when the native stack runs
//!   low, the walk stops with R208 (`repr` prints `...` instead) rather than overflow the stack.
//!
//! The count limit makes the result the same on every thread and platform; the stack check is a
//! last line of defence for callers with very small stacks.

use std::cell::Cell;

use crate::error::{Fault, RtResult};
use crate::value::Value;

/// The deepest container nesting a recursive walk enters.
pub const MAX_DEPTH: usize = 256;

/// Native stack a walk leaves free below itself.
const RED_ZONE: usize = 64 << 10;

thread_local! {
    static DEPTH: Cell<usize> = const { Cell::new(0) };
}

/// One container level of a walk; leaving it (drop) gives the level back.
#[must_use]
pub struct Level(());

impl Drop for Level {
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

/// Current nesting depth on this thread (for depth-tracked recursive parsers like JSON).
#[inline]
pub(crate) fn current_depth() -> usize {
    DEPTH.with(Cell::get)
}

/// Enter one more container level: `None` past [`MAX_DEPTH`] or when the native stack is low.
pub fn enter() -> Option<Level> {
    let depth = DEPTH.with(Cell::get);
    if depth >= MAX_DEPTH || crate::stack::low(RED_ZONE) {
        return None;
    }
    DEPTH.with(|d| d.set(depth + 1));
    Some(Level(()))
}

/// [`enter`], or R208 when the walk is too deep.
pub fn level() -> RtResult<Level> {
    enter().ok_or_else(too_deep)
}

/// R208 for a value that nests deeper than a walk may go.
pub fn too_deep() -> Fault {
    Fault::new("R208", format!("the value nests more than {MAX_DEPTH} containers deep"))
        .with_hint("flatten the data, or keep deep chains out of printing, comparisons, hashing and JSON")
}

/// Whether dropping `v` can drop other values (and so recurse).
#[inline]
pub(crate) fn owns_values(v: &Value) -> bool {
    matches!(v, Value::List(_) | Value::Tuple(_) | Value::Dict(_) | Value::Set(_) | Value::Record(_) | Value::Func(_))
}

/// Drop `items` and everything only they own, without recursion: each uniquely owned container
/// moves its items onto the work list and then drops empty.
pub(crate) fn drop_all(mut items: Vec<Value>) {
    while let Some(mut v) = items.pop() {
        match &mut v {
            Value::List(l) => l.take_owned(&mut items),
            Value::Tuple(t) => t.take_owned(&mut items),
            Value::Dict(d) => d.take_owned(&mut items),
            Value::Set(s) => s.take_owned(&mut items),
            Value::Record(r) => r.take_owned(&mut items),
            Value::Func(f) => f.take_owned(&mut items),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Dict, Func, FuncKind, List, Record, RecordType, Set, Tuple};

    /// Run `f` on a thread with a 256 KiB stack.
    fn small_stack(f: impl FnOnce() + Send + 'static) {
        std::thread::Builder::new().stack_size(256 << 10).spawn(f).unwrap().join().unwrap();
    }

    fn deep(n: usize, wrap: impl Fn(Value) -> Value) -> Value {
        let mut v = Value::Int(0);
        for _ in 0..n {
            v = wrap(v);
        }
        v
    }

    fn every_kind() -> Vec<Value> {
        let ty = RecordType::new("Box", &["inner"]);
        vec![
            deep(50_000, |v| Value::list(vec![v])),
            deep(50_000, |v| Value::tuple(vec![v, Value::Int(1)])),
            deep(50_000, |v| {
                let mut d = Dict::new();
                d.insert(Value::str("k"), v).unwrap();
                Value::Dict(d)
            }),
            deep(50_000, |v| Value::Record(Record::new(ty.clone(), vec![v]).unwrap())),
            deep(50_000, |v| Value::Func(Func::new(FuncKind::User(0), "f", vec![v]))),
            // Sets hold hashable items only, so a chain through sets goes through lists.
            deep(50_000, |v| Value::list(vec![Value::Set(Set::from_values([Value::tuple(vec![Value::Int(1)])]).unwrap()), v])),
        ]
    }

    #[test]
    fn deep_values_drop_without_recursion() {
        small_stack(|| {
            for v in every_kind() {
                drop(v);
            }
            // Shared storage is dropped once, by its last owner.
            let a = deep(50_000, |v| Value::list(vec![v]));
            let b = a.clone();
            drop(a);
            drop(b);
            let l = List::from_vec(vec![deep(50_000, |v| Value::list(vec![v]))]);
            drop(l.into_vec());
            drop(Tuple::new(vec![deep(50_000, |v| Value::tuple(vec![v]))]));
        });
    }

    #[test]
    fn deep_values_compare_print_hash_and_pack_without_overflow() {
        small_stack(|| {
            let a = deep(10_000, |v| Value::list(vec![v]));
            let b = deep(10_000, |v| Value::list(vec![v]));
            let c = deep(10_000, |v| Value::list(vec![v, Value::Int(1)]));
            assert!(a.py_eq(&b));
            assert!(!a.py_eq(&c));
            let text = crate::fmt::repr(&a);
            assert!(text.starts_with("[[[[") && text.contains("..."), "{}", &text[..40]);
            assert!(text.len() < 4 * MAX_DEPTH);
            // Equal values order as equal (`==` decides first); different ones walk down.
            assert_eq!(a.py_cmp(&b).unwrap(), std::cmp::Ordering::Equal);
            assert_eq!(a.py_cmp(&c).unwrap_err().code, "R208");
            let t = deep(10_000, |v| Value::tuple(vec![v]));
            assert_eq!(t.py_hash().unwrap_err().code, "R208");
            let mut d = Dict::new();
            assert_eq!(d.insert(t.clone(), Value::None).unwrap_err().code, "R208");
            assert_eq!(crate::builtins::json::dumps_default(&a).unwrap_err().code, "R219");
            assert_eq!(crate::thread::pack(a.clone()).err().map(|f| f.code), Some("R208"));
            // Shallow values still work, and the depth counter is back at zero.
            let ok = deep(20, |v| Value::list(vec![v]));
            assert!(crate::builtins::json::dumps_default(&ok).is_ok());
            assert!(crate::thread::pack(ok.clone()).is_ok());
            assert!(!crate::fmt::repr(&ok).contains("..."));
            assert_eq!(DEPTH.with(Cell::get), 0);
        });
    }

    #[test]
    fn the_depth_limit_is_exact_on_a_normal_stack() {
        std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn(|| {
                let json = crate::builtins::json::dumps_default;
                let ok = deep(MAX_DEPTH, |v| Value::list(vec![v]));
                assert!(json(&ok).is_ok());
                assert!(crate::thread::pack(ok.clone()).is_ok());
                assert!(!crate::fmt::repr(&ok).contains("..."));
                let t = deep(MAX_DEPTH, |v| Value::tuple(vec![v]));
                assert!(t.py_hash().is_ok());
                let over = Value::list(vec![ok]);
                assert_eq!(json(&over).unwrap_err().code, "R219");
                assert!(crate::thread::pack(over.clone()).is_err());
                assert_eq!(crate::fmt::repr(&over), "[".repeat(MAX_DEPTH) + "..." + &"]".repeat(MAX_DEPTH));
                assert_eq!(Value::tuple(vec![t]).py_hash().unwrap_err().code, "R208");
                assert_eq!(DEPTH.with(Cell::get), 0);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn deep_json_text_is_an_error() {
        small_stack(|| {
            let text = "[".repeat(10_000) + &"]".repeat(10_000);
            assert_eq!(crate::builtins::json::loads(&text).unwrap_err().code, "R219");
            let ok = "[".repeat(20) + &"]".repeat(20);
            assert!(crate::builtins::json::loads(&ok).is_ok());
        });
    }
}
