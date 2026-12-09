//! A3: bounded, in-memory fix loop (DESIGN-YUKON §3.5). Each pass is guarded
//! against parse failures and new error roots, including errors introduced by formatting.
use crate::error::{Diag, Span};
use crate::error::diag::{sort_diags, App, Fix};
use crate::error::envelope::{Applied, FixReport, Skipped};
use crate::error::registry::fixes::{apply_project, Sources};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const MAX_PASSES: usize = 5;
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Empty means every diagnostic code. Fix identifiers are not diagnostic codes.
    pub only: BTreeSet<String>,
    /// Include maybe fixes in addition to machine fixes. Placeholders are never applied.
    pub maybe: bool,
    pub dry_run: bool,
}
#[derive(Debug, Clone)]
pub struct PreparedFix { pub sources: Sources, pub report: FixReport }

fn check(sources: &Sources) -> Vec<Diag> {
    // A1 is the publication boundary: its candidates are diagnosed without recursively
    // verifying their remaining fixes. Use the project loader when an overlay spans files.
    if let Some((file, source)) = sources.iter().next().filter(|_| sources.len() == 1) {
        let mut checked = crate::error::registry::fixes::check_typed_program(source, file);
        checked.diags.extend(crate::testing::warnings::warnings(&checked.hir.program, &checked.hir.resolution, source, file));
        sort_diags(&mut checked.diags);
        return checked.diags;
    }
    let mut diags = Vec::new();
    for (file, source) in sources {
        let mut loader = |p: &Path| {
            sources.iter().find(|(f, _)| super::same_file(f, &p.to_string_lossy()))
                .map(|(_, s)| s.clone()).map(Ok)
                .unwrap_or_else(|| std::fs::read_to_string(p).map_err(|e| e.to_string()))
        };
        diags.extend(crate::yukon::check_typed_with_loader(source, file, &mut loader).diags);
    }
    sort_diags(&mut diags); diags
}
fn no_new_errors(before: &[Diag], after: &[Diag]) -> bool {
    let mut roots = BTreeMap::new();
    for d in before.iter().filter(|d| d.is_error()) {
        *roots.entry((d.file(), &d.code, &d.msg)).or_insert(0usize) += 1;
    }
    for d in after.iter().filter(|d| d.is_error()) {
        let Some(n) = roots.get_mut(&(d.file(), &d.code, &d.msg)) else { return false };
        if *n == 0 { return false; } *n -= 1;
    }
    true
}
fn skip(report: &mut FixReport, id: &str, reason: impl Into<String>) {
    let item = Skipped { id: id.into(), reason: reason.into() };
    if !report.skipped.contains(&item) { report.skipped.push(item); }
}
/// Canonicalize only declarations whose source changed during this pass. Top-level
/// statements without selectors receive their exact diagnostic edits only.
fn format_touched(before: &Sources, after: &mut Sources) -> Result<(), String> {
    for (file, source) in after.iter_mut() {
        if before[file] == *source { continue; }
        let (old, _) = crate::yukon::parse_program(&before[file], file);
        let (program, ds) = crate::yukon::parse_program(source, file);
        if ds.iter().any(Diag::is_error) { return Err("result does not parse".into()); }
        let old = super::raw_symbols(&old, &before[file], file);
        let mut replacements = Vec::new(); let mut seen = BTreeSet::new();
        for item in super::raw_symbols(&program, source, file) {
            if !seen.insert((item.start, item.end)) { continue; }
            if old.iter().any(|s| s.sym == item.sym && before[file][s.start..s.end] == source[item.start..item.end]) { continue; }
            let text = super::symbol_text(&program, source, &item);
            replacements.push(super::Replacement { start: item.start, end: item.end, new: text.trim_end_matches('\n').into() });
        }
        *source = super::apply(source, replacements).map_err(|_| "formatting ranges overlap")?;
    }
    Ok(())
}
fn candidate(sources: &Sources, fixes: &[Fix]) -> Result<Sources, String> {
    let edits = fixes.iter().flat_map(|f| f.edits.iter().cloned()).collect();
    let mut after = apply_project(sources, &Fix { id: "batch".into(), title: "batch".into(), app: App::Machine, edits })?;
    format_touched(sources, &mut after)?;
    for (file, source) in &after {
        if sources[file] != *source && crate::yukon::parse_program(source, file).1.iter().any(Diag::is_error) {
            return Err("result does not parse after formatting".into());
        }
    }
    Ok(after)
}
/// Prepare every pass without writing. Also used by MCP and acceptance tests.
pub fn prepare(sources: &Sources, options: &Options) -> PreparedFix {
    prepare_with(sources, options, check)
}
fn prepare_with(sources: &Sources, options: &Options, mut diagnose: impl FnMut(&Sources) -> Vec<Diag>) -> PreparedFix {
    let mut current = sources.clone();
    let mut report = FixReport { applied: vec![], skipped: vec![], remaining: vec![], diff: String::new() };
    let mut diags = diagnose(&current); sort_diags(&mut diags);
    for _ in 0..MAX_PASSES {
        let mut selected: Vec<(Diag, Fix)> = Vec::new();
        for d in &diags {
            if !options.only.is_empty() && !options.only.contains(&d.code) { continue; }
            for f in &d.fixes {
                if f.app == App::Placeholder { skip(&mut report, &f.id, "placeholder fixes are never automatic"); continue; }
                if f.app == App::Maybe && !options.maybe { skip(&mut report, &f.id, "requires --level maybe"); continue; }
                // Multiple diagnostics can advertise the same declaration repair.
                if !selected.iter().any(|(_, old)| old.edits == f.edits) { selected.push((d.clone(), f.clone())); }
                break; // best eligible alternative only
            }
        }
        if selected.is_empty() { break; }
        let mut rejected = BTreeSet::new();
        for (i, (_, f)) in selected.iter().enumerate() {
            if let Err(reason) = apply_project(&current, f) {
                skip(&mut report, &f.id, &reason); rejected.insert(i);
                if reason.contains("overlap") { report.remaining.push(Diag::new("A605", "overlapping fix edits refused").at(f.edits[0].at.clone())); }
            }
            for (j, (_, g)) in selected.iter().enumerate().take(i) {
                let mut both = f.clone(); both.edits.extend(g.edits.clone());
                if apply_project(&current, &both).is_err_and(|e| e.contains("overlap")) {
                    rejected.insert(i); rejected.insert(j);
                    skip(&mut report, &f.id, "A605: overlaps another selected fix");
                    skip(&mut report, &g.id, "A605: overlaps another selected fix");
                    report.remaining.push(Diag::new("A605", "overlapping fix edits refused").at(f.edits[0].at.clone()));
                }
            }
        }
        selected = selected.into_iter().enumerate().filter_map(|(i, f)| (!rejected.contains(&i)).then_some(f)).collect();
        if selected.is_empty() { break; }
        let all: Vec<_> = selected.iter().map(|(_, f)| f.clone()).collect();
        let batch = candidate(&current, &all).map(|s| { let ds = diagnose(&s); (s, ds) });
        let mut accepted = Vec::new();
        let (next, next_diags) = match batch {
            Ok((s, ds)) if s != current && no_new_errors(&diags, &ds) => { accepted = selected; (s, ds) }
            _ => {
                // Individually safe fixes may interact. Keep a guarded compatible subset,
                // still applying all coordinates against the original pass snapshot.
                let mut next = current.clone(); let mut next_diags = diags.clone();
                for (d, f) in selected {
                    let mut trial: Vec<_> = accepted.iter().map(|(_, f): &(Diag, Fix)| f.clone()).collect(); trial.push(f.clone());
                    match candidate(&current, &trial) {
                        Ok(s) if s != current => {
                            let ds = diagnose(&s);
                            if no_new_errors(&diags, &ds) { next = s; next_diags = ds; accepted.push((d, f)); }
                            else { skip(&mut report, &f.id, "result introduces a new error; refused"); }
                        }
                        Ok(_) => skip(&mut report, &f.id, "fix makes no change"),
                        Err(e) => skip(&mut report, &f.id, e),
                    }
                }
                (next, next_diags)
            }
        };
        if accepted.is_empty() || next == current { break; }
        for (d, f) in accepted {
            report.applied.push(Applied { id: f.id, at: d.at.unwrap_or_else(|| f.edits[0].at.clone()), sym: d.sym });
        }
        current = next; diags = next_diags; sort_diags(&mut diags);
    }
    report.remaining.extend(diags); sort_diags(&mut report.remaining);
    for (file, source) in &current { report.diff.push_str(&unified_diff(file, &sources[file], source)); }
    PreparedFix { sources: current, report }
}

/// One deterministic unified hunk with three context lines and exact EOF markers.
fn unified_diff(file: &str, before: &str, after: &str) -> String {
    if before == after { return String::new(); }
    let a: Vec<_> = before.split_inclusive('\n').collect();
    let b: Vec<_> = after.split_inclusive('\n').collect();
    let prefix = a.iter().zip(&b).take_while(|(a,b)| a == b).count();
    let suffix = a[prefix..].iter().rev().zip(b[prefix..].iter().rev()).take_while(|(a,b)| a == b).count();
    let start = prefix.saturating_sub(3);
    let ae = (a.len() - suffix + 3).min(a.len()); let be = (b.len() - suffix + 3).min(b.len());
    let ac = ae - start; let bc = be - start;
    let mut out = format!("--- a/{file}\n+++ b/{file}\n@@ -{},{} +{},{} @@\n", if ac == 0 { start } else { start + 1 }, ac, if bc == 0 { start } else { start + 1 }, bc);
    let mut line = |marker: char, text: &str| { out.push(marker); out.push_str(text); if !text.ends_with('\n') { out.push_str("\n\\ No newline at end of file\n"); } };
    for text in &a[start..prefix] { line(' ', text); }
    for text in &a[prefix..a.len()-suffix] { line('-', text); }
    for text in &b[prefix..b.len()-suffix] { line('+', text); }
    for text in &a[a.len()-suffix..ae] { line(' ', text); }
    out
}

/// Stage the entire overlay before writing; reject stale snapshots and roll back already
/// written files if a later write fails. Dry runs use the identical in-memory pipeline.
pub fn files(paths: &[String], options: &Options) -> FixReport {
    let mut sources = Sources::new(); let mut errors = Vec::new();
    for file in paths {
        match std::fs::read_to_string(file) {
            Ok(s) => { sources.insert(file.clone(), s); }
            Err(e) => errors.push(Diag::new("R218", format!("cannot read `{file}`: {e}")).at(Span::point(file, 1, 1))),
        }
    }
    if !errors.is_empty() { return FixReport { applied: vec![], skipped: vec![], remaining: errors, diff: String::new() }; }
    let mut prepared = prepare(&sources, options);
    if options.dry_run { return prepared.report; }
    let changed: Vec<_> = sources.keys().filter(|f| sources[*f] != prepared.sources[*f]).cloned().collect();
    let mut written: Vec<String> = Vec::new();
    let result = (|| {
        for file in &changed {
            if std::fs::read_to_string(file).ok().as_ref() != Some(&sources[file]) { return Err(super::error("A602", "file changed while preparing fixes; no fixes written")); }
        }
        for file in &changed {
            super::atomic_write(file, &sources[file], &prepared.sources[file])?;
            written.push(file.clone());
        }
        Ok(())
    })();
    if let Err(mut ds) = result {
        for file in written.iter().rev() {
            if let Err(e) = super::atomic_write(file, &prepared.sources[file], &sources[file]) { ds.extend(e); }
        }
        prepared.report.applied.clear(); prepared.report.diff.clear();
        prepared.report.remaining = check(&sources); prepared.report.remaining.extend(ds);
    }
    prepared.report
}

fn collect(path: &Path, paths: &mut Vec<String>) -> Result<(), String> {
    if path.is_dir() {
        let mut entries = std::fs::read_dir(path).map_err(|e| e.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        entries.sort_by_key(|e| e.path());
        for entry in entries {
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            if kind.is_dir() && !entry.file_name().to_string_lossy().starts_with('.') && entry.file_name() != "target" && !entry.file_name().to_string_lossy().starts_with("target-") { collect(&entry.path(), paths)?; }
            else if kind.is_file() && entry.path().extension().is_some_and(|e| e == "ptl") { paths.push(entry.path().to_string_lossy().trim_start_matches("./").replace('\\', "/")); }
        }
    } else { paths.push(path.to_string_lossy().replace('\\', "/")); }
    Ok(())
}
pub fn dispatch(args: &[String]) -> i32 {
    let json = args.iter().any(|a| a == "--json");
    let mut options = Options::default(); let mut paths = Vec::<PathBuf>::new(); let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => {}, "--dry-run" => options.dry_run = true,
            "--level" => { i += 1; match args.get(i).map(String::as_str) { Some("machine") => options.maybe = false, Some("maybe") => options.maybe = true, _ => return super::usage("--level needs machine or maybe", json) } },
            "--only" => {
                i += 1; let start = i;
                while let Some(code) = args.get(i).filter(|s| crate::error::registry::lookup(s).is_some()) { options.only.insert(code.clone()); i += 1; }
                if i == start { return super::usage("--only needs one or more diagnostic codes", json); } i -= 1;
            }
            "--" => { paths.extend(args[i+1..].iter().map(PathBuf::from)); break; }
            a if a.starts_with('-') => return super::usage(&format!("unknown fix option {a}"), json),
            path => paths.push(PathBuf::from(path)),
        }
        i += 1;
    }
    if paths.is_empty() { paths.push(PathBuf::from(".")); }
    let mut files_to_fix = Vec::new();
    for path in paths { if let Err(e) = collect(&path, &mut files_to_fix) { return super::usage(&e, json); } }
    files_to_fix.sort(); files_to_fix.dedup();
    // Two lexical paths to the same file must never produce conflicting writes.
    let mut unique = BTreeSet::new(); files_to_fix.retain(|p| unique.insert(std::fs::canonicalize(p).unwrap_or_else(|_| PathBuf::from(p))));
    let report = files(&files_to_fix, &options);
    if json { println!("{}", report.to_json()); }
    else {
        print!("{}", report.diff);
        for s in &report.skipped { println!("skipped {}: {}", s.id, s.reason); }
        for d in &report.remaining { println!("{}", d.one_line()); }
        println!("{} fixes {}", report.applied.len(), if options.dry_run { "proposed" } else { "applied" });
    }
    report.exit_code()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn overlay(s: &str) -> Sources { Sources::from([("f.ptl".into(), s.into())]) }
    #[test]
    fn overlaps_are_refused_and_duplicate_repairs_apply_once() {
        let src = overlay("print(1)\n");
        let f = Fix::machine("a", "a").edit(Span::on_line("f.ptl", 1, 7, 8), "2");
        let g = Fix::machine("b", "b").edit(Span::on_line("f.ptl", 1, 7, 8), "3");
        let p = prepare_with(&src, &Options::default(), |_| vec![Diag::new("W510", "a").fix(f.clone()), Diag::new("W512", "b").fix(g.clone())]);
        assert_eq!(src, p.sources); assert!(p.report.applied.is_empty()); assert!(p.report.remaining.iter().any(|d| d.code == "A605"));
        let p = prepare_with(&src, &Options::default(), |s| if s["f.ptl"].contains('1') { vec![Diag::new("W510", "a").fix(f.clone()), Diag::new("W510", "a").fix(f.clone())] } else { vec![] });
        assert_eq!(p.sources["f.ptl"], "print(2)\n"); assert_eq!(p.report.applied.len(), 1);
    }
    #[test]
    fn maybe_is_opt_in_placeholders_never_apply_and_new_errors_are_refused() {
        let src = overlay("print(1)\n");
        let f = Fix::maybe("maybe", "maybe").edit(Span::on_line("f.ptl", 1, 7, 8), "2");
        let diagnose = |s: &Sources| if s["f.ptl"].contains('1') { vec![Diag::new("E124", "old").fix(f.clone()).fix(Fix::placeholder("hole", "hole").edit(Span::point("f.ptl", 1, 1), "⟨value⟩"))] } else { vec![] };
        assert_eq!(prepare_with(&src, &Options::default(), diagnose).sources, src);
        let p = prepare_with(&src, &Options { maybe: true, ..Default::default() }, diagnose);
        assert_eq!(p.sources["f.ptl"], "print(2)\n");
        let p = prepare_with(&src, &Options { maybe: true, ..Default::default() }, |s| if s["f.ptl"].contains('1') { diagnose(s) } else { vec![Diag::new("E124", "new")] });
        assert_eq!(p.sources, src); assert!(p.report.applied.is_empty());
    }
    #[test]
    fn at_most_five_passes_and_atomic_multifile_edits() {
        let src = overlay("print(0)\n");
        let mut checks = 0;
        let p = prepare_with(&src, &Options::default(), |s| {
            checks += 1; let n = s["f.ptl"].chars().nth(6).unwrap().to_digit(10).unwrap();
            vec![Diag::new("W510", "change").fix(Fix::machine("step", "step").edit(Span::on_line("f.ptl", 1, 7, 8), (n+1).to_string()))]
        });
        assert_eq!(p.report.applied.len(), 5); assert_eq!(checks, 6); assert_eq!(p.sources["f.ptl"], "print(5)\n");
        let src = Sources::from([("a.ptl".into(), "print(1)\n".into()), ("b.ptl".into(), "print(2)\n".into())]);
        let f = Fix::machine("pair", "pair").edit(Span::on_line("a.ptl", 1, 7, 8), "3").edit(Span::on_line("b.ptl", 1, 7, 8), "4");
        let p = prepare_with(&src, &Options::default(), |s| if s["a.ptl"].contains('1') { vec![Diag::new("W510", "pair").fix(f.clone())] } else { vec![] });
        assert_eq!(p.sources["a.ptl"], "print(3)\n"); assert_eq!(p.sources["b.ptl"], "print(4)\n");
        let f = f.edit(Span::point("unloaded.ptl", 1, 1), "print(5)\n");
        let p = prepare_with(&src, &Options::default(), |_| vec![Diag::new("W510", "pair").fix(f.clone())]); assert_eq!(p.sources, src);
    }
    #[test]
    fn diff_empty_files_unicode_crlf_and_missing_newline() {
        assert_eq!(unified_diff("f.ptl", "", "é\n"), "--- a/f.ptl\n+++ b/f.ptl\n@@ -0,0 +1,1 @@\n+é\n");
        assert_eq!(unified_diff("f.ptl", "é", "a"), "--- a/f.ptl\n+++ b/f.ptl\n@@ -1,1 +1,1 @@\n-é\n\\ No newline at end of file\n+a\n\\ No newline at end of file\n");
        assert!(unified_diff("f.ptl", "a\r\n", "b\r\n").contains("-a\r\n+b\r\n"));
        let f = Fix::machine("unicode", "unicode").edit(Span::on_line("f.ptl", 1, 8, 9), "z");
        assert_eq!(apply_project(&overlay("print(\"é\")\r\n"), &f).unwrap()["f.ptl"], "print(\"z\")\r\n");
    }
}
