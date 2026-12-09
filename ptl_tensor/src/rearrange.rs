//! einops-style `rearrange` patterns: `"B C H W -> B (C H W)"`.
//!
//! Grammar: `side -> side`; a side is a list of axis names and parenthesised
//! groups (`(C H W)`); `()` is an axis of size 1. Every name appears once on
//! each side. A left group splits one axis; at most one name in it may have
//! an unknown size, the others come from `sizes`. A right group merges axes.
//! Errors are X409 (`ErrorKind::Pattern`) or X408 for sizes that do not fit.

use crate::error::{bail, Result};
use crate::tensor::Tensor;

fn parse_side(side: &str) -> Result<Vec<Vec<String>>> {
    let mut axes = Vec::new();
    let mut group: Option<Vec<String>> = None;
    let mut chars = side.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '(' {
            chars.next();
            if group.is_some() {
                bail!(Pattern, "rearrange: nested parentheses in '{}'", side.trim())
            }
            group = Some(Vec::new());
        } else if c == ')' {
            chars.next();
            match group.take() {
                Some(g) => axes.push(g),
                None => bail!(Pattern, "rearrange: unmatched ')' in '{}'", side.trim()),
            }
        } else if c.is_alphanumeric() || c == '_' {
            let mut name = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_alphanumeric() || c == '_' {
                    name.push(c);
                    chars.next();
                } else {
                    break;
                }
            }
            if name.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                bail!(Pattern, "rearrange: axis names cannot start with a digit ('{}'); use '()' for a size-1 axis", name)
            }
            match group.as_mut() {
                Some(g) => g.push(name),
                None => axes.push(vec![name]),
            }
        } else {
            bail!(Pattern, "rearrange: unexpected '{}' in '{}' (only names, '(', ')' and '->')", c, side.trim())
        }
    }
    if group.is_some() {
        bail!(Pattern, "rearrange: unclosed '(' in '{}'", side.trim())
    }
    Ok(axes)
}

fn check_unique(axes: &[Vec<String>], side: &str) -> Result<Vec<String>> {
    let names: Vec<String> = axes.iter().flatten().cloned().collect();
    for (i, n) in names.iter().enumerate() {
        if names[..i].contains(n) {
            bail!(Pattern, "rearrange: axis '{}' appears twice on the {} side", n, side)
        }
    }
    Ok(names)
}

/// Apply a rearrange pattern. `sizes` gives sizes for names that a left
/// group splits (`"(B N) D -> B N D"` needs `N` or `B`).
pub fn rearrange(x: &Tensor, pattern: &str, sizes: &[(&str, usize)]) -> Result<Tensor> {
    let Some((lhs, rhs)) = pattern.split_once("->") else {
        bail!(Pattern, "rearrange: pattern '{}' has no '->'", pattern)
    };
    let (la, ra) = (parse_side(lhs)?, parse_side(rhs)?);
    if la.len() != x.ndim() {
        crate::error::bail_shapes!(
            Pattern,
            x.shape(),
            &[],
            "rearrange: left side '{}' names {} axes, the tensor has {} (shape {:?})",
            lhs.trim(),
            la.len(),
            x.ndim(),
            x.shape()
        )
    }
    let ln = check_unique(&la, "left")?;
    let rn = check_unique(&ra, "right")?;
    for n in &ln {
        if !rn.contains(n) {
            bail!(Pattern, "rearrange: axis '{}' is on the left side only", n)
        }
    }
    for n in &rn {
        if !ln.contains(n) {
            bail!(Pattern, "rearrange: axis '{}' is on the right side only", n)
        }
    }
    for (n, _) in sizes {
        if !ln.iter().any(|l| l == n) {
            bail!(Pattern, "rearrange: size given for '{}', which is not in the pattern", n)
        }
    }
    // Size of every elementary axis.
    let given = |n: &str| sizes.iter().find(|(s, _)| *s == n).map(|&(_, v)| v);
    let mut elem: Vec<(String, usize)> = Vec::new();
    for (group, &d) in la.iter().zip(x.shape()) {
        let unknown: Vec<&String> = group.iter().filter(|n| given(n).is_none()).collect();
        let known: usize = group.iter().filter_map(|n| given(n)).product();
        match (group.len(), unknown.len()) {
            (0, _) => {
                if d != 1 {
                    bail!(Reshape, "rearrange: '()' needs an axis of size 1, got {}", d)
                }
            }
            (1, 1) => elem.push((group[0].clone(), d)),
            (_, 0) => {
                if known != d {
                    bail!(Reshape, "rearrange: sizes of ({}) multiply to {}, the axis has {}", group.join(" "), known, d)
                }
                elem.extend(group.iter().map(|n| (n.clone(), given(n).unwrap())));
            }
            (_, 1) => {
                if known == 0 || d % known != 0 {
                    bail!(Reshape, "rearrange: axis of size {} cannot split into ({}) with the given sizes", d, group.join(" "))
                }
                elem.extend(group.iter().map(|n| (n.clone(), given(n).unwrap_or(d / known))));
            }
            _ => bail!(
                Pattern,
                "rearrange: group ({}) has {} unknown sizes; pass all but one, e.g. sizes=[(\"{}\", ..)]",
                group.join(" "),
                unknown.len(),
                unknown[0]
            ),
        }
    }
    let esizes: Vec<isize> = elem.iter().map(|(_, d)| *d as isize).collect();
    let split = x.reshape(&esizes)?;
    let perm: Vec<usize> = rn.iter().map(|n| elem.iter().position(|(e, _)| e == n).unwrap()).collect();
    let moved = split.permute(&perm)?;
    let out: Vec<isize> = ra
        .iter()
        .map(|g| g.iter().map(|n| elem.iter().find(|(e, _)| e == n).unwrap().1).product::<usize>() as isize)
        .collect();
    moved.reshape(&out)
}
