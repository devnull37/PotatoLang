use super::{quotient, D, DimSolver, Proof};
use std::collections::{BTreeMap, BTreeSet};

fn parse(text: &str) -> Result<Vec<Vec<String>>, String> {
    let mut groups = Vec::new(); let mut group = Vec::new(); let mut word = String::new(); let mut grouped = false;
    let flush = |word: &mut String, group: &mut Vec<String>, groups: &mut Vec<Vec<String>>, grouped: bool| {
        if !word.is_empty() { if grouped { group.push(std::mem::take(word)); } else { groups.push(vec![std::mem::take(word)]); } }
    };
    for c in text.chars().chain(std::iter::once(' ')) {
        match c {
            '(' => { flush(&mut word,&mut group,&mut groups,grouped); if grouped { return Err("nested rearrange groups".into()); } grouped = true; }
            ')' => { flush(&mut word,&mut group,&mut groups,grouped); if !grouped || group.is_empty() { return Err("unmatched or empty rearrange group".into()); } groups.push(std::mem::take(&mut group)); grouped = false; }
            c if c.is_whitespace() => flush(&mut word,&mut group,&mut groups,grouped),
            c if c.is_ascii_alphanumeric() || matches!(c,'_'|'.') => word.push(c),
            _ => return Err("invalid rearrange axis character".into()),
        }
    }
    if grouped { return Err("unclosed rearrange group".into()); }
    Ok(groups)
}
pub(super) fn infer(ds: &[D], pattern: &str, sizes: &BTreeMap<String,D>, solver: &mut DimSolver) -> Result<Vec<D>,String> {
    let (left,right) = pattern.split_once("->").ok_or("rearrange pattern needs one ->")?;
    if right.contains("->") { return Err("rearrange pattern has multiple arrows".into()); }
    let (mut left,mut right) = (parse(left)?,parse(right)?);
    let left_ellipsis = left.iter().position(|g| g == &["..."]);
    let right_ellipsis = right.iter().position(|g| g == &["..."]);
    if left.iter().flatten().filter(|n| n.as_str() == "...").count() > 1 || right.iter().flatten().filter(|n| n.as_str() == "...").count() > 1 { return Err("duplicate rearrange ellipsis".into()); }
    match (left_ellipsis,right_ellipsis) {
        (Some(l),Some(r)) => {
            let count = ds.len().checked_sub(left.len()-1).ok_or("rearrange input rank mismatch")?;
            let groups: Vec<_> = (0..count).map(|i| vec![format!("$ellipsis{i}")]).collect();
            left.splice(l..l+1,groups.clone()); right.splice(r..r+1,groups);
        }
        (None,None) => {}
        _ => return Err("rearrange ellipsis must appear on both sides".into()),
    }
    if left.len() != ds.len() { return Err("rearrange input rank mismatch".into()); }
    fn names(groups: &[Vec<String>]) -> Result<BTreeSet<String>,String> {
        let mut names = BTreeSet::new();
        for n in groups.iter().flatten() {
            if n == "1" { continue; }
            if n.parse::<i64>().is_ok() { return Err("only singleton literal axes are supported".into()); }
            if !names.insert(n.clone()) { return Err(format!("duplicate rearrange axis `{n}`")); }
        }
        Ok(names)
    }
    if names(&left)? != names(&right)? { return Err("rearrange must preserve every named axis".into()); }
    let mut dims = sizes.clone();
    for (group,d) in left.iter().zip(ds) {
        if group.len() == 1 {
            let n = &group[0];
            if n == "1" { if solver.prove(d,&D::Fixed(1)) == Proof::Different { return Err("rearrange singleton input is not size one".into()); } }
            else { if let Some(size) = dims.get(n) { if solver.prove(size,d) == Proof::Different { return Err(format!("rearrange size for `{n}` differs from input")); } } dims.insert(n.clone(),d.clone()); }
            continue;
        }
        let missing: Vec<_> = group.iter().filter(|n| n.as_str() != "1" && !dims.contains_key(*n)).cloned().collect();
        if missing.len() > 1 { return Err("splitting a rearrange group needs sizes for all but one axis".into()); }
        let known = D::product(group.iter().filter_map(|n| if n == "1" { Some(D::Fixed(1)) } else { dims.get(n).cloned() }));
        if let Some(n) = missing.first() {
            let dim = quotient(d,&known).unwrap_or(D::Unknown);
            if dim == D::Unknown && matches!((d,&known),(D::Fixed(_),D::Fixed(_))) { return Err("rearrange group product does not divide the input dimension".into()); }
            dims.insert(n.clone(),dim);
        } else if solver.equate_product(known,d.clone()) == Proof::Different { return Err("rearrange group product differs from input dimension".into()); }
    }
    for n in sizes.keys() { if !left.iter().flatten().any(|x| x == n) { return Err(format!("unused rearrange size `{n}`")); } }
    Ok(right.iter().map(|group| D::product(group.iter().map(|n| if n == "1" { D::Fixed(1) } else { dims.get(n).cloned().unwrap_or(D::Unknown) }))).collect())
}
