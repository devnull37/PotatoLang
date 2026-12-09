//! A1: compiler verification before fix publication (DESIGN-YUKON §3.3).
//!
//! The project verifier uses an in-memory overlay and never writes files. Consumers supply the
//! parser and the complete checker, so F8/F9 can include their diagnostics without coupling this
//! module to an execution tier. Placeholder templates are deliberately not executable fixes.
use crate::error::diag::{apply_edits, App, Diag, Fix};
use std::collections::BTreeMap;

pub type Sources = BTreeMap<String, String>;

/// Apply every file in a fix atomically to a fresh overlay. Unknown files, empty edits,
/// invalid Unicode scalar spans and overlaps fail before any overlay can escape.
pub fn apply_project(sources: &Sources, fix: &Fix) -> Result<Sources, String> {
    if fix.edits.is_empty() { return Err("a fix must contain an edit".into()); }
    let mut after = sources.clone();
    for file in fix.files() {
        let source = sources.get(file).ok_or_else(|| format!("fix targets an unloaded file: {file}"))?;
        after.insert(file.into(), apply_edits(source, file, &fix.edits)?);
    }
    Ok(after)
}

/// A machine repair must reduce its own code and introduce no new error root cause. Compare
/// diagnostic messages as well as code counts: replacing an old E123 with a new E123 is unsafe.
/// Spans are excluded because inserting a line shifts otherwise unchanged diagnostics.
pub fn machine_preserves_errors(before: &[Diag], after: &[Diag], code: &str) -> bool {
    let own = |ds: &[Diag]| ds.iter().filter(|d| d.code == code).count();
    if own(after) >= own(before) { return false; }
    let roots = |ds: &[Diag]| {
        let mut counts = BTreeMap::new();
        for d in ds.iter().filter(|d| d.is_error()) {
            *counts.entry((d.code.clone(), d.msg.clone())).or_insert(0usize) += 1;
        }
        counts
    };
    let baseline = roots(before);
    roots(after).iter().all(|(root, count)| *count <= baseline.get(root).copied().unwrap_or(0))
}

/// Retain verified fixes only. All executable fixes must leave every touched file parseable.
/// A machine fix also clears its own occurrence without adding an error. A maybe fix only
/// guarantees parsing. Placeholder entries must contain a visible hole and are never applied.
///
/// Callbacks must return diagnostics without calling this function recursively.
pub fn verify_project(
    diags: &mut [Diag], sources: &Sources,
    mut parse: impl FnMut(&str, &str) -> Vec<Diag>,
    mut check: impl FnMut(&Sources) -> Vec<Diag>,
) {
    let baseline = diags.to_vec();
    for diag in diags {
        diag.fixes.retain(|fix| {
            if fix.app == App::Placeholder {
                return !fix.edits.is_empty() && fix.edits.iter().any(|e| e.new.contains('⟨') && e.new.contains('⟩'));
            }
            let Ok(after) = apply_project(sources, fix) else { return false; };
            if fix.files().iter().any(|file| parse(&after[*file], file).iter().any(Diag::is_error)) { return false; }
            fix.app == App::Maybe || machine_preserves_errors(&baseline, &check(&after), &diag.code)
        });
    }
}

// Diagnose a candidate without recursively verifying all its remaining fixes. Normalization
// gives equivalent canonical syntax; these diagnostics are used only for root-cause comparison,
// so their canonical spans never escape as published source locations.
fn candidate_diags(source: &str, file: &str, typed: bool) -> Vec<Diag> {
    let normalized = crate::fmt::foreign::normalize(source, file);
    let (program, mut diags) = crate::yukon::parser::parse_program(&normalized.source, file);
    diags.extend(normalized.diags);
    let resolution = crate::yukon::resolver::resolve_program(&program, &normalized.source, file);
    diags.extend(resolution.diags.iter().cloned());
    diags.extend(crate::yukon::ml::warnings(&program, &resolution, &normalized.source, file));
    if typed {
        diags.extend(crate::yukon::checker::infer_program(&program, &resolution, &normalized.source, file).1);
    }
    crate::error::diag::sort_diags(&mut diags);
    diags
}
fn parses(source: &str, file: &str) -> Vec<Diag> {
    let normalized = crate::fmt::foreign::normalize(source, file);
    let (_, mut diags) = crate::yukon::parser::parse_program(&normalized.source, file);
    diags.extend(normalized.diags);
    diags
}

/// A1 publication entry point for the parser/resolver. Original spans are retained; candidates
/// are checked without recursive fix verification. Sibling imports remain resolver-owned.
pub fn check_program(source: &str, file: &str) -> crate::yukon::resolver::CheckedProgram {
    let (program, mut diags) = crate::yukon::parse_program(source, file);
    let mut resolution = crate::yukon::resolver::resolve_program(&program, source, file);
    let ml = crate::yukon::ml::warnings(&program, &resolution, source, file);
    resolution.diags.extend(ml);
    diags.extend(resolution.diags.iter().cloned());
    crate::error::diag::sort_diags(&mut diags);
    let sources = Sources::from([(file.to_string(), source.to_string())]);
    verify_project(&mut diags, &sources, parses,
        |after| candidate_diags(&after[file], file, false));
    for d in &mut resolution.diags {
        if let Some(v) = diags.iter().find(|v| v.code == d.code && v.at == d.at && v.msg == d.msg) {
            d.fixes = v.fixes.clone();
        }
    }
    crate::yukon::resolver::CheckedProgram { program, resolution, diags }
}

/// Full type-check publication entry point (F8), with one final verification over all stages.
pub fn check_typed_program(source: &str, file: &str) -> crate::yukon::checker::TypedProgram {
    let checked = check_program(source, file);
    let (mut hir, mut types) = crate::yukon::checker::infer_program(&checked.program, &checked.resolution, source, file);
    let mut diags = checked.diags;
    diags.append(&mut types);
    crate::error::diag::sort_diags(&mut diags);
    let sources = Sources::from([(file.to_string(), source.to_string())]);
    verify_project(&mut diags, &sources, parses,
        |after| candidate_diags(&after[file], file, true));
    for d in &mut hir.resolution.diags {
        if let Some(v) = diags.iter().find(|v| v.code == d.code && v.at == d.at && v.msg == d.msg) {
            d.fixes = v.fixes.clone();
        }
    }
    crate::yukon::checker::TypedProgram { hir, diags }
}
