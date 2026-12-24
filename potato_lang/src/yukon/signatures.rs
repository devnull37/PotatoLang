//! Builtin signature reader. The only source of builtin names, overloads and argument types is
//! `builtins.toml`; pseudo-types such as Iterable and Number are registry-only constraints.
use super::hir::{accepts, join, FunctionType, Ty};
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub enum Pattern {
    Name(String, Vec<Pattern>),
    Union(Vec<Pattern>),
    Function(Vec<Pattern>, Box<Pattern>),
}
#[derive(Debug, Clone)]
pub struct Argument {
    pub name: String,
    pub ty: Pattern,
    pub optional: bool,
    pub variadic: bool,
    pub keywords: bool,
}
#[derive(Debug, Clone)]
pub struct Signature {
    pub args: Vec<Argument>,
    pub returns: Pattern,
}
/// One registry entry. Its overload strings are parsed on first use: most programs touch a
/// handful of the ~300 builtins, and parsing every signature costs about a millisecond.
#[derive(Debug, Clone)]
pub struct Builtin {
    pub name: &'static str,
    pub receiver: &'static str,
    overloads: Option<&'static str>,
    signature: &'static str,
    parsed: OnceLock<(Vec<Signature>, Option<Pattern>)>,
}
impl Builtin {
    fn parsed(&self) -> &(Vec<Signature>, Option<Pattern>) {
        self.parsed.get_or_init(|| ptl_rt::sandbox::outside(|| {
            let raw = self.overloads.map(quoted)
                .unwrap_or_else(|| vec![self.signature.trim_matches('"').into()]);
            let mut signatures = Vec::new();
            let mut constant = None;
            for s in raw {
                if let Some(sig) = parse_signature(&s) {
                    signatures.push(sig);
                } else if let Some((_, ty)) = s.split_once(':') {
                    constant = Some(parse_pattern(ty));
                }
            }
            (signatures, constant)
        }))
    }
    pub fn signatures(&self) -> &[Signature] { &self.parsed().0 }
    pub fn constant(&self) -> Option<&Pattern> { self.parsed().1.as_ref() }
}
#[derive(Debug)]
pub struct Registry {
    pub entries: &'static [Builtin],
}
include!(concat!(env!("OUT_DIR"), "/sig_registry.rs"));
pub fn registry() -> &'static Registry {
    static R: Registry = Registry { entries: &ENTRIES };
    &R
}
impl Registry {
    pub fn get(&self, name: &str, receiver: Option<&str>) -> Option<&Builtin> {
        let receiver = receiver.unwrap_or("");
        let at = INDEX.partition_point(|&i| {
            let e = &ENTRIES[i as usize];
            (e.name, e.receiver) < (name, receiver)
        });
        let e = &ENTRIES[*INDEX.get(at)? as usize];
        (e.name == name && e.receiver == receiver).then_some(e)
    }
    pub fn names_for<'a>(&'a self, receiver: &'a str) -> impl Iterator<Item = &'static str> + 'a {
        self.entries
            .iter()
            .filter(move |e| e.receiver == receiver)
            .map(|e| e.name)
    }
}
fn quoted(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    let mut item = String::new();
    for c in s.chars() {
        if !in_string {
            if c == '"' {
                in_string = true;
            }
        } else if escaped {
            item.push(c);
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            out.push(std::mem::take(&mut item));
            in_string = false;
        } else {
            item.push(c);
        }
    }
    out
}
pub fn split_top(s: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut quote = None;
    let mut escape = false;
    let mut start = 0;
    for (i, c) in s.char_indices() {
        if let Some(q) = quote {
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '[' | '(' => depth += 1,
            ']' | ')' => depth -= 1,
            _ => {}
        }
        if c == sep && depth == 0 {
            out.push(s[start..i].trim());
            start = i + c.len_utf8();
        }
    }
    out.push(s[start..].trim());
    out
}
pub fn parse_signature(s: &str) -> Option<Signature> {
    let open = s.find('(')?;
    let mut depth = 0;
    let mut end = None;
    for (i, c) in s[open..].char_indices() {
        if c == '(' {
            depth += 1;
        }
        if c == ')' {
            depth -= 1;
            if depth == 0 {
                end = Some(open + i);
                break;
            }
        }
    }
    let end = end?;
    let returns = parse_pattern(s[end + 1..].trim().strip_prefix("->")?.trim());
    let mut args = Vec::new();
    for a in split_top(&s[open + 1..end], ',') {
        if a.is_empty() || a == "*" {
            continue;
        }
        let (n, t) = a.split_once(':')?;
        let ts = split_top(t, '=');
        args.push(Argument {
            name: n.trim().trim_start_matches('*').into(),
            ty: if ts.get(1) == Some(&"None") {
                Pattern::Union(vec![
                    parse_pattern(ts[0]),
                    Pattern::Name("None".into(), Vec::new()),
                ])
            } else {
                parse_pattern(ts[0])
            },
            optional: ts.len() > 1,
            variadic: n.trim().starts_with('*'),
            keywords: n.trim().starts_with("**"),
        });
    }
    Some(Signature { args, returns })
}
pub fn parse_pattern(s: &str) -> Pattern {
    let s = s.trim();
    // Function result arrows and result unions belong to the function, as in the registry.
    if s.starts_with("fn(") {
        if let Some(sig) = parse_fn(s) {
            return sig;
        }
    }
    let us = split_top(s, '|');
    if us.len() > 1 {
        return Pattern::Union(us.into_iter().map(parse_pattern).collect());
    }
    if let Some(i) = s.find('[') {
        if s.ends_with(']') {
            return Pattern::Name(
                s[..i].trim().into(),
                split_top(&s[i + 1..s.len() - 1], ',')
                    .into_iter()
                    .map(parse_pattern)
                    .collect(),
            );
        }
    }
    Pattern::Name(s.into(), Vec::new())
}
fn parse_fn(s: &str) -> Option<Pattern> {
    let end = s.find(')')?;
    let params = split_top(&s[3..end], ',')
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(parse_pattern)
        .collect();
    Some(Pattern::Function(
        params,
        Box::new(parse_pattern(s[end + 1..].trim().strip_prefix("->")?)),
    ))
}
/// Zero-allocation stack substitution table for builtin generic parameters (`T`, `K`, `V`).
#[derive(Clone, Default)]
pub(crate) struct GenericVars {
    t: Option<Ty>,
    k: Option<Ty>,
    v: Option<Ty>,
}

impl GenericVars {
    #[inline]
    pub(crate) fn get(&self, name: &str) -> Option<&Ty> {
        match name {
            "T" => self.t.as_ref(),
            "K" => self.k.as_ref(),
            "V" => self.v.as_ref(),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn insert(&mut self, name: &str, ty: Ty) {
        match name {
            "T" => self.t = Some(ty),
            "K" => self.k = Some(ty),
            "V" => self.v = Some(ty),
            _ => {}
        }
    }
}

impl Pattern {
    pub(crate) fn description_fast(&self, vars: &GenericVars) -> String {
        match self {
            Pattern::Name(n, _) if n == "Sized" => {
                "str, list, tuple, dict, set, range or tensor".into()
            }
            Pattern::Name(n, _) if n == "Number" => "int or float".into(),
            Pattern::Name(n, ts) if n == "Iterable" || n == "Sequence" => format!(
                "{n}[{}]",
                ts.first()
                    .map(|t| t.instantiate_fast(vars).to_string())
                    .unwrap_or("Any".into())
            ),
            Pattern::Name(n, _) if n == "MappingOrPairs" => {
                "dict or iterable of key/value pairs".into()
            }
            _ => self.instantiate_fast(vars).to_string(),
        }
    }

    pub(crate) fn instantiate_fast(&self, vars: &GenericVars) -> Ty {
        match self {
            Pattern::Union(ts) => ts
                .iter()
                .map(|p| p.instantiate_fast(vars))
                .fold(Ty::Unknown, |a, b| join(&a, &b)),
            Pattern::Function(ps, r) => Ty::Function(Box::new(FunctionType {
                params: ps.iter().map(|p| p.instantiate_fast(vars)).collect(),
                returns: r.instantiate_fast(vars),
                names: (0..ps.len()).map(|i| format!("arg{i}")).collect(),
                defaults: vec![false; ps.len()],
                origin: None,
            })),
            Pattern::Name(n, ts) => {
                let arg = |i: usize| {
                    ts.get(i)
                        .map(|p| p.instantiate_fast(vars))
                        .unwrap_or(Ty::Unknown)
                };
                match n.as_str() {
                    "T" | "K" | "V" => vars.get(n).cloned().unwrap_or(Ty::Unknown),
                    "int" => Ty::Int,
                    "float" => Ty::Float,
                    "bool" => Ty::Bool,
                    "str" => Ty::Str,
                    "None" => Ty::None,
                    "range" => Ty::Range,
                    "dtype" => Ty::Dtype,
                    "type" => Ty::Type,
                    "list" => Ty::list(arg(0)),
                    "set" => Ty::Set(Box::new(arg(0))),
                    "dict" => Ty::Dict(Box::new(arg(0)), Box::new(arg(1))),
                    "tuple" => {
                        if ts.len() == 2 && matches!(&ts[1], Pattern::Name(n, _) if n == "...") {
                            Ty::TupleOf(Box::new(arg(0)))
                        } else if ts.is_empty() {
                            Ty::TupleOf(Box::new(Ty::Any))
                        } else {
                            Ty::Tuple(ts.iter().map(|p| p.instantiate_fast(vars)).collect())
                        }
                    }
                    "tensor" => Ty::Tensor {
                        dtype: None,
                        shape: None,
                    },
                    _ => Ty::Any,
                }
            }
        }
    }

    pub(crate) fn matches_fast(&self, t: &Ty, vars: &mut GenericVars) -> bool {
        if matches!(t, Ty::Any | Ty::Unknown) {
            return true;
        }
        match self {
            Pattern::Union(ps) => ps.iter().any(|p| {
                let mut copy = vars.clone();
                if p.matches_fast(t, &mut copy) {
                    *vars = copy;
                    true
                } else {
                    false
                }
            }),
            Pattern::Function(ps, r) => match t {
                Ty::None => true,
                Ty::Function(f) => {
                    ps.len() == f.params.len()
                        && ps.iter().zip(&f.params).all(|(p, t)| p.matches_fast(t, vars))
                        && r.matches_fast(&f.returns, vars)
                }
                Ty::Builtin { .. } => true,
                _ => false,
            },
            Pattern::Name(n, ps) => match n.as_str() {
                "T" | "K" | "V" => {
                    let old = vars.get(n).cloned().unwrap_or(Ty::Unknown);
                    if !accepts(&old, t) && !accepts(t, &old) {
                        return false;
                    }
                    vars.insert(n, join(&old, t));
                    true
                }
                "Any" => true,
                "Number" => matches!(t, Ty::Int | Ty::Float),
                "Sized" => t.element().is_some(),
                "Iterable" | "Sequence" => {
                    if let Some(e) = t.element() {
                        ps.first().is_none_or(|p| p.matches_fast(&e, vars))
                    } else {
                        false
                    }
                }
                "MappingOrPairs" => {
                    let pair = match t {
                        Ty::Dict(k, v) => Some(((**k).clone(), (**v).clone())),
                        _ => match t.element() {
                            Some(Ty::Tuple(ts)) if ts.len() == 2 => {
                                Some((ts[0].clone(), ts[1].clone()))
                            }
                            _ => None,
                        },
                    };
                    pair.is_some_and(|(k, v)| {
                        ps.first().is_none_or(|p| p.matches_fast(&k, vars))
                            && ps.get(1).is_none_or(|p| p.matches_fast(&v, vars))
                    })
                }
                "list" | "set" => {
                    t.receiver() == Some(n)
                        && ps
                            .first()
                            .is_none_or(|p| p.matches_fast(&t.element().unwrap(), vars))
                }
                "dict" => match t {
                    Ty::Dict(k, v) => {
                        ps.first().is_none_or(|p| p.matches_fast(k, vars))
                            && ps.get(1).is_none_or(|p| p.matches_fast(v, vars))
                    }
                    _ => false,
                },
                "tuple" => match t {
                    Ty::Tuple(ts) => {
                        if ps.is_empty() {
                            true
                        } else if ps.len() == 2 && matches!(&ps[1], Pattern::Name(n, _) if n == "...") {
                            ts.iter().all(|t| ps[0].matches_fast(t, vars))
                        } else {
                            ps.len() == ts.len()
                                && ps.iter().zip(ts).all(|(p, t)| p.matches_fast(t, vars))
                        }
                    }
                    Ty::TupleOf(t) => ps.first().is_none_or(|p| p.matches_fast(t, vars)),
                    _ => false,
                },
                "tensor" => matches!(t, Ty::Tensor { .. }),
                "type" => matches!(t, Ty::Type | Ty::Builtin { .. }),
                "dtype" => matches!(t, Ty::Dtype | Ty::Builtin { .. }),
                _ => accepts(&self.instantiate_fast(vars), t),
            },
        }
    }

    #[allow(dead_code)]
    pub fn description(&self, vars: &HashMap<String, Ty>) -> String {
        match self {
            Pattern::Name(n, _) if n == "Sized" => {
                "str, list, tuple, dict, set, range or tensor".into()
            }
            Pattern::Name(n, _) if n == "Number" => "int or float".into(),
            Pattern::Name(n, ts) if n == "Iterable" || n == "Sequence" => format!(
                "{n}[{}]",
                ts.first()
                    .map(|t| t.instantiate(vars).to_string())
                    .unwrap_or("Any".into())
            ),
            Pattern::Name(n, _) if n == "MappingOrPairs" => {
                "dict or iterable of key/value pairs".into()
            }
            _ => self.instantiate(vars).to_string(),
        }
    }
    pub fn instantiate(&self, vars: &HashMap<String, Ty>) -> Ty {
        match self {
            Pattern::Union(ts) => ts
                .iter()
                .map(|p| p.instantiate(vars))
                .fold(Ty::Unknown, |a, b| join(&a, &b)),
            Pattern::Function(ps, r) => Ty::Function(Box::new(FunctionType {
                params: ps.iter().map(|p| p.instantiate(vars)).collect(),
                returns: r.instantiate(vars),
                names: (0..ps.len()).map(|i| format!("arg{i}")).collect(),
                defaults: vec![false; ps.len()],
                origin: None,
            })),
            Pattern::Name(n, ts) => {
                let arg = |i: usize| {
                    ts.get(i)
                        .map(|p| p.instantiate(vars))
                        .unwrap_or(Ty::Unknown)
                };
                match n.as_str() {
                    "T" | "K" | "V" => vars.get(n).cloned().unwrap_or(Ty::Unknown),
                    "int" => Ty::Int,
                    "float" => Ty::Float,
                    "bool" => Ty::Bool,
                    "str" => Ty::Str,
                    "None" => Ty::None,
                    "range" => Ty::Range,
                    "dtype" => Ty::Dtype,
                    "type" => Ty::Type,
                    "list" => Ty::list(arg(0)),
                    "set" => Ty::Set(Box::new(arg(0))),
                    "dict" => Ty::Dict(Box::new(arg(0)), Box::new(arg(1))),
                    "tuple" => {
                        if ts.len() == 2 && matches!(&ts[1],Pattern::Name(n,_) if n=="...") {
                            Ty::TupleOf(Box::new(arg(0)))
                        } else if ts.is_empty() {
                            Ty::TupleOf(Box::new(Ty::Any))
                        } else {
                            Ty::Tuple(ts.iter().map(|p| p.instantiate(vars)).collect())
                        }
                    }
                    "tensor" => Ty::Tensor {
                        dtype: None,
                        shape: None,
                    },
                    _ => Ty::Any,
                }
            }
        }
    }
    /// Matches one overload while collecting generic substitutions. Dynamic inputs remain
    /// dynamic, but do not erase types inferred from another argument in the same overload.
    #[allow(dead_code)]
    pub fn matches(&self, t: &Ty, vars: &mut HashMap<String, Ty>) -> bool {
        if matches!(t, Ty::Any | Ty::Unknown) {
            return true;
        }
        match self {
            Pattern::Union(ps) => ps.iter().any(|p| {
                let mut copy = vars.clone();
                if p.matches(t, &mut copy) {
                    *vars = copy;
                    true
                } else {
                    false
                }
            }),
            Pattern::Function(ps, r) => match t {
                Ty::None => true,
                Ty::Function(f) => {
                    ps.len() == f.params.len()
                        && ps.iter().zip(&f.params).all(|(p, t)| p.matches(t, vars))
                        && r.matches(&f.returns, vars)
                }
                Ty::Builtin { .. } => true,
                _ => false,
            },
            Pattern::Name(n, ps) => match n.as_str() {
                "T" | "K" | "V" => {
                    let old = vars.get(n).cloned().unwrap_or(Ty::Unknown);
                    if !accepts(&old, t) && !accepts(t, &old) {
                        return false;
                    }
                    vars.insert(n.clone(), join(&old, t));
                    true
                }
                "Any" => true,
                "Number" => matches!(t, Ty::Int | Ty::Float),
                "Sized" => t.element().is_some(),
                "Iterable" | "Sequence" => {
                    if let Some(e) = t.element() {
                        ps.first().is_none_or(|p| p.matches(&e, vars))
                    } else {
                        false
                    }
                }
                "MappingOrPairs" => {
                    let pair = match t {
                        Ty::Dict(k, v) => Some(((**k).clone(), (**v).clone())),
                        _ => match t.element() {
                            Some(Ty::Tuple(ts)) if ts.len() == 2 => {
                                Some((ts[0].clone(), ts[1].clone()))
                            }
                            _ => None,
                        },
                    };
                    pair.is_some_and(|(k, v)| {
                        ps.first().is_none_or(|p| p.matches(&k, vars))
                            && ps.get(1).is_none_or(|p| p.matches(&v, vars))
                    })
                }
                "list" | "set" => {
                    t.receiver() == Some(n)
                        && ps
                            .first()
                            .is_none_or(|p| p.matches(&t.element().unwrap(), vars))
                }
                "dict" => match t {
                    Ty::Dict(k, v) => {
                        ps.first().is_none_or(|p| p.matches(k, vars))
                            && ps.get(1).is_none_or(|p| p.matches(v, vars))
                    }
                    _ => false,
                },
                "tuple" => match t {
                    Ty::Tuple(ts) => {
                        if ps.is_empty() {
                            true
                        } else if ps.len() == 2 && matches!(&ps[1],Pattern::Name(n,_) if n=="...") {
                            ts.iter().all(|t| ps[0].matches(t, vars))
                        } else {
                            ps.len() == ts.len()
                                && ps.iter().zip(ts).all(|(p, t)| p.matches(t, vars))
                        }
                    }
                    Ty::TupleOf(t) => ps.first().is_none_or(|p| p.matches(t, vars)),
                    _ => false,
                },
                "tensor" => matches!(t, Ty::Tensor { .. }),
                "type" => matches!(t, Ty::Type | Ty::Builtin { .. }),
                "dtype" => matches!(t, Ty::Dtype | Ty::Builtin { .. }),
                _ => accepts(&self.instantiate(vars), t),
            },
        }
    }
}
