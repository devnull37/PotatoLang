//! `ptl.types/2` and typed-hole scope queries (`ptl.scope/2`).
use super::{
    ast::Pos,
    hir::{Hir, Ty},
    resolver::BindingKind,
    signatures::registry,
};
use crate::error::json_str;
use std::collections::{HashMap, HashSet};
#[derive(Debug, Clone)]
pub struct ScopeName {
    pub name: String,
    pub ty: Ty,
    pub kind: String,
}
#[derive(Debug, Clone)]
pub struct ScopeView {
    pub at: String,
    pub expected: Ty,
    pub names: Vec<ScopeName>,
}
impl ScopeView {
    pub fn to_json(&self) -> String {
        let names = self
            .names
            .iter()
            .map(|n| {
                format!(
                    "{{\"name\":{},\"type\":{},\"kind\":{}}}",
                    json_str(&n.name),
                    json_str(&n.ty.to_string()),
                    json_str(&n.kind)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "{{\"schema\":\"ptl.scope/2\",\"at\":{},\"expected\":{},\"names\":[{names}]}}",
            json_str(&self.at),
            json_str(&self.expected.to_string())
        )
    }
}
fn contains(p: Pos, line: u32, col: u32) -> bool {
    (p.line, p.col) <= (line, col) && (line, col) < (p.end_line, p.end_col)
}
fn extent(p: Pos) -> (u32, u32) {
    (
        p.end_line - p.line,
        if p.line == p.end_line {
            p.end_col - p.col
        } else {
            p.end_col
        },
    )
}
pub fn type_at(hir: &Hir, file: &str, line: u32, col: u32) -> ScopeView {
    let scope = hir
        .resolution
        .scope_at
        .iter()
        .filter(|(p, _)| contains(**p, line, col))
        .min_by_key(|(p, _)| extent(**p))
        .map(|(_, s)| *s)
        .unwrap_or(0);
    let expected = hir
        .expected
        .iter()
        .filter(|(p, _)| contains(**p, line, col))
        .min_by_key(|(p, _)| extent(**p))
        .map(|(_, t)| t.clone())
        .or_else(|| {
            hir.expressions
                .iter()
                .filter(|(p, _)| contains(**p, line, col))
                .min_by_key(|(p, _)| extent(**p))
                .map(|(_, t)| t.clone())
        })
        .unwrap_or(Ty::Any);
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    let mut current = Some(scope);
    while let Some(s) = current {
        for id in &hir.resolution.scopes[s].bindings {
            let b = &hir.resolution.bindings[*id];
            if (b.pos.line, b.pos.col) > (line, col)
                && !matches!(
                    b.kind,
                    BindingKind::Function
                        | BindingKind::Record
                        | BindingKind::Param
                        | BindingKind::MutableParam
                )
            {
                continue;
            }
            if seen.insert(b.name.clone()) {
                let kind = match b.kind {
                    BindingKind::Let => "let",
                    BindingKind::Var => "var",
                    BindingKind::Param | BindingKind::MutableParam => "param",
                    BindingKind::Loop => "loop",
                    BindingKind::Function => "fn",
                    BindingKind::Record => "type",
                    BindingKind::Import => "module",
                };
                names.push(ScopeName {
                    name: b.name.clone(),
                    ty: hir.bindings[*id].clone(),
                    kind: kind.into(),
                });
            }
        }
        current = hir.resolution.scopes[s].parent;
    }
    for b in registry().entries {
        if !b.receiver.is_empty() || !seen.insert(b.name.to_string()) {
            continue;
        }
        let ty = b
            .constant()
            .map(|p| p.instantiate(&HashMap::new()))
            .unwrap_or_else(|| Ty::Builtin {
                name: b.name.to_string(),
                receiver: None,
            });
        names.push(ScopeName {
            name: b.name.to_string(),
            ty,
            kind: "builtin".into(),
        });
    }
    names.sort_by(|a, b| a.name.cmp(&b.name));
    ScopeView {
        at: Pos::new(line, col, line, col).span(file).render(),
        expected,
        names,
    }
}
