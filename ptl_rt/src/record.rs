//! Records: `type Point(x: float, y: float)` (DESIGN-YUKON §2.7).
//!
//! A record value is its type plus one value per field, in declaration order. Like a Python
//! dataclass: structural `==` within the same type, hashable when every field is (the hash of
//! the field tuple, as a frozen dataclass), no `<`. Field writes copy shared storage first.

use std::rc::Rc;

use crate::error::{Fault, RtResult};
use crate::string::Str;
use crate::nest::{drop_all, owns_values};
use crate::value::{seq_eq, Value};

/// The declaration `type Name(f1, f2, ...)`. Defaults and annotations live in the front end.
#[derive(Debug, PartialEq, Eq)]
pub struct RecordType {
    pub name: Str,
    pub fields: Vec<Str>,
}

impl RecordType {
    pub fn new(name: &str, fields: &[&str]) -> Rc<RecordType> {
        Rc::new(RecordType { name: Str::new(name), fields: fields.iter().map(|f| Str::new(f)).collect() })
    }

    /// Position of field `name`.
    pub fn field_index(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|f| f.as_str() == name)
    }
}

struct RecordObj {
    ty: Rc<RecordType>,
    values: Vec<Value>,
}

// I1: a Python handle record owns one count on its Python object (freed on the last drop).
impl Clone for RecordObj {
    fn clone(&self) -> Self {
        crate::py::record_cloned(&self.ty, &self.values);
        RecordObj { ty: self.ty.clone(), values: self.values.clone() }
    }
}
impl Drop for RecordObj {
    fn drop(&mut self) {
        crate::py::record_dropped(&self.ty, &self.values);
        // Nested fields are dropped from a work list, never by recursion (see `nest`).
        if self.values.iter().any(owns_values) {
            drop_all(std::mem::take(&mut self.values));
        }
    }
}

#[derive(Clone)]
pub struct Record(Rc<RecordObj>);

impl Record {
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
        Ok(Record(Rc::new(RecordObj { ty, values })))
    }

    pub fn ty(&self) -> &Rc<RecordType> {
        &self.0.ty
    }

    pub fn type_name(&self) -> &str {
        self.0.ty.name.as_str()
    }

    pub fn values(&self) -> &[Value] {
        &self.0.values
    }

    /// Field names with their values, in order (for `repr` and debuggers).
    pub fn fields(&self) -> impl Iterator<Item = (&Str, &Value)> {
        self.0.ty.fields.iter().zip(self.0.values.iter())
    }

    pub fn get_index(&self, i: usize) -> &Value {
        &self.0.values[i]
    }

    /// `r.name`. T302 is the static error; at run time an unknown field is R206.
    pub fn get(&self, name: &str) -> RtResult<&Value> {
        match self.0.ty.field_index(name) {
            Some(i) => Ok(&self.0.values[i]),
            None => Err(self.unknown_field(name)),
        }
    }

    pub fn set_index(&mut self, i: usize, v: Value) {
        Rc::make_mut(&mut self.0).values[i] = v;
    }

    /// `r.name = v` (on a `var`).
    pub fn set(&mut self, name: &str, v: Value) -> RtResult<()> {
        match self.0.ty.field_index(name) {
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

    pub fn ptr_eq(a: &Record, b: &Record) -> bool {
        Rc::ptr_eq(&a.0, &b.0)
    }

    /// Same type: the same declaration (same name and fields).
    pub fn same_type(a: &Record, b: &Record) -> bool {
        Rc::ptr_eq(&a.0.ty, &b.0.ty) || a.0.ty == b.0.ty
    }

    /// Move the field values to `out` when this value is the only owner (iterative drop).
    /// Records without nested fields (Python handles among them) keep theirs.
    pub(crate) fn take_owned(&mut self, out: &mut Vec<Value>) {
        if let Some(obj) = Rc::get_mut(&mut self.0) {
            if obj.values.iter().any(owns_values) {
                out.append(&mut obj.values);
            }
        }
    }

    pub fn py_hash(&self) -> RtResult<i64> {
        let _level = crate::nest::level()?;
        let hashes = self.0.values.iter().map(|v| v.py_hash()).collect::<RtResult<Vec<i64>>>()?;
        Ok(crate::hash::tuple(hashes.into_iter()))
    }
}

impl PartialEq for Record {
    fn eq(&self, other: &Record) -> bool {
        Record::ptr_eq(self, other) || (Record::same_type(self, other) && seq_eq(&self.0.values, &other.0.values))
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
