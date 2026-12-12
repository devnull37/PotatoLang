//! Records: `type Point(x: float, y: float)` (DESIGN-YUKON §2.7).
//!
//! A record value is its type plus one value per field, in declaration order, stored in a single
//! allocation (`RecordHeader` followed directly by `[Value]`) backed by `crate::slab` for small
//! records. Like a Python dataclass: structural `==` within the same type, hashable when every
//! field is (the hash of the field tuple, as a frozen dataclass), no `<`. Field writes copy
//! shared storage first (COW).

use std::alloc::Layout;
use std::cell::Cell;
use std::ptr::{self, NonNull};
use std::rc::Rc;

use crate::error::{Fault, RtResult};
use crate::nest::{drop_all, owns_values};
use crate::slab;
use crate::string::Str;
use crate::value::{seq_eq, Value};

/// The declaration `type Name(f1, f2, ...)`. Defaults and annotations live in the front end.
#[derive(Debug, PartialEq, Eq)]
pub struct RecordType {
    pub name: Str,
    pub fields: Vec<Str>,
}

impl RecordType {
    pub fn new(name: &str, fields: &[&str]) -> Rc<RecordType> {
        Rc::new(RecordType {
            name: Str::new(name),
            fields: fields.iter().map(|f| Str::new(f)).collect(),
        })
    }

    /// Position of field `name`.
    pub fn field_index(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|f| f.as_str() == name)
    }
}

#[repr(C, align(8))]
struct RecordHeader {
    rc: Cell<usize>,
    len: u32,
    ty: Rc<RecordType>,
}

const REC_ALIGN: usize = 8;
const REC_HEADER_SIZE: usize = std::mem::size_of::<RecordHeader>();
const _: () = assert!(std::mem::align_of::<RecordHeader>() <= REC_ALIGN);
const _: () = assert!(REC_HEADER_SIZE % REC_ALIGN == 0);
const _: () = assert!(std::mem::align_of::<Value>() <= REC_ALIGN);

#[inline]
fn record_layout(len: usize) -> Layout {
    let bytes = len
        .checked_mul(std::mem::size_of::<Value>())
        .and_then(|b| REC_HEADER_SIZE.checked_add(b))
        .expect("record allocation size overflow");
    Layout::from_size_align(bytes, REC_ALIGN).expect("valid record layout")
}

#[inline(always)]
unsafe fn values_ptr(h: *mut RecordHeader) -> *mut Value {
    unsafe { (h as *mut u8).add(REC_HEADER_SIZE) as *mut Value }
}

/// Single-allocation COW record behind a thin pointer (keeps `Value` = 16 bytes).
#[repr(transparent)]
pub struct Record(NonNull<RecordHeader>);

const _: () = assert!(std::mem::size_of::<Record>() == std::mem::size_of::<usize>());

impl Clone for Record {
    #[inline]
    fn clone(&self) -> Record {
        let h = unsafe { self.0.as_ref() };
        let rc = h.rc.get();
        if rc == usize::MAX {
            std::process::abort();
        }
        h.rc.set(rc + 1);
        Record(self.0)
    }
}

impl Drop for Record {
    #[inline]
    fn drop(&mut self) {
        let h = unsafe { self.0.as_ref() };
        let rc = h.rc.get();
        if rc > 1 {
            h.rc.set(rc - 1);
            return;
        }
        unsafe { drop_record_slow(self.0.as_ptr()) };
    }
}

#[cold]
#[inline(never)]
unsafe fn drop_record_slow(ptr: *mut RecordHeader) {
    let len = unsafe { (*ptr).len as usize };
    let vals_ptr = unsafe { values_ptr(ptr) };
    let vals = unsafe { std::slice::from_raw_parts_mut(vals_ptr, len) };
    // I1: a Python handle record owns one count on its Python object (freed on the last drop).
    crate::py::record_dropped(unsafe { &(*ptr).ty }, vals);
    // Nested fields are dropped from a work list, never by recursion (see `nest`).
    if vals.iter().any(owns_values) {
        let mut work = Vec::with_capacity(len);
        for v in vals.iter_mut() {
            if owns_values(v) {
                work.push(std::mem::replace(v, Value::None));
            }
        }
        drop_all(work);
    }
    for i in 0..len {
        unsafe { ptr::drop_in_place(vals_ptr.add(i)) };
    }
    unsafe {
        ptr::drop_in_place(ptr);
        slab::dealloc(ptr as *mut u8, record_layout(len));
    }
}

impl Record {
    fn alloc_with_iter(ty: Rc<RecordType>, len: usize, iter: impl ExactSizeIterator<Item = Value>) -> Record {
        let layout = record_layout(len);
        let raw = unsafe { slab::alloc(layout) };
        let header = raw as *mut RecordHeader;
        unsafe {
            ptr::write(
                header,
                RecordHeader {
                    rc: Cell::new(1),
                    len: len as u32,
                    ty,
                },
            );
            let dst = values_ptr(header);
            for (i, v) in iter.enumerate() {
                ptr::write(dst.add(i), v);
            }
            Record(NonNull::new_unchecked(header))
        }
    }

    /// A record from its field values in declaration order. R206 on a wrong count (the checker
    /// normally catches it first).
    pub fn new(ty: Rc<RecordType>, values: Vec<Value>) -> RtResult<Record> {
        if values.len() != ty.fields.len() {
            return Err(Fault::wrong_type(format!(
                "{}() takes {} fields but {} were given",
                ty.name,
                ty.fields.len(),
                values.len()
            )));
        }
        let len = values.len();
        Ok(Self::alloc_with_iter(ty, len, values.into_iter()))
    }

    /// Build a record directly from a slice of field values without allocating an intermediate `Vec`.
    #[inline]
    pub fn from_slice(ty: Rc<RecordType>, values: &[Value]) -> RtResult<Record> {
        if values.len() != ty.fields.len() {
            return Err(Fault::wrong_type(format!(
                "{}() takes {} fields but {} were given",
                ty.name,
                ty.fields.len(),
                values.len()
            )));
        }
        Ok(Self::alloc_with_iter(ty, values.len(), values.iter().cloned()))
    }

    #[inline]
    pub fn ty(&self) -> &Rc<RecordType> {
        unsafe { &self.0.as_ref().ty }
    }

    #[inline]
    pub fn type_name(&self) -> &str {
        self.ty().name.as_str()
    }

    #[inline]
    pub fn values(&self) -> &[Value] {
        unsafe {
            let h = self.0.as_ptr();
            std::slice::from_raw_parts(values_ptr(h), (*h).len as usize)
        }
    }

    /// Field names with their values, in order (for `repr` and debuggers).
    pub fn fields(&self) -> impl Iterator<Item = (&Str, &Value)> {
        self.ty().fields.iter().zip(self.values().iter())
    }

    #[inline]
    pub fn get_index(&self, i: usize) -> &Value {
        &self.values()[i]
    }

    /// `r.name`. T302 is the static error; at run time an unknown field is R206.
    pub fn get(&self, name: &str) -> RtResult<&Value> {
        match self.ty().field_index(name) {
            Some(i) => Ok(&self.values()[i]),
            None => Err(self.unknown_field(name)),
        }
    }

    #[inline]
    fn ensure_unique(&mut self) -> &mut [Value] {
        let h = unsafe { self.0.as_ref() };
        if h.rc.get() > 1 {
            let vals = self.values();
            crate::py::record_cloned(&h.ty, vals);
            let fresh = Self::alloc_with_iter(h.ty.clone(), vals.len(), vals.iter().cloned());
            *self = fresh;
        }
        unsafe {
            let p = self.0.as_ptr();
            std::slice::from_raw_parts_mut(values_ptr(p), (*p).len as usize)
        }
    }

    #[inline]
    pub fn set_index(&mut self, i: usize, v: Value) {
        self.ensure_unique()[i] = v;
    }

    /// `r.name = v` (on a `var`).
    pub fn set(&mut self, name: &str, v: Value) -> RtResult<()> {
        match self.ty().field_index(name) {
            Some(i) => {
                self.set_index(i, v);
                Ok(())
            }
            None => Err(self.unknown_field(name)),
        }
    }

    fn unknown_field(&self, name: &str) -> Fault {
        Fault::wrong_type(format!("'{}' has no field '{}'", self.type_name(), name))
    }

    #[inline]
    pub fn ptr_eq(a: &Record, b: &Record) -> bool {
        a.0 == b.0
    }

    /// Same type: the same declaration (same name and fields).
    #[inline]
    pub fn same_type(a: &Record, b: &Record) -> bool {
        Rc::ptr_eq(a.ty(), b.ty()) || a.ty() == b.ty()
    }

    /// Move the field values to `out` when this value is the only owner (iterative drop).
    /// Records without nested fields (Python handles among them) keep theirs.
    pub(crate) fn take_owned(&mut self, out: &mut Vec<Value>) {
        let h = unsafe { self.0.as_ref() };
        if h.rc.get() == 1 {
            let vals = unsafe {
                let p = self.0.as_ptr();
                std::slice::from_raw_parts_mut(values_ptr(p), (*p).len as usize)
            };
            if vals.iter().any(owns_values) {
                for v in vals.iter_mut() {
                    if owns_values(v) {
                        out.push(std::mem::replace(v, Value::None));
                    }
                }
            }
        }
    }

    pub fn py_hash(&self) -> RtResult<i64> {
        let _level = crate::nest::level()?;
        let hashes = self
            .values()
            .iter()
            .map(|v| v.py_hash())
            .collect::<RtResult<Vec<i64>>>()?;
        Ok(crate::hash::tuple(hashes.into_iter()))
    }
}

impl PartialEq for Record {
    fn eq(&self, other: &Record) -> bool {
        Record::ptr_eq(self, other)
            || (Record::same_type(self, other) && seq_eq(self.values(), other.values()))
    }
}

impl std::fmt::Debug for Record {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut s = f.debug_struct(self.type_name());
        for (k, v) in self.fields() {
            s.field(k.as_str(), v);
        }
        s.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_alloc_record_cow_and_slab_metering() {
        let ty = RecordType::new("Point", &["x", "y"]);
        let saved = ptl_tensor::budget::start(1024 * 1024);
        {
            let mut p1 = Record::from_slice(ty.clone(), &[Value::Int(10), Value::Int(20)]).unwrap();
            assert_eq!(p1.values().len(), 2);
            assert!(p1.get("x").unwrap().py_eq(&Value::Int(10)));
            let live_one = ptl_tensor::budget::read().live;
            assert!(live_one > 0);
            // COW clone shares storage (no extra slab alloc until mutation)
            let p2 = p1.clone();
            assert!(Record::ptr_eq(&p1, &p2));
            assert_eq!(ptl_tensor::budget::read().live, live_one);
            p1.set("x", Value::Int(99)).unwrap();
            assert!(!Record::ptr_eq(&p1, &p2));
            assert!(p1.get("x").unwrap().py_eq(&Value::Int(99)));
            assert!(p2.get("x").unwrap().py_eq(&Value::Int(10)));
            assert_eq!(ptl_tensor::budget::read().live, live_one * 2);
        }
        assert_eq!(ptl_tensor::budget::read().live, 0);
        ptl_tensor::budget::stop(saved);
    }
}
