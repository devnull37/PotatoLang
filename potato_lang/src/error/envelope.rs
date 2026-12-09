//! Top-level documents that carry diagnostics (DESIGN-YUKON §3.3) and the exit codes (§2.16).
//!
//! Every document has a `schema` field. The JSON Schemas are in `schemas/` at the top of the
//! repository; `tests/diag.rs` validates every renderer against them.

use super::diag::{sort_diags, Diag, Severity, SourceMap, Span};
use super::render::{json_list, Format, Obj, Style};

/// Process exit codes for every command.
pub mod exit {
    /// Success (warnings allowed).
    pub const OK: i32 = 0;
    /// The program, check or a test failed (an error diagnostic, a fault, a failed test).
    pub const FAILED: i32 = 1;
    /// Bad command line (`ptl.usage/2`).
    pub const USAGE: i32 = 2;
    /// A guarded edit was rejected (A6xx).
    pub const EDIT_REJECTED: i32 = 3;
    /// Time, memory or output limit (I700–I702).
    pub const LIMIT: i32 = 4;
    /// A bug in the tool itself (I799).
    pub const INTERNAL: i32 = 70;
}

/// The exit code for a set of diagnostics: internal bug 70 > limit 4 > edit rejected 3 >
/// any other error 1 > success 0 (warnings and infos never fail).
pub fn exit_code_for(diags: &[Diag]) -> i32 {
    let mut code = exit::OK;
    for d in diags.iter().filter(|d| d.is_error()) {
        let c = if d.code == "I799" {
            exit::INTERNAL
        } else if matches!(d.code.as_str(), "I700" | "I701" | "I702" | "R223" | "R224" | "R225" | "R226") {
            exit::LIMIT
        } else if d.code.starts_with('A') {
            exit::EDIT_REJECTED
        } else {
            exit::FAILED
        };
        code = rank_max(code, c);
    }
    code
}

fn rank(c: i32) -> u8 {
    match c {
        exit::INTERNAL => 4,
        exit::LIMIT => 3,
        exit::EDIT_REJECTED => 2,
        exit::FAILED => 1,
        _ => 0,
    }
}

fn rank_max(a: i32, b: i32) -> i32 {
    if rank(b) > rank(a) {
        b
    } else {
        a
    }
}

// ---------------------------------------------------------------------------------------------
// ptl.check/2

/// Default `--max-diagnostics`: keeps a check reply well under ~2k tokens.
pub const DEFAULT_MAX_DIAGNOSTICS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    pub error: usize,
    pub warning: usize,
    pub info: usize,
}

impl Counts {
    pub fn of(diags: &[Diag]) -> Counts {
        let mut c = Counts::default();
        for d in diags {
            match d.sev {
                Severity::Error => c.error += 1,
                Severity::Warning => c.warning += 1,
                Severity::Info => c.info += 1,
            }
        }
        c
    }
}

/// What was left out of a truncated reply, and how to see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Truncated {
    pub omitted: usize,
    pub hint: String,
}

/// The result of `potato check`: diagnostics sorted by file, line, col, code, duplicates
/// removed, cut to `max` (errors are kept before warnings, warnings before infos).
#[derive(Debug, Clone)]
pub struct Check {
    /// How many files were checked.
    pub files: usize,
    /// Counts over all diagnostics, including the omitted ones.
    pub counts: Counts,
    pub diags: Vec<Diag>,
    pub truncated: Option<Truncated>,
}

impl Check {
    pub fn new(files: usize, diags: Vec<Diag>) -> Check {
        Check::with_max(files, diags, DEFAULT_MAX_DIAGNOSTICS)
    }

    pub fn with_max(files: usize, mut diags: Vec<Diag>, max: usize) -> Check {
        sort_diags(&mut diags);
        let counts = Counts::of(&diags);
        let mut truncated = None;
        if diags.len() > max {
            // Keep the most severe `max`, then put them back in source order.
            let mut idx: Vec<usize> = (0..diags.len()).collect();
            idx.sort_by_key(|&i| (diags[i].sev, i));
            let mut keep: Vec<usize> = idx.into_iter().take(max).collect();
            keep.sort();
            let omitted = diags.len() - keep.len();
            diags = keep.into_iter().map(|i| diags[i].clone()).collect();
            truncated = Some(Truncated {
                omitted,
                hint: format!("{omitted} more not shown; fix these first, or pass --max-diagnostics {}", max + omitted),
            });
        }
        Check { files, counts, diags, truncated }
    }

    pub fn ok(&self) -> bool {
        self.counts.error == 0
    }

    pub fn exit_code(&self) -> i32 {
        if self.ok() {
            exit::OK
        } else {
            exit_code_for(&self.diags).max(exit::FAILED)
        }
    }

    pub fn to_json(&self, format: Format, sources: &SourceMap) -> String {
        let counts = Obj::new().num("error", self.counts.error).num("warning", self.counts.warning).num("info", self.counts.info).finish();
        let truncated = match &self.truncated {
            Some(t) => Obj::new().num("omitted", t.omitted).str("hint", &t.hint).finish(),
            None => "null".to_string(),
        };
        Obj::new()
            .str("schema", "ptl.check/2")
            .bool("ok", self.ok())
            .num("files", self.files)
            .raw("counts", &counts)
            .raw("diags", &json_list(self.diags.iter().map(|d| d.to_json_format(format, sources))))
            .raw("truncated", &truncated)
            .finish()
    }

    /// Default text: one line per diagnostic, a truncation line if needed, and a last summary
    /// line (`ok, 1 file` / `2 errors, 1 warning`).
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for d in &self.diags {
            out.push_str(&d.one_line());
            out.push('\n');
        }
        if let Some(t) = &self.truncated {
            out.push_str(&format!("... {}\n", t.hint));
        }
        out.push_str(&self.summary());
        out.push('\n');
        out
    }

    fn summary(&self) -> String {
        let c = self.counts;
        let mut parts = Vec::new();
        for (n, word) in [(c.error, "error"), (c.warning, "warning"), (c.info, "note")] {
            if n > 0 {
                parts.push(format!("{n} {word}{}", if n == 1 { "" } else { "s" }));
            }
        }
        let files = format!("{} file{}", self.files, if self.files == 1 { "" } else { "s" });
        if parts.is_empty() {
            format!("ok, {files}")
        } else if self.ok() {
            format!("ok, {files}, {}", parts.join(", "))
        } else {
            format!("{} in {files}", parts.join(", "))
        }
    }

    /// `--pretty`: every diagnostic in Spud's voice, then a friendly summary.
    pub fn to_pretty(&self, sources: &SourceMap, color: bool) -> String {
        let st = Style::new(color);
        let mut out = String::new();
        for d in &self.diags {
            out.push_str(&d.render_pretty(sources, color));
            out.push('\n');
        }
        if let Some(t) = &self.truncated {
            out.push_str(&format!("{}... {}{}\n", st.dim, t.hint, st.reset));
        }
        let line = if self.counts.error + self.counts.warning + self.counts.info == 0 {
            format!("🥔 All good: {}. Spud is happy.", self.summary().trim_start_matches("ok, "))
        } else if self.ok() {
            format!("🥔 It runs: {}. Spud's tips are optional.", self.summary().trim_start_matches("ok, "))
        } else {
            format!("🥔 Not yet: {}. Fix the first one, then check again.", self.summary())
        };
        out.push_str(&format!("{}{}{}\n", st.bold, line, st.reset));
        out
    }
}

// ---------------------------------------------------------------------------------------------
// ptl.run/2

#[derive(Debug, Clone)]
pub struct Run {
    pub exit: i32,
    pub stdout: String,
    pub stdout_truncated: bool,
    pub ms: u64,
    pub tier: String,
    pub error: Option<Diag>,
}

impl Run {
    pub fn ok(&self) -> bool {
        self.exit == 0 && self.error.as_ref().map(|e| !e.is_error()).unwrap_or(true)
    }

    pub fn to_json(&self, format: Format, sources: &SourceMap) -> String {
        let error = match &self.error {
            Some(d) => d.to_json_format(format, sources),
            None => "null".to_string(),
        };
        Obj::new()
            .str("schema", "ptl.run/2")
            .bool("ok", self.ok())
            .num("exit", self.exit)
            .str("stdout", &self.stdout)
            .bool("stdout_truncated", self.stdout_truncated)
            .num("ms", self.ms)
            .str("tier", &self.tier)
            .raw("error", &error)
            .finish()
    }

    /// One `run --stream` output event (the `Run` document comes last).
    pub fn stdout_event(text: &str) -> String {
        Obj::new().str("type", "stdout").str("text", text).finish()
    }
}

// ---------------------------------------------------------------------------------------------
// ptl.test/2 (NDJSON events; the first event carries the schema)

#[derive(Debug, Clone)]
pub enum TestEvent {
    Start { files: usize, tests: usize },
    Pass { test: String, file: String, ms: u64 },
    Fail { test: String, file: String, ms: u64, failure: Diag, output: String },
    Summary { passed: usize, failed: usize, skipped: usize, ms: u64, rerun: Option<String> },
}

impl TestEvent {
    /// One NDJSON line (no newline).
    pub fn to_json(&self, format: Format, sources: &SourceMap) -> String {
        match self {
            TestEvent::Start { files, tests } => Obj::new().str("schema", "ptl.test/2").str("type", "start").num("files", files).num("tests", tests).finish(),
            TestEvent::Pass { test, file, ms } => Obj::new().str("type", "pass").str("test", test).str("file", file).num("ms", ms).finish(),
            TestEvent::Fail { test, file, ms, failure, output } => Obj::new()
                .str("type", "fail")
                .str("test", test)
                .str("file", file)
                .num("ms", ms)
                .raw("failure", &failure.json_with(format, sources, &[("output", output)]))
                .finish(),
            TestEvent::Summary { passed, failed, skipped, ms, rerun } => {
                let o = Obj::new().str("type", "summary").bool("ok", *failed == 0).num("passed", passed).num("failed", failed).num("skipped", skipped).num("ms", ms);
                match rerun {
                    Some(r) => o.str("rerun", r).finish(),
                    None => o.raw("rerun", "null").finish(),
                }
            }
        }
    }

    /// The exit code for a finished run, from its summary.
    pub fn exit_code(failed: usize) -> i32 {
        if failed == 0 {
            exit::OK
        } else {
            exit::FAILED
        }
    }
}

// ---------------------------------------------------------------------------------------------
// ptl.fix/2

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    pub id: String,
    pub at: Span,
    pub sym: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub id: String,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct FixReport {
    pub applied: Vec<Applied>,
    pub skipped: Vec<Skipped>,
    pub remaining: Vec<Diag>,
    /// A unified diff for review (not to apply).
    pub diff: String,
}

impl FixReport {
    pub fn to_json(&self) -> String {
        let mut remaining = self.remaining.clone();
        sort_diags(&mut remaining);
        let applied = json_list(self.applied.iter().map(|a| {
            let o = Obj::new().str("id", &a.id).str("at", &a.at.render());
            match &a.sym {
                Some(s) => o.str("sym", s).finish(),
                None => o.raw("sym", "null").finish(),
            }
        }));
        let skipped = json_list(self.skipped.iter().map(|s| Obj::new().str("id", &s.id).str("reason", &s.reason).finish()));
        Obj::new()
            .str("schema", "ptl.fix/2")
            .raw("applied", &applied)
            .raw("skipped", &skipped)
            .raw("remaining", &json_list(remaining.iter().map(|d| d.to_json())))
            .str("diff", &self.diff)
            .finish()
    }

    pub fn exit_code(&self) -> i32 {
        exit_code_for(&self.remaining)
    }
}

// ---------------------------------------------------------------------------------------------
// ptl.usage/2 (exit code 2)

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Usage {
    pub msg: String,
    pub hint: String,
}

impl Usage {
    pub fn new(msg: impl Into<String>, hint: impl Into<String>) -> Usage {
        Usage { msg: msg.into(), hint: hint.into() }
    }

    pub fn to_json(&self) -> String {
        Obj::new().str("schema", "ptl.usage/2").str("msg", &self.msg).str("hint", &self.hint).finish()
    }

    /// `usage: msg; hint` (one line).
    pub fn to_text(&self) -> String {
        format!("usage: {}; {}", self.msg, self.hint)
    }

    pub fn exit_code(&self) -> i32 {
        exit::USAGE
    }
}
