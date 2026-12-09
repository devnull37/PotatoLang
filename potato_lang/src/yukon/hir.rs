//! F8's typed high-level IR. Syntax and resolved slots are preserved; every expression has a
//! semantic type in `expressions`. Lowering can consume these tables without resolving names.
use super::ast::{Dim, Pos, Program};
use super::resolver::{BindingId, Resolution, ScopeId};
use crate::error::json_str;
use std::collections::HashMap;
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    /// Internal inference bottom, never exposed by a finished HIR.
    Unknown,
    Any,
    Int,
    Float,
    Bool,
    Str,
    None,
    Range,
    Dtype,
    Type,
    List(Box<Ty>),
    Set(Box<Ty>),
    Dict(Box<Ty>, Box<Ty>),
    Tuple(Vec<Ty>),
    /// A homogeneous tuple whose length is not statically known.
    TupleOf(Box<Ty>),
    Optional(Box<Ty>),
    Record(String),
    Function(Box<FunctionType>),
    Builtin {
        name: String,
        receiver: Option<Box<Ty>>,
    },
    Module(String),
    Tensor {
        dtype: Option<String>,
        shape: Option<Vec<Dim>>,
    },
}
#[derive(Debug, Clone, PartialEq)]
pub struct FunctionType {
    pub params: Vec<Ty>,
    pub returns: Ty,
    pub names: Vec<String>,
    pub defaults: Vec<bool>,
    /// The body scope, if this is a known function or lambda rather than an annotation.
    pub origin: Option<ScopeId>,
}
impl Ty {
    pub fn list(t: Ty) -> Ty {
        Ty::List(Box::new(t))
    }
    pub fn optional(t: Ty) -> Ty {
        if matches!(t, Ty::Optional(_) | Ty::None | Ty::Any) {
            t
        } else {
            Ty::Optional(Box::new(t))
        }
    }
    /// Bound inference growth before a recursive result type can expand exponentially.
    pub fn complexity(&self) -> usize {
        let sum = |ts: &[Ty]| {
            ts.iter()
                .fold(1usize, |n, t| n.saturating_add(t.complexity()).min(1025))
        };
        match self {
            Ty::List(t) | Ty::Set(t) | Ty::Optional(t) | Ty::TupleOf(t) => 1 + t.complexity(),
            Ty::Dict(k, v) => 1 + k.complexity() + v.complexity(),
            Ty::Tuple(ts) => sum(ts),
            Ty::Function(f) => sum(&f.params) + f.returns.complexity(),
            _ => 1,
        }
    }
    pub fn is_concrete(&self) -> bool {
        match self {
            Ty::Unknown | Ty::Any => false,
            Ty::List(t) | Ty::Set(t) | Ty::TupleOf(t) | Ty::Optional(t) => t.is_concrete(),
            Ty::Dict(k, v) => k.is_concrete() && v.is_concrete(),
            Ty::Tuple(ts) => ts.iter().all(Ty::is_concrete),
            Ty::Function(f) => f.params.iter().all(Ty::is_concrete) && f.returns.is_concrete(),
            _ => true,
        }
    }
    pub fn has_unknown(&self) -> bool {
        match self {
            Ty::Unknown => true,
            Ty::List(t) | Ty::Set(t) | Ty::TupleOf(t) | Ty::Optional(t) => t.has_unknown(),
            Ty::Dict(k, v) => k.has_unknown() || v.has_unknown(),
            Ty::Tuple(ts) => ts.iter().any(Ty::has_unknown),
            Ty::Function(f) => f.params.iter().any(Ty::has_unknown) || f.returns.has_unknown(),
            _ => false,
        }
    }
    pub fn finish(&self) -> Ty {
        match self {
            Ty::Unknown => Ty::Any,
            Ty::List(t) => Ty::list(t.finish()),
            Ty::Set(t) => Ty::Set(Box::new(t.finish())),
            Ty::Optional(t) => Ty::optional(t.finish()),
            Ty::TupleOf(t) => Ty::TupleOf(Box::new(t.finish())),
            Ty::Dict(k, v) => Ty::Dict(Box::new(k.finish()), Box::new(v.finish())),
            Ty::Tuple(ts) => Ty::Tuple(ts.iter().map(Ty::finish).collect()),
            Ty::Function(f) => Ty::Function(Box::new(FunctionType {
                params: f.params.iter().map(Ty::finish).collect(),
                returns: f.returns.finish(),
                ..(**f).clone()
            })),
            _ => self.clone(),
        }
    }
    pub fn element(&self) -> Option<Ty> {
        match self {
            Ty::Any => Some(Ty::Any),
            Ty::Unknown => Some(Ty::Unknown),
            Ty::List(t) | Ty::Set(t) | Ty::TupleOf(t) => Some((**t).clone()),
            Ty::Dict(k, _) => Some((**k).clone()),
            Ty::Str => Some(Ty::Str),
            Ty::Range => Some(Ty::Int),
            Ty::Tuple(ts) => Some(ts.iter().fold(Ty::Unknown, |a, b| join(&a, b))),
            Ty::Tensor { .. } => Some(self.clone()),
            _ => None,
        }
    }
    pub fn receiver(&self) -> Option<&str> {
        match self {
            Ty::List(_) => Some("list"),
            Ty::Dict(..) => Some("dict"),
            Ty::Set(_) => Some("set"),
            Ty::Tuple(_) | Ty::TupleOf(_) => Some("tuple"),
            Ty::Str => Some("str"),
            Ty::Tensor { .. } => Some("tensor"),
            _ => None,
        }
    }
}
/// A join for data and branches. Heterogeneous containers deliberately retain `Any` elements.
/// Parameter call-site joins use this too, but keep incompatible scalar kinds dynamic.
pub fn join(a: &Ty, b: &Ty) -> Ty {
    if a == b {
        return a.clone();
    }
    match (a, b) {
        (Ty::Unknown, t) | (t, Ty::Unknown) => t.clone(),
        (Ty::Any, _) | (_, Ty::Any) => Ty::Any,
        (Ty::None, t) | (t, Ty::None) => Ty::optional(t.clone()),
        (Ty::Optional(a), Ty::Optional(b)) => Ty::optional(join(a, b)),
        (Ty::Optional(a), b) | (b, Ty::Optional(a)) => Ty::optional(join(a, b)),
        (Ty::Int, Ty::Float) | (Ty::Float, Ty::Int) => Ty::Float,
        (Ty::List(a), Ty::List(b)) => Ty::list(join(a, b)),
        (Ty::Set(a), Ty::Set(b)) => Ty::Set(Box::new(join(a, b))),
        (Ty::Dict(a, b), Ty::Dict(c, d)) => Ty::Dict(Box::new(join(a, c)), Box::new(join(b, d))),
        (Ty::Tuple(a), Ty::Tuple(b)) if a.len() == b.len() => {
            Ty::Tuple(a.iter().zip(b).map(|(a, b)| join(a, b)).collect())
        }
        (Ty::TupleOf(a), Ty::TupleOf(b)) => Ty::TupleOf(Box::new(join(a, b))),
        _ => Ty::Any,
    }
}
/// Dynamic values cross a typed boundary through an explicit HIR guard, never an implicit cast.
pub fn accepts(expected: &Ty, found: &Ty) -> bool {
    if matches!(expected, Ty::Unknown | Ty::Any)
        || matches!(found, Ty::Unknown | Ty::Any)
        || expected == found
    {
        return true;
    }
    match (expected, found) {
        (Ty::Float, Ty::Int) => true,
        (Ty::Optional(_), Ty::None) => true,
        (Ty::Optional(a), Ty::Optional(b)) => accepts(a, b),
        (Ty::Optional(a), b) => accepts(a, b),
        (Ty::List(a), Ty::List(b))
        | (Ty::Set(a), Ty::Set(b))
        | (Ty::TupleOf(a), Ty::TupleOf(b)) => accepts(a, b),
        (Ty::Dict(a, b), Ty::Dict(c, d)) => accepts(a, c) && accepts(b, d),
        (Ty::Tuple(a), Ty::Tuple(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| accepts(a, b))
        }
        (Ty::TupleOf(a), Ty::Tuple(b)) => b.iter().all(|b| accepts(a, b)),
        (Ty::Function(a), Ty::Function(b)) => {
            a.params.len() == b.params.len()
                && a.params.iter().zip(&b.params).all(|(a, b)| accepts(a, b))
                && accepts(&a.returns, &b.returns)
        }
        (Ty::Tensor { .. }, Ty::Tensor { .. }) => true, // F9 owns dtype/shape constraints.
        _ => false,
    }
}
impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let seq = |f: &mut fmt::Formatter<'_>, ts: &[Ty]| -> fmt::Result {
            for (i, t) in ts.iter().enumerate() {
                if i > 0 {
                    write!(f, ", ")?;
                }
                write!(f, "{t}")?;
            }
            Ok(())
        };
        match self {
            Ty::Unknown | Ty::Any => write!(f, "Any"),
            Ty::Int => write!(f, "int"),
            Ty::Float => write!(f, "float"),
            Ty::Bool => write!(f, "bool"),
            Ty::Str => write!(f, "str"),
            Ty::None => write!(f, "None"),
            Ty::Range => write!(f, "range"),
            Ty::Dtype => write!(f, "dtype"),
            Ty::Type => write!(f, "type"),
            Ty::List(t) => write!(f, "list[{t}]"),
            Ty::Set(t) => write!(f, "set[{t}]"),
            Ty::Dict(k, v) => write!(f, "dict[{k}, {v}]"),
            Ty::Optional(t) => write!(f, "{t} | None"),
            Ty::Record(n) | Ty::Module(n) => write!(f, "{n}"),
            Ty::Tuple(ts) => {
                write!(f, "tuple[")?;
                seq(f, ts)?;
                write!(f, "]")
            }
            Ty::TupleOf(t) => write!(f, "tuple[{t}, ...]"),
            Ty::Function(fun) => {
                write!(f, "fn(")?;
                seq(f, &fun.params)?;
                write!(f, ") -> {}", fun.returns)
            }
            Ty::Builtin { name, receiver } => {
                if let Some(b) = super::signatures::registry()
                    .get(name, receiver.as_deref().and_then(Ty::receiver))
                {
                    if let Some(sig) = b.signatures().first() {
                        let mut vars = HashMap::new();
                        if let Some(r) = receiver {
                            match r.as_ref() {
                                Ty::List(t) | Ty::Set(t) | Ty::TupleOf(t) => {
                                    vars.insert("T".into(), (**t).clone());
                                }
                                Ty::Dict(k, v) => {
                                    vars.insert("K".into(), (**k).clone());
                                    vars.insert("V".into(), (**v).clone());
                                }
                                _ => {}
                            }
                        }
                        write!(f, "fn(")?;
                        seq(
                            f,
                            &sig.args
                                .iter()
                                .map(|a| a.ty.instantiate(&vars))
                                .collect::<Vec<_>>(),
                        )?;
                        return write!(f, ") -> {}", sig.returns.instantiate(&vars));
                    }
                }
                write!(f, "fn() -> Any")
            }
            Ty::Tensor { dtype, shape } => {
                write!(f, "tensor")?;
                if dtype.is_some() || shape.is_some() {
                    write!(f, "[{}", dtype.as_deref().unwrap_or("_"))?;
                    if let Some(ds) = shape {
                        write!(f, ", (")?;
                        for (i, d) in ds.iter().enumerate() {
                            if i > 0 {
                                write!(f, ", ")?;
                            }
                            match &d.kind {
                                super::ast::DimKind::Name(n) => write!(f, "{n}")?,
                                super::ast::DimKind::Fixed(n) => write!(f, "{n}")?,
                                super::ast::DimKind::Any => write!(f, "_")?,
                                super::ast::DimKind::Ellipsis => write!(f, "...")?,
                            }
                        }
                        write!(f, ")")?;
                    }
                    write!(f, "]")?;
                }
                Ok(())
            }
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct BoundaryGuard {
    pub at: Pos,
    pub binding: Option<BindingId>,
    pub expected: Ty,
}
#[derive(Debug, Clone)]
pub struct Hir {
    pub program: Program,
    pub resolution: Resolution,
    pub bindings: Vec<Ty>,
    pub expressions: HashMap<Pos, Ty>,
    pub expected: HashMap<Pos, Ty>,
    pub boundary_guards: Vec<BoundaryGuard>,
    pub shapes: super::shapes::ShapeAnalysis,
}
impl Hir {
    pub fn binding_type(&self, id: BindingId) -> &Ty {
        &self.bindings[id]
    }
    pub fn expression_type(&self, pos: Pos) -> Option<&Ty> {
        self.expressions.get(&pos)
    }
    pub fn types_json(&self, file: &str) -> String {
        let items = self
            .resolution
            .bindings
            .iter()
            .zip(&self.bindings)
            .map(|(b, t)| {
                format!(
                    "{{\"sym\":{},\"name\":{},\"at\":{},\"type\":{}}}",
                    b.symbol
                        .as_ref()
                        .map(|s| json_str(s))
                        .unwrap_or("null".into()),
                    json_str(&b.name),
                    json_str(&b.pos.span(file).render()),
                    json_str(&t.to_string())
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        format!("{{\"schema\":\"ptl.types/2\",\"items\":[{items}]}}")
    }
    pub fn dump(&self) -> String {
        self.resolution
            .bindings
            .iter()
            .zip(&self.bindings)
            .map(|(b, t)| format!("{} {}: {}", b.symbol.as_deref().unwrap_or("top"), b.name, t))
            .collect::<Vec<_>>()
            .join("\n")
    }
}
