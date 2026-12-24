//! Shapes: a number for "an instance of this class with these attributes in this order".
//!
//! Only the compiler asks for them. A class it never looked at has no root shape, and its
//! instances stay at 0 (unknown).
use crate::sym::Sym;
use crate::val::*;
use std::collections::HashMap;
use std::rc::Rc;

pub struct Shape { pub class: Rc<ClassObj>, pub keys: Vec<Sym>, /// Most attributes an instance that passed here got.
    pub most: u32 }
#[derive(Default)]
pub struct Shapes { pub list: Vec<Shape>, next: HashMap<u64, u32, SymHash>, pub shut: bool }
const MOST: usize = 1 << 14;
impl Shapes {
    pub fn get(&self, id: u32) -> Option<&Shape> { self.list.get((id as usize).checked_sub(1)?) }
    fn add(&mut self, class: Rc<ClassObj>, keys: Vec<Sym>) -> u32 {
        if self.list.len() >= MOST { return 0 }
        let most = keys.len() as u32;
        self.list.push(Shape { class, keys, most });
        self.list.len() as u32
    }
    /// The shape of a new instance of `c`.
    pub fn root(&mut self, c: &Rc<ClassObj>) -> u32 {
        if c.root.get() == 0 && !c.builtin { let id = self.add(c.clone(), vec![]); c.root.set(id) }
        c.root.get()
    }
    /// The shape after attribute `n` is added to one of shape `from`.
    pub fn step(&mut self, from: u32, n: Sym) -> u32 {
        let k = u64::from(from) << 32 | n as u64;
        if let Some(x) = self.next.get(&k) { return *x }
        let Some(s) = self.get(from) else { return 0 };
        let (class, mut keys) = (s.class.clone(), s.keys.clone());
        keys.push(n);
        let root = class.root.get();
        let len = keys.len() as u32;
        let id = self.add(class, keys);
        if let Some(r) = self.list.get_mut((root as usize).wrapping_sub(1)) { r.most = r.most.max(len); r.class.most.set(r.most) }
        self.next.insert(k, id);
        id
    }
    pub fn known_step(&self, from: u32, n: Sym) -> Option<u32> { self.next.get(&(u64::from(from) << 32 | n as u64)).copied() }
    /// The shape of `i` (0: it has none).
    pub fn of(&mut self, i: &InstObj) -> u32 {
        if i.shape.get() != 0 || self.shut { return i.shape.get() }
        let Attrs::Vec(v) = &*i.attrs.borrow() else { return 0 };
        let mut s = self.root(&i.class.borrow());
        for x in v { if s == 0 { break } s = self.step(s, x.0) }
        i.shape.set(s);
        s
    }
    pub fn find(&self, id: u32, n: Sym) -> Option<usize> { self.get(id)?.keys.iter().position(|k| *k == n) }
}
