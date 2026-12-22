//! Phase 2: the Python 3 dialect (`Dialect::Python`).
//!
//! Standard Python 3 source is lowered to Yukon source and then runs through the normal Yukon
//! pipeline (resolver, type checker, bytecode VM, fuel-metered JIT, sandbox). Nothing about the
//! Yukon dialect changes: `.ptl` files never pass through this module.
//!
//! What the lowering does:
//! - indentation blocks (`:` headers, one-line suites, `;`) become `end`-closed Yukon blocks;
//! - bare assignment becomes `var` on the first binding in a scope and plain assignment
//!   afterwards; names used across blocks are declared (hoisted) in the block that contains all
//!   their uses; loop variables that already exist, or are reassigned, are renamed;
//! - parameters that are reassigned or mutated become `var` parameters;
//! - `import math`, `import numpy as np`, `from re import search`, ... map onto the built-in
//!   modules (`np.zeros((3, 4))` is `zeros(3, 4)`, `np.dot(a, b)` is `a @ b`); effectful modules
//!   (`os`, `subprocess`, `requests`, ...) keep their names, so the sandbox capability gate (R222)
//!   applies exactly as in Yukon;
//! - `tools.fetch_user(42)` is `tool_call("fetch_user", 42)`;
//! - `try`/`except` lowers to a VM handler that catches ordinary runtime faults (R201, R205,
//!   R214, R216-R219, ...) and never the sandbox faults R222-R226;
//! - `raise E("m")` is `fail("E: m")` (R216), which `except E` catches.
//!
//! Python truthiness (`if xs:`, `while n:`, `not s`) and `None`-initialised variables are fixed
//! with the checker's help: the lowered program is checked, every T308 condition is rewritten to
//! its explicit Python meaning (`len(xs) > 0`, `n != 0`, `s is not None and len(s) > 0`) and
//! every `x = None` that is later assigned a `T` is declared `T | None`, then the program is
//! checked again (a few rounds at most). The explicit forms keep typed code on the JIT.
//!
//! Every lowered token remembers where it came from, so static and runtime diagnostics point at
//! the Python line and column.

use crate::error::diag::{Diag, Span};
use crate::yukon::fx::{FxHashMap as HashMap, FxHashSet as HashSet};
use crate::yukon::TypedProgram;
use std::collections::BTreeMap;

/// The surface syntax of a program.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Dialect {
    /// Classic Yukon `.ptl` (the default).
    #[default]
    Yukon,
    /// Standard Python 3 syntax (this module).
    Python,
}

impl Dialect {
    pub fn name(self) -> &'static str {
        match self {
            Dialect::Yukon => "yukon",
            Dialect::Python => "python",
        }
    }
    /// `yukon`/`ptl` or `python`/`py`.
    pub fn parse(s: &str) -> Option<Dialect> {
        match s.to_ascii_lowercase().as_str() {
            "yukon" | "ptl" => Some(Dialect::Yukon),
            "python" | "py" | "python3" => Some(Dialect::Python),
            _ => None,
        }
    }
    /// The dialect for a file name: `.py` is Python, everything else Yukon.
    pub fn for_path(path: &str) -> Dialect {
        if path.ends_with(".py") { Dialect::Python } else { Dialect::Yukon }
    }
}

/// Check a whole program in `dialect` without running it. Diagnostics carry positions in
/// `src` (the Python text for `Dialect::Python`). `Diag::to_json` renders each one.
pub fn check_source_with_dialect(src: &str, file: &str, dialect: Dialect) -> Vec<Diag> {
    let mut loader = |p: &std::path::Path| std::fs::read_to_string(p).map_err(|e| e.to_string());
    check_with_loader(src, file, dialect, &mut loader)
}

/// [`check_source_with_dialect`] with an import loader.
pub fn check_with_loader(
    src: &str,
    file: &str,
    dialect: Dialect,
    loader: &mut dyn FnMut(&std::path::Path) -> Result<String, String>,
) -> Vec<Diag> {
    match dialect {
        Dialect::Yukon => crate::yukon::check_typed_with_loader(src, file, loader).diags,
        Dialect::Python => {
            // Python's own grammar and scope rules decide what is valid.
            if let Err(e) = ptl_py::compile(src) {
                return vec![python_syntax_diag(&e, src, file)];
            }
            let opts = crate::yukon::SandboxCheckOpts {
                canonical: true,
                python: true,
                capture_after_line: None,
                skip_warnings: false,
            };
            let mut check = |text: &str| crate::yukon::check_typed_sandbox(text, file, opts, loader).0;
            // The typed checker knows a subset of Python: what it does not support is fine, and
            // it finds mistakes only in programs that it understands completely.
            let diags = match lower_checked(src, file, 0, &mut check) {
                Ok((lowering, checked)) => lowering.python_diags(&checked.diags, 0),
                Err(diags) => diags,
            };
            if diags.iter().any(|d| d.is_error() && !is_python_mistake(d)) { Vec::new() } else { diags }
        }
    }
}

/// A finding that also holds for Python: wrong argument counts and types, and unknown
/// attributes. (Other codes are rules of the typed language.)
fn is_python_mistake(d: &Diag) -> bool {
    matches!(d.code.as_str(), "E106" | "T300" | "T302")
}

/// A syntax error of the full Python engine as a diagnostic.
pub fn python_syntax_diag(e: &ptl_py::CompileError, src: &str, file: &str) -> Diag {
    let mut d = Diag::new("E100", format!("{}: {}", e.kind, e.message)).at(crate::error::Span::point(file, e.line as usize, e.col.max(1) as usize));
    d.src = src.lines().nth((e.line as usize).saturating_sub(1)).map(str::to_string);
    d
}

/// Why a program on the full Python engine failed, as a diagnostic.
pub fn python_failure_diag(f: &ptl_py::Failure, src: &str, file: &str) -> Diag {
    let mut d = Diag::new(f.code, f.message.clone()).at(crate::error::Span::point(file, f.line.max(1) as usize, f.col.max(1) as usize));
    d.hint = f.hint.clone();
    d.src = src.lines().nth((f.line as usize).saturating_sub(1)).map(str::to_string);
    d
}

/// Run a Python file on the full engine with `host`'s authority (no sandbox unless one is
/// active). `argv` starts with the file. Text for `sys.stderr` goes to the process's stderr.
pub fn run_python(src: &str, file: &str, argv: &[String], host: &mut dyn ptl_rt::builtins::host::Host, seed: u64) -> Result<i32, Diag> {
    let program = ptl_py::compile(src).map_err(|e| python_syntax_diag(&e, src, file))?;
    let o = ptl_py::run(&program, host, argv, seed);
    if !o.stderr.is_empty() {
        eprint!("{}", o.stderr);
    }
    match &o.failure {
        Some(f) => Err(python_failure_diag(f, src, file)),
        None => Ok(o.exit),
    }
}

/// Lower Python source to Yukon source (no checker rounds; truthiness is not rewritten).
pub fn lower(src: &str, file: &str) -> Result<Lowering, Vec<Diag>> {
    lower_known(src, file, None)
}

/// Convenience helper returning just the lowered Yukon source text (e.g. for REPL `:yukon` / CLI `--show-yukon`).
pub fn lower_to_yukon(src: &str, file: &str) -> Result<String, Vec<Diag>> {
    lower(src, file).map(|l| l.text)
}

/// What earlier turns of a stateful workspace left behind for the next Python turn: the
/// module-level names that already exist (declared in a prelude before the lowered program, so
/// `x = ...` assigns them instead of declaring them again) and the import aliases in force.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Known {
    /// Yukon names of module-level variables that already exist.
    pub globals: Vec<String>,
    /// Names of functions and records that already exist (they shadow builtins).
    pub defs: Vec<String>,
    /// `alias -> module` (`np -> numpy`).
    pub aliases: Vec<(String, String)>,
    /// `name -> qualified builtin` (`sqrt -> math.sqrt`).
    pub imported: Vec<(String, String)>,
    /// Python classes (records with methods) that already exist.
    pub classes: Vec<PyClass>,
}

/// Whether `name` is module-level state the lowering declares for `try`/`except`
/// (`__py_try__`, `__py_caught__`), which lowered functions read.
pub fn is_lowering_state(name: &str) -> bool {
    matches!(name, "__py_try__" | "__py_caught__")
}

/// [`lower`] for a program that continues earlier ones (see [`Known`]).
pub fn lower_known(src: &str, file: &str, known: Option<&Known>) -> Result<Lowering, Vec<Diag>> {
    let program = Program::parse_known(src, file, known)?;
    Ok(program.emit(&Overrides::default()))
}

/// Single-parse workspace turn analysis: computes both `fresh_rebinds` and the top-level
/// Yukon names declared by `src` (defs, records, classes, and newly bound globals) without
/// emitting Yukon text or running a second Python/Yukon parse.
#[allow(clippy::too_many_arguments)]
pub(crate) fn workspace_turn_plan(
    src: &str,
    file: &str,
    var_names: &[String],
    inputs: &std::collections::HashSet<&str>,
    defs: Vec<String>,
    aliases: Vec<(String, String)>,
    imported: Vec<(String, String)>,
    classes: Vec<PyClass>,
) -> (Known, std::collections::HashSet<String>) {
    let base_known = Known {
        globals: Vec::new(),
        defs,
        aliases,
        imported,
        classes,
    };
    let Ok(program) = Program::parse_known(src, file, Some(&base_known)) else {
        let mut k = base_known;
        k.globals = var_names.iter().cloned().chain(inputs.iter().map(|n| (*n).to_string())).collect();
        return (k, std::collections::HashSet::new());
    };
    let wanted: HashSet<&str> = var_names.iter().map(String::as_str).collect();
    let mut seen: HashSet<String> = HashSet::default();
    let mut fresh: HashSet<String> = HashSet::default();
    for s in &program.body.stmts {
        if let Node::Def { .. } | Node::Record { .. } = s.node {
            continue;
        }
        if let Node::Simple(t) = &s.node {
            if let Simple::Assign { targets, value, .. } = classify_stmt(s, t) {
                if let [target] = targets.as_slice() {
                    if let [name] = target.as_slice() {
                        let n = name.text.as_str();
                        if name.k == K::Name && wanted.contains(n) && !seen.contains(n) && !names_in(value).contains(n) {
                            fresh.insert(n.to_string());
                        }
                    }
                }
            }
        }
        let f = facts(s);
        seen.extend(f.reads.iter().cloned());
        seen.extend(f.binds.iter().cloned());
        for (b, bind) in bodies(s) {
            seen.extend(bind);
            all_binds(b, &mut seen);
            collect_reads(b, &mut seen);
        }
    }
    let globals: Vec<String> = var_names
        .iter()
        .cloned()
        .chain(inputs.iter().map(|n| (*n).to_string()))
        .filter(|n| !fresh.contains(n))
        .collect();
    let kept_py: HashSet<&str> = globals
        .iter()
        .map(|g| g.strip_suffix('_').filter(|b| YUKON_ONLY_KEYWORDS.contains(b)).unwrap_or(g.as_str()))
        .collect();
    let mut declared = std::collections::HashSet::new();
    let yukon_name = |py: &str| -> String {
        if YUKON_ONLY_KEYWORDS.contains(&py) {
            format!("{py}_")
        } else {
            py.to_string()
        }
    };
    if program.uses_try_any() {
        declared.insert("__py_try__".into());
        declared.insert("__py_caught__".into());
    }
    if program.uses_dates() && !base_known.defs.iter().any(|d| d == "__py_td") && !program.bound.contains("timedelta") {
        for n in [
            "timedelta", "__py_td_us", "__py_td", "__py_td_total", "__py_td_seconds",
            "__py_dt_add", "__py_dt_radd", "__py_dt_sub", "__py_dt_diff", "__py_td_add",
            "__py_td_sub", "__py_td_mul", "__py_td_rmul", "__py_td_div", "__py_td_divn",
            "__py_td_floordiv", "__py_td_neg",
        ] {
            declared.insert(n.into());
        }
    }
    for s in &program.body.stmts {
        match &s.node {
            Node::Def { name, .. } | Node::Record { name, .. } => {
                declared.insert(yukon_name(&name.text));
            }
            _ => {
                for n in &facts(s).binds {
                    if !kept_py.contains(n.as_str()) {
                        declared.insert(yukon_name(n));
                    }
                }
                for (b, bind) in bodies(s) {
                    if let Some(n) = bind {
                        if !kept_py.contains(n.as_str()) {
                            declared.insert(yukon_name(&n));
                        }
                    }
                    let mut inner = HashSet::default();
                    all_binds(b, &mut inner);
                    for n in inner {
                        if !kept_py.contains(n.as_str()) {
                            declared.insert(yukon_name(&n));
                        }
                    }
                }
            }
        }
    }
    let k = Known {
        globals,
        defs: base_known.defs,
        aliases: base_known.aliases,
        imported: base_known.imported,
        classes: base_known.classes,
    };
    (k, declared)
}

/// Of `candidates` (names that already exist), the ones this program binds afresh at module
/// level before it reads or changes them: its first top-level use is a plain `name = value`
/// whose value does not read the name. Such a binding starts a new variable (it may change the
/// type), as it would in a fresh Python module.
pub fn fresh_rebinds(src: &str, file: &str, candidates: &[String]) -> Vec<String> {
    let Ok(program) = Program::parse_known(src, file, None) else { return vec![] };
    let wanted: HashSet<&str> = candidates.iter().map(String::as_str).collect();
    let mut seen: HashSet<String> = HashSet::default();
    let mut fresh = Vec::new();
    for s in &program.body.stmts {
        if let Node::Def { .. } | Node::Record { .. } = s.node {
            continue;
        }
        if let Node::Simple(t) = &s.node {
            if let Simple::Assign { targets, value, .. } = classify(t) {
                if let [target] = targets.as_slice() {
                    if let [name] = target.as_slice() {
                        let n = name.text.as_str();
                        if name.k == K::Name && wanted.contains(n) && !seen.contains(n) && !names_in(&value).contains(n) {
                            fresh.push(n.to_string());
                        }
                    }
                }
            }
        }
        let f = facts(s);
        seen.extend(f.reads.iter().cloned());
        seen.extend(f.binds.iter().cloned());
        for (b, bind) in bodies(s) {
            seen.extend(bind);
            all_binds(b, &mut seen);
            collect_reads(b, &mut seen);
        }
    }
    fresh
}

/// Lower and repair with the checker. `check` checks a complete Yukon text whose first
/// `line_offset` lines are a prelude (sandbox inputs) that precedes the lowered program.
pub fn lower_checked(
    src: &str,
    file: &str,
    line_offset: usize,
    check: &mut dyn FnMut(&str) -> TypedProgram,
) -> Result<(Lowering, TypedProgram), Vec<Diag>> {
    lower_checked_known(src, file, line_offset, None, check)
}

/// [`lower_checked`] for a program that continues earlier ones (see [`Known`]).
pub fn lower_checked_known(
    src: &str,
    file: &str,
    line_offset: usize,
    known: Option<&Known>,
    check: &mut dyn FnMut(&str) -> TypedProgram,
) -> Result<(Lowering, TypedProgram), Vec<Diag>> {
    let program = Program::parse_known(src, file, known)?;
    let mut overrides = Overrides::default();
    let mut round = 0;
    loop {
        let lowering = program.emit(&overrides);
        let checked = check(&lowering.text);
        round += 1;
        let learned = overrides.learn(&checked.diags, &lowering, line_offset);
        let typed = lowering.dates && overrides.learn_typed(&checked, &lowering, line_offset);
        if round >= 8 || !(learned || typed) {
            return Ok((lowering, checked));
        }
    }
}

// =============================================================================================
// tokens

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum K {
    Name,
    Num,
    Str,
    Op,
    /// Synthesized Yukon text emitted verbatim (never a name, never a bracket to the analyses).
    Raw,
}

#[derive(Clone, Debug)]
struct Tok {
    k: K,
    text: String,
    id: u32,
    line: u32,
    col: u32,
    end_line: u32,
    end_col: u32,
    /// Made by a lowering pass (not in the Python source).
    synth: bool,
}

impl Tok {
    fn is(&self, s: &str) -> bool {
        self.text == s && self.k != K::Str
    }
    fn name(&self) -> Option<&str> {
        (self.k == K::Name).then_some(self.text.as_str())
    }
    fn adjacent(&self, next: &Tok) -> bool {
        !self.synth && !next.synth && self.end_line == next.line && self.end_col == next.col
    }
}

struct LogicalLine {
    indent: usize,
    toks: Vec<Tok>,
}

#[derive(Clone, Copy, Default)]
struct TokFlags {
    has_def: bool,
    has_import: bool,
    has_walrus: bool,
    has_with: bool,
    has_and_or: bool,
    has_open: bool,
    has_dict_sugar: bool,
}

#[inline]
fn match_op(b: &[u8]) -> Option<&'static str> {
    let c0 = *b.first()?;
    let c1 = b.get(1).copied().unwrap_or(0);
    let c2 = b.get(2).copied().unwrap_or(0);
    Some(match c0 {
        b'(' => "(",
        b')' => ")",
        b'[' => "[",
        b']' => "]",
        b'{' => "{",
        b'}' => "}",
        b',' => ",",
        b';' => ";",
        b'~' => "~",
        b'.' => if c1 == b'.' && c2 == b'.' { "..." } else { "." },
        b':' => if c1 == b'=' { ":=" } else { ":" },
        b'=' => if c1 == b'=' { "==" } else { "=" },
        b'!' => if c1 == b'=' { "!=" } else { "!" },
        b'+' => if c1 == b'=' { "+=" } else { "+" },
        b'-' => match c1 {
            b'>' => "->",
            b'=' => "-=",
            _ => "-",
        },
        b'*' => match c1 {
            b'*' => if c2 == b'=' { "**=" } else { "**" },
            b'=' => "*=",
            _ => "*",
        },
        b'/' => match c1 {
            b'/' => if c2 == b'=' { "//=" } else { "//" },
            b'=' => "/=",
            _ => "/",
        },
        b'%' => if c1 == b'=' { "%=" } else { "%" },
        b'@' => if c1 == b'=' { "@=" } else { "@" },
        b'&' => if c1 == b'=' { "&=" } else { "&" },
        b'|' => if c1 == b'=' { "|=" } else { "|" },
        b'^' => if c1 == b'=' { "^=" } else { "^" },
        b'<' => match c1 {
            b'<' => if c2 == b'=' { "<<=" } else { "<<" },
            b'=' => "<=",
            _ => "<",
        },
        b'>' => match c1 {
            b'>' => if c2 == b'=' { ">>=" } else { ">>" },
            b'=' => ">=",
            _ => ">",
        },
        _ => return None,
    })
}

fn syntax(file: &str, line: u32, col: u32, msg: impl Into<String>) -> Diag {
    Diag::new("E100", msg).at(Span::new(file, line as usize, col as usize, line as usize, col as usize + 1))
}

fn tokenize(src: &str, file: &str) -> (Vec<LogicalLine>, Vec<Diag>, u32, TokFlags) {
    let bytes = src.as_bytes();
    let n = bytes.len();
    let (mut i, mut line, mut col) = (0usize, 1u32, 1u32);
    let mut lines = Vec::with_capacity(16);
    let mut diags = Vec::new();
    let mut cur: Vec<Tok> = Vec::with_capacity(16);
    let mut depth = 0usize;
    let mut at_start = true;
    let mut indent = 0usize;
    let mut next_id = 0u32;
    let mut flags = TokFlags::default();

    macro_rules! adv_ascii {
        () => {{
            if bytes[i] == b'\n' {
                line += 1;
                col = 1;
            } else {
                col += 1;
            }
            i += 1;
        }};
    }
    macro_rules! adv_char {
        () => {{
            if bytes[i] < 0x80 {
                adv_ascii!();
            } else {
                let ch = src[i..].chars().next().unwrap();
                i += ch.len_utf8();
                col += 1;
            }
        }};
    }

    while i < n {
        if at_start && depth == 0 {
            let mut w = 0;
            while i < n && matches!(bytes[i], b' ' | b'\t' | 0x0c) {
                w = if bytes[i] == b'\t' { (w / 8 + 1) * 8 } else { w + 1 };
                adv_ascii!();
            }
            if i >= n {
                break;
            }
            if bytes[i] == b'\n' || bytes[i] == b'\r' {
                adv_ascii!();
                continue;
            }
            if bytes[i] == b'#' {
                while i < n && bytes[i] != b'\n' {
                    adv_char!();
                }
                continue;
            }
            indent = w;
            at_start = false;
        }
        let b0 = bytes[i];
        let (sl, sc) = (line, col);
        if matches!(b0, b' ' | b'\t' | 0x0c | b'\r') {
            adv_ascii!();
            continue;
        }
        if b0 == b'#' {
            while i < n && bytes[i] != b'\n' {
                adv_char!();
            }
            continue;
        }
        if b0 == b'\\'
            && (bytes.get(i + 1) == Some(&b'\n')
                || (bytes.get(i + 1) == Some(&b'\r') && bytes.get(i + 2) == Some(&b'\n')))
        {
            adv_ascii!();
            while i < n && bytes[i] != b'\n' {
                adv_ascii!();
            }
            if i < n {
                adv_ascii!();
            }
            continue;
        }
        if b0 == b'\n' {
            adv_ascii!();
            if depth == 0 {
                if !cur.is_empty() {
                    lines.push(LogicalLine { indent, toks: std::mem::take(&mut cur) });
                }
                at_start = true;
            }
            continue;
        }
        let start = i;
        let mut kind = None;
        // String literal, with an optional prefix of up to two ASCII letters (r/b/u/f).
        let q_at = if b0 == b'"' || b0 == b'\'' {
            Some(0usize)
        } else if matches!(b0 | 32, b'r' | b'b' | b'u' | b'f') {
            let b1 = bytes.get(i + 1).copied().unwrap_or(0);
            if b1 == b'"' || b1 == b'\'' {
                Some(1)
            } else if matches!(b1 | 32, b'r' | b'b' | b'u' | b'f')
                && matches!(bytes.get(i + 2), Some(b'"' | b'\''))
            {
                Some(2)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(pre) = q_at {
            let mut has_b = false;
            for k in 0..pre {
                if (bytes[i + k] | 32) == b'b' {
                    has_b = true;
                }
            }
            if has_b {
                diags.push(syntax(file, sl, sc, "bytes literals are not supported").hint("use a str"));
            }
            i += pre;
            col += pre as u32;
            let q = bytes[i];
            let triple = bytes.get(i + 1) == Some(&q) && bytes.get(i + 2) == Some(&q);
            let qlen = if triple { 3 } else { 1 };
            i += qlen;
            col += qlen as u32;
            let mut closed = false;
            while i < n {
                let ch = bytes[i];
                if ch == b'\\' {
                    adv_ascii!();
                    if i < n {
                        adv_char!();
                    }
                    continue;
                }
                if triple {
                    if ch == q && bytes.get(i + 1) == Some(&q) && bytes.get(i + 2) == Some(&q) {
                        i += 3;
                        col += 3;
                        closed = true;
                        break;
                    }
                } else if ch == q {
                    adv_ascii!();
                    closed = true;
                    break;
                } else if ch == b'\n' {
                    break;
                }
                adv_char!();
            }
            if !closed {
                diags.push(syntax(file, sl, sc, "unterminated string literal"));
            }
            kind = Some(K::Str);
        } else if b0.is_ascii_alphabetic() || b0 == b'_' {
            i += 1;
            col += 1;
            while i < n {
                let b = bytes[i];
                if b.is_ascii_alphanumeric() || b == b'_' {
                    i += 1;
                    col += 1;
                } else if b >= 0x80 {
                    let ch = src[i..].chars().next().unwrap();
                    if ch.is_alphanumeric() {
                        i += ch.len_utf8();
                        col += 1;
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            kind = Some(K::Name);
        } else if b0 >= 0x80 && src[i..].chars().next().is_some_and(char::is_alphabetic) {
            while i < n {
                let b = bytes[i];
                if b.is_ascii_alphanumeric() || b == b'_' {
                    i += 1;
                    col += 1;
                } else if b >= 0x80 {
                    let ch = src[i..].chars().next().unwrap();
                    if ch.is_alphanumeric() {
                        i += ch.len_utf8();
                        col += 1;
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            kind = Some(K::Name);
        } else if b0.is_ascii_digit() || (b0 == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let mut is_hex = false;
            while i < n {
                let b = bytes[i];
                if b.is_ascii_alphanumeric() || b == b'_' || b == b'.' {
                    if b == b'x' || b == b'X' {
                        is_hex = true;
                    }
                    let exp = (b == b'e' || b == b'E') && !is_hex;
                    i += 1;
                    col += 1;
                    if exp && matches!(bytes.get(i), Some(b'+' | b'-')) {
                        i += 1;
                        col += 1;
                    }
                } else if b >= 0x80 {
                    let ch = src[i..].chars().next().unwrap();
                    if ch.is_alphanumeric() {
                        i += ch.len_utf8();
                        col += 1;
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            kind = Some(K::Num);
        } else if let Some(op) = match_op(&bytes[i..]) {
            let len = op.len();
            i += len;
            col += len as u32;
            match op {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                ":=" => flags.has_walrus = true,
                _ => {}
            }
            kind = Some(K::Op);
        }
        match kind {
            Some(k) => {
                let text = &src[start..i];
                if k == K::Name {
                    match text {
                        "def" => flags.has_def = true,
                        "import" | "from" => flags.has_import = true,
                        "with" => flags.has_with = true,
                        "and" | "or" => flags.has_and_or = true,
                        "open" => flags.has_open = true,
                        "defaultdict" | "Counter" => flags.has_dict_sugar = true,
                        _ => {}
                    }
                }
                cur.push(Tok { k, text: text.to_string(), id: next_id, line: sl, col: sc, end_line: line, end_col: col, synth: false });
                next_id += 1;
            }
            None => {
                let ch = src[i..].chars().next().unwrap();
                diags.push(syntax(file, sl, sc, format!("unexpected character `{ch}`")));
                adv_char!();
            }
        }
    }
    if !cur.is_empty() {
        lines.push(LogicalLine { indent, toks: cur });
    }
    if depth > 0 {
        diags.push(syntax(file, line, col, "a bracket is never closed"));
    }
    (lines, diags, next_id, flags)
}

// =============================================================================================
// statements

type Toks = Vec<Tok>;

#[derive(Clone, Debug, Default)]
struct Body {
    stmts: Vec<Stmt>,
}

#[derive(Clone, Debug)]
struct Stmt {
    id: usize,
    /// The first token (keyword or start of the simple statement).
    head: Tok,
    node: Node,
    /// Analyses of this statement, computed once (planning asks for them per name).
    memo: Memo,
}

#[derive(Clone, Debug, Default)]
struct Memo {
    facts: std::cell::OnceCell<Facts>,
    /// Every name the statement or its nested bodies read or bind.
    names: std::cell::OnceCell<HashSet<String>>,
    /// Cached classification for `Node::Simple`.
    simple: std::cell::OnceCell<Simple>,
}

#[derive(Clone, Debug)]
struct Except {
    head: Tok,
    /// Exception class names (empty for a bare `except:`).
    classes: Vec<String>,
    name: Option<Tok>,
    body: Body,
}

#[derive(Clone, Debug)]
enum Node {
    Simple(Toks),
    If { arms: Vec<(Tok, Toks, Body)>, otherwise: Option<(Tok, Body)> },
    While { cond: Toks, body: Body },
    For { target: Toks, iter: Toks, body: Body },
    Def { name: Tok, params: Toks, ret: Toks, body: Body },
    Try { body: Body, handlers: Vec<Except>, orelse: Option<Body>, finally: Option<Body> },
    Record { name: Tok, fields: Vec<Toks> },
    /// `with open(...) as f, ...:` (flattened into its block before analysis).
    With { items: Vec<WithItem>, body: Body },
}

#[derive(Clone, Debug)]
struct WithItem {
    /// The `open` token.
    at: Tok,
    path: Toks,
    mode: FileMode,
    name: Tok,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileMode {
    Read,
    Write,
    Append,
}

const COMPOUND: &[&str] = &["if", "while", "for", "def", "try", "class", "with", "async", "match"];

struct Parser<'a> {
    lines: Vec<LogicalLine>,
    pos: usize,
    next_id: usize,
    diags: Vec<Diag>,
    file: &'a str,
    /// How many `def` bodies enclose the line being parsed.
    def_depth: usize,
    /// How many indented blocks enclose the line being parsed.
    block_depth: usize,
    /// Parsing the body of a `class` (not inside one of its methods).
    in_class: bool,
    /// Classes with methods, by the id of their placeholder statement.
    classes: HashMap<usize, ClassDef>,
}

/// A `class` with methods (or class attributes), before it becomes a record and functions.
#[derive(Clone, Debug)]
struct ClassDef {
    head: Tok,
    name: Tok,
    /// Class-level `name: T`, `name: T = v` and `name = v` statements.
    fields: Vec<Toks>,
    /// The methods, each with whether it is a `@staticmethod`.
    methods: Vec<(bool, Stmt)>,
}

/// How a lowered method treats its object (ptl records are values, so a method that changes
/// `self` returns the new object and the call writes it back).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MethodKind {
    /// Reads `self` only: `C__m(obj, args)`.
    Plain,
    /// Changes `self` and returns nothing: `obj = C__m(obj, args)`.
    Mutates,
    /// Changes `self` and returns a value: `C__m(obj, args)` is `(new_obj, value)`.
    MutatesValue,
    /// `@staticmethod`: `C__m(args)`.
    Static,
}

/// A Python class lowered to a Yukon record `C` plus functions `C__method` (and `__init_C`
/// when it has an `__init__`). Kept across workspace turns so later turns can call it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PyClass {
    pub name: String,
    /// `C(...)` calls `__init_C(...)` (else it is the record constructor).
    pub init: bool,
    /// `(name, Yukon annotation)` of each field, in order.
    pub fields: Vec<(String, String)>,
    pub methods: Vec<(String, MethodKind)>,
}

impl PyClass {
    fn method(&self, m: &str) -> Option<MethodKind> {
        self.methods.iter().find(|(n, _)| n == m).map(|(_, k)| *k)
    }
}

/// The deepest block nesting (CPython's tokenizer limit): deeper source is a syntax error, so
/// the front end, checker and compiler never recurse further.
const MAX_BLOCK_DEPTH: usize = 100;

/// Index of the first depth-0 `:` that ends a block header (lambda colons skipped).
fn header_colon(toks: &[Tok]) -> Option<usize> {
    let mut depth = 0i32;
    let mut lambdas = 0;
    for (i, t) in toks.iter().enumerate() {
        if t.k != K::Op && t.k != K::Name {
            continue;
        }
        match t.text.as_str() {
            "(" | "[" | "{" if t.k == K::Op => depth += 1,
            ")" | "]" | "}" if t.k == K::Op => depth -= 1,
            "lambda" if depth == 0 && t.k == K::Name => lambdas += 1,
            ":" if depth == 0 && t.k == K::Op => {
                if lambdas > 0 {
                    lambdas -= 1;
                } else {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Split at depth-0 occurrences of `sep` without cloning tokens.
fn split_top_slices<'a>(toks: &'a [Tok], sep: &str) -> Vec<&'a [Tok]> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (i, t) in toks.iter().enumerate() {
        if t.k == K::Op {
            match t.text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth -= 1,
                s if s == sep && depth == 0 => {
                    out.push(&toks[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
    }
    out.push(&toks[start..]);
    out
}

/// Split at depth-0 occurrences of `sep`.
fn split_top(toks: &[Tok], sep: &str) -> Vec<Toks> {
    split_top_slices(toks, sep).into_iter().map(|s| s.to_vec()).collect()
}

fn has_top(toks: &[Tok], sep: &str) -> bool {
    let mut depth = 0i32;
    for t in toks {
        if t.k == K::Op {
            match t.text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth -= 1,
                s if s == sep && depth == 0 => return true,
                _ => {}
            }
        }
    }
    false
}

impl<'a> Parser<'a> {
    fn id(&mut self) -> usize {
        self.next_id += 1;
        self.next_id
    }
    fn err(&mut self, t: &Tok, msg: impl Into<String>, hint: &str) {
        let mut d = Diag::new("E126", msg).at(Span::new(self.file, t.line as usize, t.col as usize, t.end_line as usize, t.end_col as usize));
        if !hint.is_empty() {
            d = d.hint(hint);
        }
        self.diags.push(d);
    }
    fn block(&mut self, indent: usize) -> Body {
        let mut body = Body::default();
        if self.block_depth >= MAX_BLOCK_DEPTH {
            let t = self.lines[self.pos].toks[0].clone();
            self.diags.push(syntax(self.file, t.line, t.col, "too many levels of indentation"));
            while self.lines.get(self.pos).is_some_and(|l| l.indent >= indent) {
                self.pos += 1;
            }
            return body;
        }
        self.block_depth += 1;
        while self.pos < self.lines.len() {
            let ind = self.lines[self.pos].indent;
            if ind < indent {
                break;
            }
            if ind > indent {
                let t = self.lines[self.pos].toks[0].clone();
                self.diags.push(syntax(self.file, t.line, t.col, "unexpected indent"));
                let nested = self.block(ind);
                body.stmts.extend(nested.stmts);
                continue;
            }
            let line = std::mem::take(&mut self.lines[self.pos].toks);
            self.pos += 1;
            self.statement(line, indent, &mut body);
        }
        self.block_depth -= 1;
        body
    }
    /// The body of a block header: a one-line suite or the indented lines that follow.
    fn suite(&mut self, rest: &[Tok], indent: usize, at: &Tok) -> Body {
        if !rest.is_empty() {
            let mut body = Body::default();
            for part in split_top(rest, ";") {
                if !part.is_empty() {
                    let s = self.simple(part, indent, true);
                    body.stmts.extend(s);
                }
            }
            return body;
        }
        match self.lines.get(self.pos) {
            Some(l) if l.indent > indent => {
                let ind = l.indent;
                self.block(ind)
            }
            _ => {
                self.diags.push(syntax(self.file, at.line, at.col, "expected an indented block"));
                Body::default()
            }
        }
    }
    fn peek_word(&self, indent: usize) -> Option<&str> {
        let l = self.lines.get(self.pos)?;
        (l.indent == indent).then(|| l.toks.first().and_then(|t| t.name()))?
    }
    fn header(&mut self, toks: &[Tok]) -> Option<(Toks, Toks)> {
        match header_colon(toks) {
            Some(c) => Some((toks[1..c].to_vec(), toks[c + 1..].to_vec())),
            None => {
                let t = toks.last().unwrap().clone();
                self.diags.push(syntax(self.file, t.end_line, t.end_col, "expected `:` at the end of the block header"));
                None
            }
        }
    }
    fn statement(&mut self, toks: Toks, indent: usize, out: &mut Body) {
        let head = toks[0].clone();
        let word = head.name().unwrap_or("");
        if head.is("@") {
            // Decorators: `@dataclass` (with a following class) and, in a class body,
            // `@staticmethod` are understood.
            let deco: String = toks[1..].iter().map(|t| t.text.as_str()).collect();
            if self.in_class && self.def_depth == 0 {
                match deco.as_str() {
                    "staticmethod" => {
                        let id = self.id();
                        out.stmts.push(Stmt { id, head, node: Node::Simple(toks), memo: Memo::default() });
                    }
                    "property" | "functools.cached_property" | "cached_property" => {
                        self.err(&head, "properties are not supported", "use a method (`def area(self): ...`) and call `obj.area()`")
                    }
                    d if d.ends_with(".setter") || d.ends_with(".getter") || d.ends_with(".deleter") => {
                        self.err(&head, "properties are not supported", "use a method (`def set_x(self, v): ...`)")
                    }
                    "classmethod" => self.err(&head, "`@classmethod` is not supported", "use `@staticmethod` and name the class"),
                    _ => self.err(&head, "decorators are not supported", "call the function explicitly"),
                }
                return;
            }
            if !matches!(deco.as_str(), "dataclass" | "dataclasses.dataclass" | "dataclass()") {
                self.err(&head, "decorators are not supported", "call the function explicitly");
            }
            return;
        }
        if !COMPOUND.contains(&word) || matches!(word, "match") && !toks.last().is_some_and(|t| t.is(":")) {
            if matches!(word, "elif" | "else" | "except" | "finally") && header_colon(&toks).is_some() {
                self.diags.push(syntax(self.file, head.line, head.col, format!("`{word}` without a matching block")));
                return;
            }
            for part in split_top(&toks, ";") {
                if !part.is_empty() {
                    let s = self.simple(part, indent, false);
                    out.stmts.extend(s);
                }
            }
            return;
        }
        let Some((h, rest)) = self.header(&toks) else { return };
        let id = self.id();
        let node = match word {
            "if" => {
                // `if __name__ == "__main__":` runs its body at the top level.
                let text: String = h.iter().map(|t| t.text.as_str()).collect();
                if indent == 0 && matches!(text.as_str(), "__name__==\"__main__\"" | "__name__=='__main__'") {
                    let body = self.suite(&rest, indent, &head);
                    out.stmts.extend(body.stmts);
                    return;
                }
                let body = self.suite(&rest, indent, &head);
                let mut arms = vec![(head.clone(), h, body)];
                let mut otherwise = None;
                while let Some(w) = self.peek_word(indent) {
                    if w != "elif" && w != "else" {
                        break;
                    }
                    let line = std::mem::take(&mut self.lines[self.pos].toks);
                    self.pos += 1;
                    let kw = line[0].clone();
                    let Some((h, rest)) = self.header(&line) else { break };
                    let body = self.suite(&rest, indent, &kw);
                    if kw.text == "elif" {
                        arms.push((kw, h, body));
                    } else {
                        otherwise = Some((kw, body));
                        break;
                    }
                }
                Node::If { arms, otherwise }
            }
            "while" | "for" => {
                let mut body = self.suite(&rest, indent, &head);
                let orelse = if self.peek_word(indent) == Some("else") {
                    let line = std::mem::take(&mut self.lines[self.pos].toks);
                    self.pos += 1;
                    let else_kw = line[0].clone();
                    self.header(&line).map(|(_, rest)| (else_kw, self.suite(&rest, indent, &head)))
                } else {
                    None
                };
                let loop_node = if word == "while" {
                    Node::While { cond: h, body: Body::default() }
                } else {
                    let in_at = h.iter().position(|t| t.is("in") && t.k == K::Name);
                    match in_at {
                        Some(k) if k > 0 && k + 1 < h.len() => Node::For { target: h[..k].to_vec(), iter: h[k + 1..].to_vec(), body: Body::default() },
                        _ => {
                            self.diags.push(syntax(self.file, head.line, head.col, "expected `for target in iterable:`"));
                            return;
                        }
                    }
                };
                if let Some((else_kw, else_body)) = orelse {
                    let flag_id = self.id();
                    let flag_name = format!("__py_brk_{flag_id}");
                    let mk = |k: K, text: String, at: &Tok| Tok {
                        k,
                        text,
                        id: 0,
                        line: at.line,
                        col: at.col,
                        end_line: at.line,
                        end_col: at.col,
                        synth: true,
                    };
                    // `flag = False` before the loop.
                    let init_toks = vec![
                        mk(K::Name, flag_name.clone(), &head),
                        mk(K::Op, "=".into(), &head),
                        mk(K::Name, "False".into(), &head),
                    ];
                    let init_id = self.id();
                    out.stmts.push(Stmt { id: init_id, head: head.clone(), node: Node::Simple(init_toks), memo: Memo::default() });
                    // Mark `break` statements belonging directly to this loop (skipping nested loops/defs).
                    fn mark_breaks(p: &mut Parser<'_>, b: &mut Body, flag_name: &str) {
                        let mut out_stmts = Vec::with_capacity(b.stmts.len());
                        for mut s in std::mem::take(&mut b.stmts) {
                            match &mut s.node {
                                Node::Simple(ts) if ts.len() == 1 && ts[0].is("break") => {
                                    let at = ts[0].clone();
                                    let set_toks = vec![
                                        Tok { k: K::Name, text: flag_name.into(), id: 0, line: at.line, col: at.col, end_line: at.line, end_col: at.col, synth: true },
                                        Tok { k: K::Op, text: "=".into(), id: 0, line: at.line, col: at.col, end_line: at.line, end_col: at.col, synth: true },
                                        Tok { k: K::Name, text: "True".into(), id: 0, line: at.line, col: at.col, end_line: at.line, end_col: at.col, synth: true },
                                    ];
                                    let set_id = p.id();
                                    out_stmts.push(Stmt { id: set_id, head: at, node: Node::Simple(set_toks), memo: Memo::default() });
                                    out_stmts.push(s);
                                }
                                Node::If { arms, otherwise } => {
                                    for (_, _, ab) in arms {
                                        mark_breaks(p, ab, flag_name);
                                    }
                                    if let Some((_, ob)) = otherwise {
                                        mark_breaks(p, ob, flag_name);
                                    }
                                    out_stmts.push(s);
                                }
                                Node::With { body, .. } => {
                                    mark_breaks(p, body, flag_name);
                                    out_stmts.push(s);
                                }
                                Node::Try { body, handlers, orelse, finally } => {
                                    mark_breaks(p, body, flag_name);
                                    for h in handlers {
                                        mark_breaks(p, &mut h.body, flag_name);
                                    }
                                    if let Some(ob) = orelse {
                                        mark_breaks(p, ob, flag_name);
                                    }
                                    if let Some(fb) = finally {
                                        mark_breaks(p, fb, flag_name);
                                    }
                                    out_stmts.push(s);
                                }
                                // Nested loops and defs have their own break targets.
                                _ => out_stmts.push(s),
                            }
                        }
                        b.stmts = out_stmts;
                    }
                    mark_breaks(self, &mut body, &flag_name);
                    let node = match loop_node {
                        Node::While { cond, .. } => Node::While { cond, body },
                        Node::For { target, iter, .. } => Node::For { target, iter, body },
                        _ => unreachable!(),
                    };
                    out.stmts.push(Stmt { id, head, node, memo: Memo::default() });
                    let cond = vec![
                        mk(K::Name, "not".into(), &else_kw),
                        mk(K::Name, flag_name, &else_kw),
                    ];
                    let if_id = self.id();
                    out.stmts.push(Stmt {
                        id: if_id,
                        head: else_kw.clone(),
                        node: Node::If { arms: vec![(else_kw, cond, else_body)], otherwise: None },
                        memo: Memo::default(),
                    });
                    return;
                }
                match loop_node {
                    Node::While { cond, .. } => Node::While { cond, body },
                    Node::For { target, iter, .. } => Node::For { target, iter, body },
                    _ => unreachable!(),
                }
            }
            "def" => {
                if indent > 0 && self.def_depth == 0 && !self.in_class {
                    self.err(&head, "a def inside a block is only supported inside another def", "move the def to the top level");
                    self.suite(&rest, indent, &head);
                    return;
                }
                self.def_depth += 1;
                let in_class = std::mem::replace(&mut self.in_class, false);
                let body = self.suite(&rest, indent, &head);
                self.in_class = in_class;
                self.def_depth -= 1;
                let name = h.first().cloned();
                let open = h.iter().position(|t| t.is("("));
                let close = open.and_then(|o| matching(&h, o));
                match (name, open, close) {
                    (Some(name), Some(o), Some(c)) if name.k == K::Name && o == 1 => {
                        let ret = if h.get(c + 1).is_some_and(|t| t.is("->")) { h[c + 2..].to_vec() } else { vec![] };
                        Node::Def { name, params: h[o + 1..c].to_vec(), ret, body }
                    }
                    _ => {
                        self.diags.push(syntax(self.file, head.line, head.col, "expected `def name(params):`"));
                        return;
                    }
                }
            }
            "try" => {
                let body = self.suite(&rest, indent, &head);
                let mut handlers = Vec::new();
                let mut orelse = None;
                let mut finally = None;
                while let Some(w) = self.peek_word(indent) {
                    if !matches!(w, "except" | "else" | "finally") {
                        break;
                    }
                    let line = std::mem::take(&mut self.lines[self.pos].toks);
                    self.pos += 1;
                    let kw = line[0].clone();
                    let Some((h, rest)) = self.header(&line) else { break };
                    let b = self.suite(&rest, indent, &kw);
                    match kw.text.as_str() {
                        "except" => {
                            let (classes, name) = match h.iter().position(|t| t.is("as") && t.k == K::Name) {
                                Some(a) => (&h[..a], h.get(a + 1).cloned()),
                                None => (&h[..], None),
                            };
                            let classes = classes
                                .iter()
                                .filter(|t| t.k == K::Name)
                                .map(|t| t.text.clone())
                                .collect::<Vec<_>>();
                            let mut classes = classes;
                            // `json.JSONDecodeError` -> `JSONDecodeError`
                            classes.retain(|c| c != "json" && c != "requests" && c != "subprocess");
                            handlers.push(Except { head: kw, classes, name, body: b });
                        }
                        "else" => orelse = Some(b),
                        _ => finally = Some(b),
                    }
                }
                if handlers.is_empty() && finally.is_none() {
                    self.diags.push(syntax(self.file, head.line, head.col, "`try` needs an `except` or `finally` block"));
                }
                Node::Try { body, handlers, orelse, finally }
            }
            "class" => {
                const HINT: &str = "a class holds typed fields, an `__init__` and methods; use composition instead of inheritance";
                let name = h.first().cloned().filter(|t| t.k == K::Name);
                // `class C:`, `class C():` and `class C(object):` only.
                let mut header: Option<(Tok, String, &str)> = None;
                if h.len() > 1 {
                    let inner = if h[1].is("(") && matching(&h, 1) == Some(h.len() - 1) { Some(&h[2..h.len() - 1]) } else { None };
                    match inner {
                        None => header = Some((h[1].clone(), "expected `class Name:` or `class Name(object):`".into(), "")),
                        Some(inner) => {
                            if let Some(m) = inner.iter().find(|t| t.is("metaclass")) {
                                header = Some((m.clone(), "metaclasses are not supported".into(), HINT));
                            } else if !inner.is_empty() && !(inner.len() == 1 && inner[0].is("object")) {
                                header = Some((inner[0].clone(), format!("class inheritance is not supported (`{}` is a base class)", inner.iter().map(|t| t.text.as_str()).collect::<String>()), "keep the other object in a field (composition), or copy the methods you need"));
                            }
                        }
                    }
                }
                let in_class = std::mem::replace(&mut self.in_class, true);
                let body = self.suite(&rest, indent, &head);
                self.in_class = in_class;
                if let Some((t, msg, hint)) = header {
                    self.err(&t, msg, hint);
                    return;
                }
                let Some(name) = name.filter(|_| indent == 0) else {
                    self.err(&head, "classes must be defined at the top level", HINT);
                    return;
                };
                let mut fields = Vec::new();
                let mut methods = Vec::new();
                let mut is_static = false;
                let mut typed_only = true;
                for s in body.stmts {
                    match &s.node {
                        Node::Simple(t) if t[0].is("@") => is_static = true,
                        Node::Simple(t) if t.len() == 1 && (t[0].k == K::Str || t[0].is("pass") || t[0].is("...")) => {}
                        Node::Simple(t) if t.len() >= 3 && t[0].k == K::Name && t[1].is(":") => {
                            typed_only &= !has_top(t, "=");
                            fields.push(t.clone());
                        }
                        Node::Simple(t) if t.len() >= 3 && t[0].k == K::Name && t[1].is("=") && split_top(t, "=").len() == 2 => {
                            typed_only = false;
                            fields.push(t.clone());
                        }
                        Node::Def { name: m, .. } => {
                            let n = m.text.as_str();
                            if matches!(n, "__getattr__" | "__getattribute__" | "__setattr__" | "__delattr__") {
                                self.err(m, format!("`{n}` is not supported: an object has the fields its class declares"), "declare every field (`name: type`) and read it as `obj.name`");
                            } else if n.starts_with("__") && n.ends_with("__") && n != "__init__" {
                                self.err(m, format!("the special method `{n}` is not supported (only `__init__`)"), "write a normal method and call it (`obj.describe()`)");
                            }
                            methods.push((std::mem::take(&mut is_static), s));
                        }
                        _ => self.err(&s.head, "a class body may only hold fields (`name: type = value`), methods and a docstring", HINT),
                    }
                }
                if methods.is_empty() && typed_only {
                    // A data class: a plain record, as before.
                    Node::Record { name, fields }
                } else {
                    self.classes.insert(id, ClassDef { head: head.clone(), name: name.clone(), fields, methods });
                    Node::Record { name, fields: vec![] }
                }
            }
            "with" => {
                let body = self.suite(&rest, indent, &head);
                let mut items = Vec::new();
                for part in split_top(&h, ",") {
                    match self.with_item(&part) {
                        Ok(item) => items.push(item),
                        Err((t, msg, hint)) => {
                            self.err(&t, msg, hint);
                            return;
                        }
                    }
                }
                Node::With { items, body }
            }
            _ => {
                self.err(&head, format!("`{word}` is not supported"), "");
                self.suite(&rest, indent, &head);
                return;
            }
        };
        out.stmts.push(Stmt { id, head, node, memo: Memo::default() });
    }
    /// `open(path[, mode], encoding=...) as name`.
    fn with_item(&self, part: &[Tok]) -> Result<WithItem, (Tok, String, &'static str)> {
        const HINT: &str = "use `with open(path) as f:` / `open(path, \"w\")` / `open(path, \"a\")`";
        let first = part.first().cloned().ok_or_else(|| (Tok { k: K::Op, text: String::new(), id: 0, line: 1, col: 1, end_line: 1, end_col: 1, synth: true }, "empty `with` item".to_string(), HINT))?;
        let unsupported = || (first.clone(), "`with` supports only `open(...) as name`".to_string(), HINT);
        if !first.is("open") || !part.get(1).is_some_and(|t| t.is("(")) {
            return Err(unsupported());
        }
        let close = matching(part, 1).ok_or_else(unsupported)?;
        let name = match &part[close + 1..] {
            [a, n] if a.is("as") && a.k == K::Name && n.k == K::Name => n.clone(),
            _ => return Err(unsupported()),
        };
        let mut path = None;
        let mut mode = None;
        let mut positional = 0;
        for arg in split_top(&part[2..close], ",") {
            if arg.is_empty() {
                continue;
            }
            if arg.len() >= 2 && arg[0].k == K::Name && arg[1].is("=") {
                match arg[0].text.as_str() {
                    "file" => path = Some(arg[2..].to_vec()),
                    "mode" => mode = Some(arg[2..].to_vec()),
                    "encoding" | "errors" | "newline" | "buffering" => {}
                    _ => return Err((arg[0].clone(), format!("open() keyword `{}` is not supported", arg[0].text), HINT)),
                }
                continue;
            }
            match positional {
                0 => path = Some(arg.clone()),
                1 => mode = Some(arg.clone()),
                _ => return Err((arg[0].clone(), "open() takes a path and a mode here".into(), HINT)),
            }
            positional += 1;
        }
        let path = path.filter(|p| !p.is_empty()).ok_or_else(|| (first.clone(), "open() needs a path".to_string(), HINT))?;
        let mode = match mode {
            None => FileMode::Read,
            Some(m) => {
                let lit = (m.len() == 1 && m[0].k == K::Str).then(|| m[0].text.trim_matches(|c| c == '"' || c == '\'').to_string());
                let Some(lit) = lit else { return Err((m[0].clone(), "the open() mode must be a string literal".into(), HINT)) };
                if lit.contains('b') {
                    return Err((m[0].clone(), "binary files are not supported".into(), "open the file in text mode"));
                }
                if lit.contains('+') {
                    return Err((m[0].clone(), "read-write (`+`) files are not supported".into(), "read the file, then write it in a second `with`"));
                }
                match lit.chars().find(|c| matches!(c, 'r' | 'w' | 'a' | 'x')) {
                    None | Some('r') => FileMode::Read,
                    Some('a') => FileMode::Append,
                    _ => FileMode::Write,
                }
            }
        };
        Ok(WithItem { at: first, path, mode, name })
    }
    fn simple(&mut self, toks: Toks, _indent: usize, _inline: bool) -> Vec<Stmt> {
        let head = toks[0].clone();
        let word = head.name().unwrap_or("");
        if COMPOUND.contains(&word) && word != "match" {
            self.diags.push(syntax(self.file, head.line, head.col, format!("`{word}` cannot be used in a one-line block")));
            return vec![];
        }
        match word {
            "global" | "nonlocal" => {
                self.err(&head, format!("`{word}` is not supported"), "pass the value in and return the new value");
                return vec![];
            }
            "yield" | "await" => {
                self.err(&head, format!("`{word}` is not supported"), "");
                return vec![];
            }
            _ => {}
        }
        if let Some(t) = toks.iter().find(|t| t.k == K::Name && matches!(t.text.as_str(), "yield" | "await")) {
            self.err(t, format!("`{}` is not supported", t.text), "");
            return vec![];
        }
        let id = self.id();
        vec![Stmt { id, head, node: Node::Simple(toks), memo: Memo::default() }]
    }
}

fn matching(toks: &[Tok], open: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (i, t) in toks.iter().enumerate().skip(open) {
        if t.k != K::Op {
            continue;
        }
        match t.text.as_str() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

// =============================================================================================
// names

const PY_KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif",
    "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal", "not", "or",
    "pass", "raise", "return", "try", "while", "with", "yield",
];
/// Python identifiers that are Yukon keywords: renamed with a trailing `_`.
const YUKON_ONLY_KEYWORDS: &[&str] = &["fn", "let", "var", "end", "test", "type"];

/// Indices of the tokens in `toks` that read or write a variable (attributes, keyword-argument
/// names, keywords, and names bound by comprehensions or lambdas are left out).
fn var_refs(toks: &[Tok]) -> Vec<usize> {
    // Names bound inside a bracket group by `for ... in` or by `lambda ...:`.
    let mut hidden: Vec<(usize, usize, String)> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut groups: Vec<(usize, usize)> = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        if t.k == K::Op {
            match t.text.as_str() {
                "(" | "[" | "{" => stack.push(i),
                ")" | "]" | "}" => {
                    if let Some(o) = stack.pop() {
                        groups.push((o, i));
                    }
                }
                _ => {}
            }
        }
    }
    let group_of = |i: usize| -> (usize, usize) {
        groups.iter().filter(|(o, c)| *o < i && i < *c).min_by_key(|(o, c)| c - o).copied().unwrap_or((0, toks.len()))
    };
    for (i, t) in toks.iter().enumerate() {
        if t.is("for") && t.k == K::Name {
            let (o, c) = group_of(i);
            let mut j = i + 1;
            while j < c && !(toks[j].is("in") && toks[j].k == K::Name) {
                if toks[j].k == K::Name {
                    hidden.push((o, c, toks[j].text.clone()));
                }
                j += 1;
            }
        }
        if t.is("lambda") && t.k == K::Name {
            let (_, c) = group_of(i);
            let mut j = i + 1;
            let mut depth = 0;
            while j < c {
                let u = &toks[j];
                if u.is("(") || u.is("[") || u.is("{") {
                    depth += 1;
                } else if u.is(")") || u.is("]") || u.is("}") {
                    depth -= 1;
                } else if u.is(":") && depth == 0 {
                    break;
                } else if u.k == K::Name && depth == 0 && (j == i + 1 || toks[j - 1].is(",") || toks[j - 1].is("*") || toks[j - 1].is("**")) {
                    hidden.push((i, c, u.text.clone()));
                }
                j += 1;
            }
        }
    }
    let mut out = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        if t.k != K::Name || PY_KEYWORDS.contains(&t.text.as_str()) {
            continue;
        }
        if i > 0 && toks[i - 1].is(".") {
            continue;
        }
        if is_kwarg(toks, i) {
            continue;
        }
        if hidden.iter().any(|(o, c, n)| *o <= i && i < *c && *n == t.text) {
            continue;
        }
        out.push(i);
    }
    out
}

/// `name=` inside a call's parentheses (a keyword argument), not `==`.
fn is_kwarg(toks: &[Tok], i: usize) -> bool {
    if !toks.get(i + 1).is_some_and(|t| t.is("=")) {
        return false;
    }
    let mut depth = 0i32;
    for t in toks[..i].iter().rev() {
        if t.is(")") || t.is("]") || t.is("}") {
            depth += 1;
        } else if t.is("(") || t.is("[") || t.is("{") {
            if depth == 0 {
                return t.is("(");
            }
            depth -= 1;
        }
    }
    false
}

fn names_in(toks: &[Tok]) -> HashSet<String> {
    var_refs(toks).into_iter().map(|i| toks[i].text.clone()).collect()
}

/// Names bound by an assignment target (`a`, `a, b`, `(a, [b, c])`, `*rest`).
fn target_names(toks: &[Tok]) -> Option<Vec<String>> {
    let mut t = toks;
    if t.is_empty() {
        return None;
    }
    if (t[0].is("(") || t[0].is("[")) && matching(t, 0) == Some(t.len() - 1) {
        t = &t[1..t.len() - 1];
    }
    let parts = split_top_slices(t, ",");
    if parts.len() == 1 {
        let p = parts[0];
        return match p {
            [n] if n.k == K::Name && !PY_KEYWORDS.contains(&n.text.as_str()) => Some(vec![n.text.clone()]),
            [s, n] if s.is("*") && n.k == K::Name => Some(vec![n.text.clone()]),
            _ if p.len() > 1 && (p[0].is("(") || p[0].is("[")) => target_names(p),
            _ => None,
        };
    }
    let mut out = Vec::with_capacity(parts.len());
    for p in parts {
        if p.is_empty() {
            continue;
        }
        out.extend(target_names(p)?);
    }
    Some(out)
}

/// The variable at the root of a target like `a[i]`, `a.x`, `a[i].y`.
fn target_root(toks: &[Tok]) -> Option<String> {
    let first = toks.first()?;
    (first.k == K::Name && toks.len() > 1 && (toks[1].is("[") || toks[1].is("."))).then(|| first.text.clone())
}

#[derive(Debug, Clone)]
enum Simple {
    /// `t1 = t2 = value` with an optional annotation on a single target.
    Assign { targets: Vec<Toks>, ann: Option<Toks>, value: Toks },
    AugAssign { target: Toks, op: Tok, value: Toks },
    /// `x: int` (no value).
    Declare { target: Tok, ann: Toks },
    Other,
}

fn classify_stmt<'a>(s: &'a Stmt, toks: &[Tok]) -> &'a Simple {
    s.memo.simple.get_or_init(|| classify(toks))
}

fn classify(toks: &[Tok]) -> Simple {
    if toks.first().and_then(|t| t.name()).is_some_and(|w| PY_KEYWORDS.contains(&w) && !matches!(w, "None" | "True" | "False" | "lambda" | "not")) {
        return Simple::Other;
    }
    let parts = split_top_slices(toks, "=");
    if parts.len() >= 2 && parts.iter().all(|p| !p.is_empty()) {
        let value = parts.last().unwrap().to_vec();
        let mut targets: Vec<Toks> = parts[..parts.len() - 1].iter().map(|s| s.to_vec()).collect();
        let mut ann = None;
        if targets.len() == 1 {
            let colon = split_top_slices(&targets[0], ":");
            if colon.len() == 2 {
                ann = Some(colon[1].to_vec());
                targets[0] = colon[0].to_vec();
            }
        }
        return Simple::Assign { targets, ann, value };
    }
    let mut depth = 0;
    for (i, t) in toks.iter().enumerate() {
        if t.k != K::Op {
            continue;
        }
        match t.text.as_str() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth -= 1,
            s if depth == 0 && s.len() >= 2 && s.ends_with('=') && !matches!(s, "==" | "!=" | "<=" | ">=") => {
                return Simple::AugAssign { target: toks[..i].to_vec(), op: t.clone(), value: toks[i + 1..].to_vec() };
            }
            _ => {}
        }
    }
    let colon = split_top_slices(toks, ":");
    if colon.len() == 2 && colon[0].len() == 1 && colon[0][0].k == K::Name {
        return Simple::Declare { target: colon[0][0].clone(), ann: colon[1].to_vec() };
    }
    Simple::Other
}

/// What a statement binds and reads directly (not in nested bodies).
#[derive(Default, Debug, Clone)]
struct Facts {
    binds: Vec<String>,
    reads: HashSet<String>,
}

fn facts(s: &Stmt) -> &Facts {
    s.memo.facts.get_or_init(|| compute_facts(s))
}

fn compute_facts(s: &Stmt) -> Facts {
    let mut f = Facts::default();
    match &s.node {
        Node::Simple(toks) => match classify_stmt(s, toks) {
            Simple::Assign { targets, value, .. } => {
                f.reads = names_in(value);
                for t in targets {
                    match target_names(t) {
                        Some(ns) => f.binds.extend(ns),
                        None => f.reads.extend(names_in(t)),
                    }
                }
            }
            Simple::AugAssign { target, value, .. } => {
                f.reads = names_in(value);
                f.reads.extend(names_in(target));
            }
            Simple::Declare { target, .. } => f.binds.push(target.text.clone()),
            Simple::Other => f.reads = names_in(toks),
        },
        Node::If { arms, .. } => {
            for (_, c, _) in arms {
                f.reads.extend(names_in(c));
            }
        }
        Node::While { cond, .. } => f.reads = names_in(cond),
        Node::For { target, iter, .. } => {
            f.reads = names_in(iter);
            f.binds = target_names(target).unwrap_or_default();
        }
        Node::With { items, .. } => {
            for it in items {
                f.reads.extend(names_in(&it.path));
                f.binds.push(it.name.text.clone());
            }
        }
        Node::Def { .. } | Node::Try { .. } | Node::Record { .. } => {}
    }
    f
}

/// Nested bodies of a statement (for `Try`, the handlers come with their binding).
fn bodies(s: &Stmt) -> Vec<(&Body, Option<String>)> {
    match &s.node {
        Node::Simple(_) | Node::Def { .. } | Node::Record { .. } => vec![],
        Node::If { arms, otherwise } => {
            let mut v: Vec<_> = arms.iter().map(|(_, _, b)| (b, None)).collect();
            if let Some((_, b)) = otherwise {
                v.push((b, None));
            }
            v
        }
        Node::While { body, .. } | Node::For { body, .. } | Node::With { body, .. } => vec![(body, None)],
        Node::Try { body, handlers, orelse, finally } => {
            let mut v = vec![(body, None)];
            v.extend(handlers.iter().map(|h| (&h.body, h.name.as_ref().map(|t| t.text.clone()))));
            if let Some(b) = orelse {
                v.push((b, None));
            }
            if let Some(b) = finally {
                v.push((b, None));
            }
            v
        }
    }
}

fn names_of(s: &Stmt) -> &HashSet<String> {
    s.memo.names.get_or_init(|| {
        let f = facts(s);
        let mut names: HashSet<String> = f.reads.iter().chain(&f.binds).cloned().collect();
        for (b, bind) in bodies(s) {
            names.extend(bind);
            for inner in &b.stmts {
                names.extend(names_of(inner).iter().cloned());
            }
        }
        names
    })
}

fn occurs(s: &Stmt, n: &str) -> bool {
    names_of(s).contains(n)
}

fn assigned_in(body: &Body, n: &str) -> bool {
    body.stmts.iter().any(|s| {
        let direct = match &s.node {
            Node::Simple(t) => match classify(t) {
                Simple::Assign { targets, .. } => targets.iter().any(|t| target_names(t).is_some_and(|ns| ns.iter().any(|x| x == n))),
                Simple::AugAssign { target, .. } => target.len() == 1 && target[0].text == n,
                Simple::Declare { target, .. } => target.text == n,
                Simple::Other => false,
            },
            Node::For { target, .. } => target_names(target).is_some_and(|ns| ns.iter().any(|x| x == n)),
            _ => false,
        };
        direct || bodies(s).iter().any(|(b, bind)| bind.as_deref() == Some(n) || assigned_in(b, n))
    })
}

/// A statement whose first contact with `n` is an unconditional (re)binding, so the value of
/// `n` from before the statement is never read.
fn closed(s: &Stmt, n: &str) -> bool {
    let f = facts(s);
    match &s.node {
        Node::Simple(_) => f.binds.iter().any(|b| b == n) && !f.reads.contains(n),
        Node::For { body, .. } => {
            !f.reads.contains(n) && (f.binds.iter().any(|b| b == n) || closed_block(body, n))
        }
        Node::Def { .. } | Node::Record { .. } => true,
        _ => !f.reads.contains(n) && bodies(s).iter().all(|(b, bind)| bind.as_deref() == Some(n) || closed_block(b, n)),
    }
}

fn closed_block(b: &Body, n: &str) -> bool {
    let cs: Vec<&Stmt> = b.stmts.iter().filter(|s| occurs(s, n)).collect();
    match cs.first() {
        None => true,
        Some(first) => cs.iter().all(|s| closed(s, n)) || (matches!(first.node, Node::Simple(_)) && closed(first, n)),
    }
}

// =============================================================================================
// planning: where each name is declared

#[derive(Default)]
struct Plans {
    /// Declarations to emit before a statement: (name, initial value guess).
    hoist: HashMap<usize, Vec<(String, String)>>,
}

fn plan_block_with_occ<'a>(cs_all: &[&'a Stmt], n: &str, readers: &HashSet<usize>, forced: bool, plans: &mut Plans) {
    let cs: Vec<&Stmt> = if readers.is_empty() {
        cs_all.to_vec()
    } else {
        cs_all.iter().copied().filter(|s| !readers.contains(&s.id)).collect()
    };
    let Some(first) = cs.first() else { return };
    if !forced && cs.iter().all(|s| closed(s, n)) {
        for s in &cs {
            for (body, bind) in bodies(s) {
                if bind.as_deref() != Some(n) || body.stmts.iter().any(|x| occurs(x, n)) {
                    plan_block(body, n, readers, plans);
                }
            }
        }
        return;
    }
    if matches!(first.node, Node::Simple(_)) && closed(first, n) {
        return; // declared by its first binding
    }
    let guess = guess_for(&cs, n).unwrap_or_else(|| "None".into());
    plans.hoist.entry(first.id).or_default().push((n.to_string(), guess));
}

fn plan_block(b: &Body, n: &str, readers: &HashSet<usize>, plans: &mut Plans) {
    let cs: Vec<&Stmt> = b.stmts.iter().filter(|s| occurs(s, n) && !readers.contains(&s.id)).collect();
    let forced = !readers.is_empty() && b.stmts.iter().any(|s| readers.contains(&s.id));
    let Some(first) = cs.first() else { return };
    if !forced && cs.iter().all(|s| closed(s, n)) {
        for s in &cs {
            for (body, bind) in bodies(s) {
                if bind.as_deref() != Some(n) || body.stmts.iter().any(|x| occurs(x, n)) {
                    plan_block(body, n, readers, plans);
                }
            }
        }
        return;
    }
    if matches!(first.node, Node::Simple(_)) && closed(first, n) {
        return; // declared by its first binding
    }
    let guess = guess_for(&cs, n).unwrap_or_else(|| "None".into());
    plans.hoist.entry(first.id).or_default().push((n.to_string(), guess));
}

/// A typed zero for a hoisted declaration, from the first binding's value.
fn guess_for(stmts: &[&Stmt], n: &str) -> Option<String> {
    for s in stmts {
        match &s.node {
            Node::Simple(t) => match classify_stmt(s, t) {
                Simple::Assign { targets, value, ann } if targets.iter().any(|t| t.len() == 1 && t[0].text == n) => {
                    if let Some(ann) = ann {
                        return zero(&ann.iter().map(|t| t.text.as_str()).collect::<String>()).map(|z| z.to_string());
                    }
                    return guess_value(value);
                }
                Simple::Declare { target, ann } if target.text == n => {
                    return zero(&ann.iter().map(|t| t.text.as_str()).collect::<String>()).map(|z| z.to_string());
                }
                _ => {}
            },
            Node::For { target, iter, .. } if target.len() == 1 && target[0].text == n => {
                if iter.first().is_some_and(|t| t.is("range")) {
                    return Some("0".into());
                }
                return None;
            }
            _ => {}
        }
        for (b, _) in bodies(s) {
            let inner: Vec<&Stmt> = b.stmts.iter().collect();
            if let Some(g) = guess_for(&inner, n) {
                return Some(g);
            }
        }
    }
    None
}

fn guess_value(v: &[Tok]) -> Option<String> {
    let first = v.first()?;
    let single = v.len() == 1;
    Some(match first.k {
        K::Num if single => {
            let t = first.text.to_ascii_lowercase();
            if !t.starts_with("0x") && (t.contains('.') || t.contains('e')) { "0.0".into() } else { "0".into() }
        }
        K::Str => "\"\"".into(),
        K::Name if single && matches!(first.text.as_str(), "True" | "False") => "False".into(),
        K::Name if v.get(1).is_some_and(|t| t.is("(")) => match first.text.as_str() {
            "int" | "len" | "round" | "ord" => "0".into(),
            "float" => "0.0".into(),
            "str" | "input" | "repr" | "chr" => "\"\"".into(),
            "list" | "sorted" => "[]".into(),
            "dict" => "{}".into(),
            "set" => "set()".into(),
            "bool" | "isinstance" | "any" | "all" => "False".into(),
            _ => return None,
        },
        K::Op if first.is("[") && v.len() == 2 => "[]".into(),
        K::Op if first.is("{") && v.len() == 2 => "{}".into(),
        _ => return None,
    })
}

/// The zero value of a Yukon/Python type annotation.
fn zero(ty: &str) -> Option<&'static str> {
    let ty = ty.trim();
    let base = ty.split('[').next().unwrap_or(ty).trim();
    Some(match base {
        "int" => "0",
        "float" => "0.0",
        "str" => "\"\"",
        "bool" => "False",
        "list" | "List" => "[]",
        "dict" | "Dict" => "{}",
        "set" | "Set" => "set()",
        _ => return None,
    })
}

// =============================================================================================
// the program

/// A parsed Python program, ready to emit.
struct Program {
    body: Body,
    file: String,
    plans: Plans,
    /// alias -> module (`np` -> `numpy`, `m` -> `math`, `path` -> `os.path`).
    aliases: HashMap<String, String>,
    /// imported name -> qualified builtin (`sqrt` -> `math.sqrt`).
    imported: HashMap<String, String>,
    /// Every name the program binds (assignments, parameters, functions, loop targets).
    bound: HashSet<String>,
    /// Per function: names bound in the body (Python locals).
    def_locals: HashMap<usize, HashSet<String>>,
    /// Per function: parameters that are reassigned or mutated.
    var_params: HashMap<usize, HashSet<String>>,
    uses_try: bool,
    /// Raw Python source shared with `Lowering` (sliced lazily only when formatting diagnostics).
    src: std::sync::Arc<str>,
    /// Ids for statements and tokens made by the lowering passes.
    next_stmt: usize,
    next_tok: u32,
    /// `with open(...)` temporaries.
    files: usize,
    /// Errors found by the lowering passes.
    pass_diags: Vec<Diag>,
    /// Functions annotated `-> bool` (their calls are bool operands for `or`/`and`).
    bool_fns: HashSet<String>,
    /// Module-level names an earlier turn declared (see [`Known`]).
    known: HashSet<String>,
    /// Python classes in force (earlier turns' and this program's).
    classes: Vec<PyClass>,
    /// Lowered method functions: def name -> (class, name of the `self` parameter).
    method_of: HashMap<String, (String, String)>,
    /// Functions and records earlier turns defined.
    known_defs: HashSet<String>,
}

const MODULES: &[&str] = &[
    "math", "json", "csv", "re", "random", "time", "hashlib", "base64", "uuid", "datetime", "os", "os.path", "shutil",
    "tempfile", "glob", "subprocess", "requests", "logging", "sys", "numpy", "typing", "dataclasses", "__future__",
    "collections", "itertools", "statistics", "functools", "string", "heapq", "bisect", "operator",
];
const MUTATORS: &[&str] = &[
    "append", "extend", "insert", "pop", "remove", "sort", "reverse", "clear", "update", "add", "discard", "setdefault",
    "popitem",
];

fn all_binds(body: &Body, out: &mut HashSet<String>) {
    for s in &body.stmts {
        out.extend(facts(s).binds.iter().cloned());
        match &s.node {
            Node::Def { name, params, .. } => {
                out.insert(name.text.clone());
                for p in split_top(params, ",") {
                    if let Some(t) = p.iter().find(|t| t.k == K::Name) {
                        out.insert(t.text.clone());
                    }
                }
            }
            Node::Record { name, .. } => {
                out.insert(name.text.clone());
            }
            _ => {}
        }
        for (b, bind) in bodies(s) {
            if let Some(n) = bind {
                out.insert(n);
            }
            all_binds(b, out);
        }
        if let Node::Def { body, .. } = &s.node {
            all_binds(body, out);
        }
    }
}

fn mutated_roots(body: &Body, out: &mut HashSet<String>) {
    for s in &body.stmts {
        if let Node::Simple(t) = &s.node {
            match classify(t) {
                Simple::Assign { targets, .. } => {
                    for tg in targets {
                        match target_names(&tg) {
                            Some(ns) => out.extend(ns),
                            None => out.extend(target_root(&tg)),
                        }
                    }
                }
                Simple::AugAssign { target, .. } => {
                    out.extend(target_root(&target));
                    if target.len() == 1 {
                        out.insert(target[0].text.clone());
                    }
                }
                _ => {}
            }
        }
        // `xs.append(...)` anywhere in the statement's own tokens.
        let own: Vec<&Toks> = match &s.node {
            Node::Simple(t) => vec![t],
            Node::If { arms, .. } => arms.iter().map(|(_, c, _)| c).collect(),
            Node::While { cond, .. } => vec![cond],
            Node::For { iter, .. } => vec![iter],
            _ => vec![],
        };
        for t in own {
            for i in 0..t.len().saturating_sub(3) {
                if t[i].k == K::Name && t[i + 1].is(".") && MUTATORS.contains(&t[i + 2].text.as_str()) && t[i + 3].is("(") && (i == 0 || !t[i - 1].is(".")) {
                    out.insert(t[i].text.clone());
                }
            }
            for i in 0..t.len().saturating_sub(2) {
                let m = t[i + 1].text.as_str();
                // `self.items.append(...)`, `rows[0].tags.add(...)`: the root changes.
                if t[i].is(".") && t[i + 1].k == K::Name && t[i + 2].is("(") && (MUTATORS.contains(&m) || INPLACE_FNS.contains(&m)) {
                    let root = &t[primary_start(&t[..i])..i];
                    if root.len() > 1 && root[0].k == K::Name && !root.iter().any(|u| u.is("(")) {
                        out.insert(root[0].text.clone());
                    }
                }
                // `heapq.heappush(h, x)` changes `h` (it is `h.heappush(x)`).
                if t[i].k == K::Name && INPLACE_FNS.contains(&t[i].text.as_str()) && t[i + 1].is("(") && t[i + 2].k == K::Name {
                    out.insert(t[i + 2].text.clone());
                }
            }
        }
        if let Node::For { target, .. } = &s.node {
            out.extend(target_names(target).unwrap_or_default());
        }
        for (b, bind) in bodies(s) {
            out.extend(bind);
            mutated_roots(b, out);
        }
    }
}

impl Program {
    fn parse_known(src: &str, file: &str, known: Option<&Known>) -> Result<Program, Vec<Diag>> {
        let (lines, mut diags, next_tok, flags) = tokenize(src, file);
        let mut p = Parser { lines, pos: 0, next_id: 0, diags: vec![], file, def_depth: 0, block_depth: 0, in_class: false, classes: HashMap::default() };
        let body = if p.lines.is_empty() { Body::default() } else { p.block(p.lines[0].indent) };
        diags.extend(p.diags);
        let class_defs = p.classes;
        let has_classes = !class_defs.is_empty();
        let mut program = Program {
            body,
            file: file.into(),
            plans: Plans::default(),
            aliases: HashMap::default(),
            imported: HashMap::default(),
            bound: HashSet::default(),
            def_locals: HashMap::default(),
            var_params: HashMap::default(),
            uses_try: false,
            src: std::sync::Arc::from(src),
            next_stmt: p.next_id + 1,
            next_tok,
            files: 0,
            pass_diags: Vec::new(),
            bool_fns: HashSet::default(),
            known: HashSet::default(),
            classes: Vec::new(),
            method_of: HashMap::default(),
            known_defs: HashSet::default(),
        };
        if let Some(k) = known {
            program.aliases.extend(k.aliases.iter().cloned());
            program.imported.extend(k.imported.iter().cloned());
            program.classes.extend(k.classes.iter().cloned());
            program.known_defs.extend(k.defs.iter().cloned());
            for g in &k.globals {
                // `end_` is how an earlier turn spelled the Python name `end`.
                let python = g.strip_suffix('_').filter(|b| YUKON_ONLY_KEYWORDS.contains(b)).unwrap_or(g);
                program.known.insert(python.to_string());
                program.bound.insert(python.to_string());
            }
            program.bound.extend(k.defs.iter().cloned());
        }
        let mut mutated_tree = false;
        if has_classes {
            program.lower_classes(class_defs);
            mutated_tree = true;
        }
        if flags.has_def || has_classes {
            program.hoist_nested_defs();
            mutated_tree = true;
        }
        diags.append(&mut program.pass_diags);
        if mutated_tree {
            reset_memos(&mut program.body);
        }
        if flags.has_import {
            program.imports(&mut diags);
        }
        if !program.classes.is_empty() {
            program.lower_calls();
            diags.append(&mut program.pass_diags);
            reset_memos(&mut program.body);
        }
        if program.sugar_with_flags(flags) {
            reset_memos(&mut program.body);
        }
        if diags.iter().any(Diag::is_error) {
            for d in &mut diags {
                *d = d.clone().with_source(src);
            }
            return Err(diags);
        }
        all_binds(&program.body, &mut program.bound);
        program.plan();
        Ok(program)
    }

    /// Record and remove import lines (they lower to nothing).
    fn imports(&mut self, diags: &mut Vec<Diag>) {
        let file = self.file.clone();
        let mut walk = |stmts: &mut Vec<Stmt>, this: &mut Program| {
            stmts.retain(|s| {
                let Node::Simple(t) = &s.node else { return true };
                let w = t[0].name().unwrap_or("");
                if w != "import" && w != "from" {
                    return true;
                }
                let dotted = |ts: &[Tok]| ts.iter().map(|t| t.text.as_str()).collect::<String>();
                let bad = |m: &str, t: &Tok, diags: &mut Vec<Diag>| {
                    let hint = match crate::error::suggest(m, MODULES.iter().copied()) {
                        Some(s) => format!(
                            "did you mean `{s}`? built-in modules: math json csv re random time hashlib base64 uuid datetime os os.path shutil tempfile glob subprocess requests logging sys numpy collections itertools statistics functools string heapq bisect operator"
                        ),
                        None => "built-in modules: math json csv re random time hashlib base64 uuid datetime os os.path shutil tempfile glob subprocess requests logging sys numpy collections itertools statistics functools string heapq bisect operator".into(),
                    };
                    diags.push(
                        Diag::new("E126", format!("module `{m}` is not available"))
                            .at(Span::new(&file, t.line as usize, t.col as usize, t.end_line as usize, t.end_col as usize))
                            .hint(hint),
                    );
                };
                if w == "import" {
                    for part in split_top(&t[1..], ",") {
                        let (m, alias) = match part.iter().position(|t| t.is("as")) {
                            Some(a) => (dotted(&part[..a]), part.get(a + 1).map(|t| t.text.clone())),
                            None => (dotted(&part), None),
                        };
                        if !MODULES.contains(&m.as_str()) {
                            bad(&m, &part[0], diags);
                            continue;
                        }
                        let alias = alias.unwrap_or_else(|| m.split('.').next().unwrap_or(&m).to_string());
                        let module = if alias == "os" { "os".to_string() } else { m.clone() };
                        this.aliases.insert(alias, module);
                    }
                } else {
                    let Some(k) = t.iter().position(|t| t.is("import") && t.k == K::Name) else { return false };
                    let m = dotted(&t[1..k]);
                    if !MODULES.contains(&m.as_str()) {
                        bad(&m, &t[1], diags);
                        return false;
                    }
                    let names: Vec<Tok> = t[k + 1..].iter().filter(|t| !t.is("(") && !t.is(")")).cloned().collect();
                    for part in split_top(&names, ",") {
                        let Some(n) = part.first() else { continue };
                        let alias = match part.iter().position(|t| t.is("as")) {
                            Some(a) => part.get(a + 1).map(|t| t.text.clone()).unwrap_or_default(),
                            None => n.text.clone(),
                        };
                        if n.is("*") {
                            continue;
                        }
                        match m.as_str() {
                            "typing" | "dataclasses" | "__future__" => {}
                            "datetime" if n.text == "datetime" => {
                                this.aliases.insert(alias, "datetime".into());
                            }
                            "datetime" if n.text == "date" => {
                                this.aliases.insert(alias, "datetime.date".into());
                            }
                            "os" if n.text == "path" => {
                                this.aliases.insert(alias, "os.path".into());
                            }
                            "numpy" if n.text == "random" || n.text == "linalg" => {
                                this.aliases.insert(alias, format!("numpy.{}", n.text));
                            }
                            _ => {
                                this.imported.insert(alias, format!("{m}.{}", n.text));
                            }
                        }
                    }
                }
                false
            });
        };
        let mut body = std::mem::take(&mut self.body);
        walk(&mut body.stmts, self);
        for s in &mut body.stmts {
            if let Node::Def { body, .. } = &mut s.node {
                walk(&mut body.stmts, self);
            }
        }
        self.body = body;
    }

    fn plan(&mut self) {
        let mut plans = Plans::default();
        // Functions.
        let mut module_readers: HashMap<String, HashSet<usize>> = HashMap::default();
        let mut module_names = HashSet::default();
        for s in &self.body.stmts {
            if !matches!(s.node, Node::Def { .. } | Node::Record { .. }) {
                module_names.extend(facts(s).binds.iter().cloned());
                for (b, bind) in bodies(s) {
                    module_names.extend(bind);
                    all_binds(b, &mut module_names);
                }
            }
        }
        let empty = HashSet::default();
        for s in &self.body.stmts {
            if let Node::Def { params, body, .. } = &s.node {
                let params: HashSet<String> = split_top_slices(params, ",")
                    .iter()
                    .filter_map(|p| p.iter().find(|t| t.k == K::Name).map(|t| t.text.clone()))
                    .collect();
                let mut locals = HashSet::default();
                all_binds(body, &mut locals);
                let mut mutated = HashSet::default();
                mutated_roots(body, &mut mutated);
                self.var_params.insert(s.id, params.intersection(&mutated).cloned().collect());
                let mut free_reads = HashSet::default();
                collect_reads(body, &mut free_reads);
                for n in &free_reads {
                    if !locals.contains(n) && !params.contains(n) && module_names.contains(n) {
                        module_readers.entry(n.clone()).or_default().insert(s.id);
                    }
                }
                let mut by_name: HashMap<&str, Vec<&Stmt>> = HashMap::default();
                for inner in &body.stmts {
                    for name in names_of(inner) {
                        if locals.contains(name) && !params.contains(name) {
                            by_name.entry(name.as_str()).or_default().push(inner);
                        }
                    }
                }
                for n in locals.difference(&params) {
                    if let Some(occ) = by_name.get(n.as_str()) {
                        plan_block_with_occ(occ, n, &empty, false, &mut plans);
                    }
                }
                self.def_locals.insert(s.id, locals);
            }
        }
        if !module_names.is_empty() {
            let mut by_name: HashMap<&str, Vec<&Stmt>> = HashMap::default();
            for s in &self.body.stmts {
                for name in names_of(s) {
                    if module_names.contains(name) {
                        by_name.entry(name.as_str()).or_default().push(s);
                    }
                }
            }
            let mut names: Vec<&String> = module_names.iter().collect();
            names.sort();
            for n in names {
                if let Some(occ) = by_name.get(n.as_str()) {
                    let readers = module_readers.get(n).unwrap_or(&empty);
                    let forced = !readers.is_empty();
                    plan_block_with_occ(occ, n, readers, forced, &mut plans);
                }
            }
        }
        self.plans = plans;
    }
}

fn collect_reads(body: &Body, out: &mut HashSet<String>) {
    for s in &body.stmts {
        out.extend(facts(s).reads.iter().cloned());
        for (b, _) in bodies(s) {
            collect_reads(b, out);
        }
    }
}

// =============================================================================================
// emission

/// Fixes learned from checker rounds.
#[derive(Default, Debug)]
struct Overrides {
    /// Token id range -> (prefix, suffix) for conditions that need explicit truthiness.
    wraps: BTreeMap<(u32, u32), (String, String)>,
    /// Declaration key -> (annotation, initial value).
    decls: HashMap<String, (String, Option<String>)>,
    /// `def id:name` parameters that must be `var`.
    var_params: HashSet<String>,
    /// Token id -> replacement text (typed rewrites: `d + td` -> `__py_dt_add(d, td)`).
    ops: HashMap<u32, String>,
}

#[derive(Clone, Debug)]
struct OTok {
    text: String,
    sp: bool,
    /// The Python token this came from.
    id: Option<u32>,
    /// Exact Python position when `text` is the Python token's text.
    exact: Option<(u32, u32)>,
    /// Python position to report for this token.
    anchor: (u32, u32),
}

struct OLine {
    depth: usize,
    toks: Vec<OTok>,
    anchor: (u32, u32),
    def: Option<usize>,
    /// The declaration a plain assignment on this line writes.
    assigns: Option<String>,
    /// The declaration this line makes, and the literal text of its value (`[]`, `{}`, ...).
    declares: Option<(String, String)>,
}

#[derive(Clone, Debug)]
struct Seg {
    start: u32,
    end: u32,
    id: Option<u32>,
    exact: Option<(u32, u32)>,
    anchor: (u32, u32),
}

#[derive(Clone, Debug, Default)]
struct LineInfo {
    anchor: (u32, u32),
    segs: Vec<Seg>,
    def: Option<usize>,
    assigns: Option<String>,
    declares: Option<(String, String)>,
}

/// A lowered program: the Yukon text and the way back to the Python source.
#[derive(Clone, Debug)]
pub struct Lowering {
    /// The Yukon source the checker, VM and JIT run.
    pub text: String,
    file: String,
    lines: Vec<LineInfo>,
    /// Raw Python source shared with `Lowering` (sliced lazily only when formatting diagnostics).
    src: std::sync::Arc<str>,
    def_params: HashMap<usize, Vec<String>>,
    /// The import aliases in force at the end (`alias -> module`), sorted.
    pub aliases: Vec<(String, String)>,
    /// The `from m import name` bindings in force at the end (`name -> m.name`), sorted.
    pub imported: Vec<(String, String)>,
    /// The Python classes in force at the end (earlier turns' and this program's).
    pub classes: Vec<PyClass>,
    /// The program uses `datetime` dates or `timedelta` (the typed repair rounds rewrite date
    /// arithmetic and attributes).
    dates: bool,
}

impl Lowering {
    /// The Python (line, col) of a position in the lowered text (both 1-based).
    pub fn python_pos(&self, line: usize, col: usize) -> (usize, usize) {
        let Some(info) = line.checked_sub(1).and_then(|l| self.lines.get(l)) else {
            let nlines = self.src.lines().count().max(1);
            return (line.min(nlines), col);
        };
        let col = col as u32;
        let hit = info.segs.iter().find(|s| s.start <= col && col < s.end).or_else(|| info.segs.iter().rev().find(|s| s.end <= col && s.end > s.start).filter(|s| s.end == col));
        let p = match hit {
            Some(s) => match s.exact {
                Some((l, c)) => (l, c + (col - s.start.min(col))),
                None => s.anchor,
            },
            None => info.segs.first().map(|s| s.exact.unwrap_or(s.anchor)).unwrap_or(info.anchor),
        };
        (p.0 as usize, p.1.max(1) as usize)
    }
    /// The end of a span (exclusive column).
    fn python_end(&self, line: usize, col: usize) -> (usize, usize) {
        if let Some(info) = line.checked_sub(1).and_then(|l| self.lines.get(l)) {
            let c = col as u32;
            if let Some(s) = info.segs.iter().find(|s| s.start < c && c <= s.end) {
                if let Some((l, sc)) = s.exact {
                    return (l as usize, (sc + (c - s.start)) as usize);
                }
            }
        }
        let (l, c) = self.python_pos(line, col.saturating_sub(1).max(1));
        (l, c + 1)
    }
    /// The token ids covered by a lowered span on one line.
    fn ids_of(&self, line: usize, col: usize, end_col: usize) -> Option<(u32, u32)> {
        let info = self.lines.get(line.checked_sub(1)?)?;
        let first = info.segs.iter().find(|s| s.start as usize == col)?.id?;
        let last = info.segs.iter().find(|s| s.end as usize == end_col)?.id?;
        Some((first, last))
    }
    /// Map a span of the lowered text (after `line_offset` prelude lines) to Python.
    pub fn python_span(&self, at: &Span, line_offset: usize) -> Option<Span> {
        if at.line <= line_offset {
            return None;
        }
        let (l, c) = self.python_pos(at.line - line_offset, at.col);
        let (el, ec) = if at.end_line >= at.line && at.end_line > line_offset {
            self.python_end(at.end_line - line_offset, at.end_col)
        } else {
            (l, c + 1)
        };
        let (el, ec) = if (el, ec) <= (l, c) { (l, c + 1) } else { (el, ec) };
        Some(Span::new(&self.file, l, c, el, ec))
    }
    /// Translate lowered-text diagnostics into Python ones (positions, source lines); drops
    /// Yukon-only advice (canonical-spelling warnings, machine fixes for the Yukon text).
    pub fn python_diags(&self, diags: &[Diag], line_offset: usize) -> Vec<Diag> {
        let mut out = Vec::new();
        for d in diags {
            if !self.keep(d) {
                continue;
            }
            out.push(self.python_diag(d, line_offset));
        }
        out
    }
    fn keep(&self, d: &Diag) -> bool {
        let code = d.code.as_str();
        if code == "W504" || code == "W500" || code == "W518" || ("W510"..="W522").contains(&code) {
            return false;
        }
        !(d.msg.contains("__py_") || d.msg.contains("__sandbox_result"))
    }
    /// One diagnostic in Python terms.
    pub fn python_diag(&self, d: &Diag, line_offset: usize) -> Diag {
        let mut d = d.clone();
        d.fixes.clear();
        if let Some(sym) = d.sym.as_mut() {
            if let Some(name) = sym.strip_prefix("fn ") {
                *sym = format!("def {name}");
            }
        }
        if let Some(at) = &d.at {
            if let Some(p) = self.python_span(at, line_offset) {
                d.src = self.src.lines().nth(p.line.saturating_sub(1)).map(|s| s.trim_end().to_string());
                d.at = Some(p);
            }
        }
        for r in &mut d.related {
            if let Some(p) = self.python_span(&r.at, line_offset) {
                r.at = p;
            }
        }
        for f in &mut d.stack {
            if let Some(p) = self.python_span(&f.at, line_offset) {
                f.at = p;
            }
        }
        d
    }
}

impl Overrides {
    /// Learn from one checker round. Returns whether anything new was learned.
    fn learn(&mut self, diags: &[Diag], low: &Lowering, offset: usize) -> bool {
        let mut changed = false;
        let local = |at: &Span| -> Option<(usize, usize, usize)> {
            (at.line > offset && at.line == at.end_line).then(|| (at.line - offset, at.col, at.end_col))
        };
        let optional: HashSet<(usize, usize, usize)> =
            diags.iter().filter(|d| d.code == "T301").filter_map(|d| d.at.as_ref().and_then(local)).collect();
        for d in diags.iter().filter(|d| d.is_error()) {
            let Some(at) = d.at.as_ref() else { continue };
            match d.code.as_str() {
                "T308" => {
                    let Some(pos) = local(at) else { continue };
                    let Some(ids) = low.ids_of(pos.0, pos.1, pos.2) else { continue };
                    if self.wraps.contains_key(&ids) {
                        continue;
                    }
                    let found = d.found.clone().unwrap_or_default();
                    let text = low.text.lines().nth(pos.0 - 1).map(|l| l.chars().skip(pos.1 - 1).take(pos.2 - pos.1).collect::<String>()).unwrap_or_default();
                    let simple = text.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.');
                    let sized = found.starts_with("list") || found.starts_with("dict") || found.starts_with("set") || found.starts_with("tuple") || found == "str";
                    let (pre, post) = if sized {
                        ("(len(".to_string(), ") > 0)".to_string())
                    } else if found == "int" || found == "float" {
                        ("(".into(), " != 0)".into())
                    } else if found == "None" {
                        ("(".into(), " is not None)".into())
                    } else {
                        ("bool(".into(), ")".into())
                    };
                    let (pre, post) = if optional.contains(&pos) && simple {
                        (format!("({text} is not None and {pre}"), format!("{post})"))
                    } else if optional.contains(&pos) {
                        ("bool(".into(), ")".into())
                    } else {
                        (pre, post)
                    };
                    self.wraps.insert(ids, (pre, post));
                    changed = true;
                }
                "T301" => {
                    // `if m:` where `m: bool | None` (no T308 because the inner type is bool).
                    let Some(pos) = local(at) else { continue };
                    let condition = diags.iter().any(|x| x.code == "T308" && x.at.as_ref().and_then(local) == Some(pos));
                    let _ = condition;
                }
                "T300" => {
                    let Some(pos) = local(at) else { continue };
                    let Some(info) = low.lines.get(pos.0 - 1) else { continue };
                    let Some(key) = info.assigns.clone() else { continue };
                    let (Some(exp), Some(found)) = (d.expected.clone(), d.found.clone()) else {
                        // "expected int, found float" in the message.
                        continue;
                    };
                    if self.decls.contains_key(&key) {
                        continue;
                    }
                    let hoisted = key.starts_with("hoist:");
                    let optional = |t: &str| if t.split('|').any(|p| p.trim() == "None") { t.to_string() } else { format!("{t} | None") };
                    let entry = if exp == "None" {
                        if hoisted {
                            match zero(&found) {
                                Some(z) => (found.clone(), Some(z.to_string())),
                                None => (optional(&found), None),
                            }
                        } else {
                            (optional(&found), None)
                        }
                    } else if exp == "int" && found == "float" {
                        ("float".into(), None)
                    } else if found == "None" {
                        (optional(&exp), None)
                    } else {
                        continue;
                    };
                    self.decls.insert(key, entry);
                    changed = true;
                }
                "T307" => {
                    // `x = []` / `{}` / `set()` that is never filled: give it an element type.
                    let Some(pos) = local(at) else { continue };
                    let Some((key, literal)) = low.lines.get(pos.0 - 1).and_then(|i| i.declares.clone()) else { continue };
                    if self.decls.contains_key(&key) {
                        continue;
                    }
                    let ann = match literal.trim() {
                        "[]" => "list[Any]",
                        "{}" => "dict[Any, Any]",
                        "set()" => "set[Any]",
                        _ => continue,
                    };
                    self.decls.insert(key, (ann.into(), None));
                    changed = true;
                }
                "E107" => {
                    let Some(pos) = local(at) else { continue };
                    let Some(def) = low.lines.get(pos.0 - 1).and_then(|i| i.def) else { continue };
                    let Some(name) = d.msg.split('`').nth(1) else { continue };
                    if low.def_params.get(&def).is_some_and(|ps| ps.iter().any(|p| p == name)) && self.var_params.insert(format!("{def}:{name}")) {
                        changed = true;
                    }
                }
                _ => {}
            }
        }
        changed
    }
}

struct Emitter<'a> {
    p: &'a Program,
    o: &'a Overrides,
    out: Vec<OLine>,
    depth: usize,
    /// Visible declarations, innermost block last: name -> declaration key.
    scopes: Vec<HashMap<String, String>>,
    def: Option<usize>,
    /// Innermost first: (try counter, handler variable) of enclosing `except` blocks.
    handlers: Vec<String>,
    counter: usize,
    def_params: HashMap<usize, Vec<String>>,
}

fn synth(text: impl Into<String>, sp: bool, at: (u32, u32)) -> OTok {
    OTok { text: text.into(), sp, id: None, exact: None, anchor: at }
}

impl Program {
    fn emit(&self, o: &Overrides) -> Lowering {
        let module: HashMap<String, String> = self.known.iter().map(|n| (n.clone(), format!("known:{n}"))).collect();
        let mut e = Emitter { p: self, o, out: vec![], depth: 0, scopes: vec![module], def: None, handlers: vec![], counter: 0, def_params: HashMap::default() };
        if self.uses_try_any() {
            e.line(vec![synth("let __py_try__ = \"\"", false, (1, 1))], (1, 1));
            e.line(vec![synth("var __py_caught__ = (\"\", \"\", \"\", \"\")", false, (1, 1))], (1, 1));
        }
        if self.uses_dates() && !self.known_defs.contains("__py_td") && !self.bound.contains("timedelta") {
            for l in DATE_PRELUDE.lines() {
                e.line(vec![synth(l, false, (1, 1))], (1, 1));
            }
        }
        e.block(&self.body, false);
        e.finish()
    }
    /// The program uses `datetime` (dates are ISO `str`, `timedelta` is a record).
    fn uses_dates(&self) -> bool {
        self.aliases.values().any(|m| m.starts_with("datetime")) || self.imported.values().any(|q| q.starts_with("datetime."))
    }
    fn uses_try_any(&self) -> bool {
        fn any(b: &Body) -> bool {
            b.stmts.iter().any(|s| matches!(s.node, Node::Try { .. }) || bodies(s).iter().any(|(b, _)| any(b)) || matches!(&s.node, Node::Def { body, .. } if any(body)))
        }
        self.uses_try || any(&self.body)
    }
}

impl<'a> Emitter<'a> {
    fn line(&mut self, toks: Vec<OTok>, anchor: (u32, u32)) {
        self.out.push(OLine { depth: self.depth, toks, anchor, def: self.def, assigns: None, declares: None });
    }
    fn visible(&self, n: &str) -> Option<&String> {
        self.scopes.iter().rev().find_map(|s| s.get(n))
    }
    fn declare(&mut self, n: &str, key: String) {
        self.scopes.last_mut().unwrap().insert(n.to_string(), key);
    }
    fn push(&mut self) {
        self.depth += 1;
        self.scopes.push(HashMap::default());
    }
    fn pop(&mut self, at: (u32, u32)) {
        self.scopes.pop();
        self.depth -= 1;
        self.line(vec![synth("end", false, at)], at);
    }
    fn fresh(&mut self, what: &str) -> String {
        self.counter += 1;
        format!("__py_{what}{}", self.counter)
    }

    fn block(&mut self, b: &Body, _inner: bool) {
        for s in &b.stmts {
            if let Some(hs) = self.p.plans.hoist.get(&s.id) {
                for (n, guess) in hs {
                    if self.visible(n).is_some() {
                        continue;
                    }
                    let key = format!("hoist:{}:{}", s.id, n);
                    let at = (s.head.line, s.head.col);
                    let (ann, init) = match self.o.decls.get(&key) {
                        Some((ann, init)) => (Some(ann.clone()), init.clone().unwrap_or_else(|| "None".into())),
                        None => (None, guess.clone()),
                    };
                    let text = match ann {
                        Some(a) => format!("var {n}: {a} = {init}"),
                        None => format!("var {n} = {init}"),
                    };
                    self.line(vec![synth(text, false, at)], at);
                    let literal = init_literal(&self.o.decls, &key, guess);
                    self.out.last_mut().unwrap().declares = Some((key.clone(), literal));
                    self.declare(n, key);
                }
            }
            self.stmt(s);
        }
    }

    fn at(t: &Tok) -> (u32, u32) {
        (t.line, t.col)
    }

    fn stmt(&mut self, s: &Stmt) {
        let at = Self::at(&s.head);
        match &s.node {
            Node::Simple(toks) => self.simple(s, toks),
            Node::If { arms, otherwise } => {
                for (i, (kw, cond, body)) in arms.iter().enumerate() {
                    let mut t = vec![synth(if i == 0 { "if" } else { "elif" }, false, Self::at(kw))];
                    if i > 0 {
                        // `elif` closes the previous arm's scope.
                        self.scopes.pop();
                        self.depth -= 1;
                    }
                    self.expr(cond, &mut t, true);
                    self.line(t, Self::at(kw));
                    self.push();
                    self.block(body, true);
                }
                if let Some((kw, body)) = otherwise {
                    self.scopes.pop();
                    self.depth -= 1;
                    self.line(vec![synth("else", false, Self::at(kw))], Self::at(kw));
                    self.push();
                    self.block(body, true);
                }
                self.pop(at);
            }
            Node::While { cond, body } => {
                let mut t = vec![synth("while", false, at)];
                self.expr(cond, &mut t, true);
                self.line(t, at);
                self.push();
                self.block(body, true);
                self.pop(at);
            }
            Node::For { target, iter, body } => self.for_loop(s, target, iter, body),
            Node::Def { name, params, ret, body } => self.def(s, name, params, ret, body),
            Node::Try { body, handlers, orelse, finally } => self.try_block(s, body, handlers, orelse.as_ref(), finally.as_ref()),
            Node::With { body, .. } => self.block(body, false),
            Node::Record { name, fields } => {
                let mut t = vec![synth("type", false, at), self.tok(name, true)];
                t.push(synth("(", false, at));
                for (i, f) in fields.iter().enumerate() {
                    if i > 0 {
                        t.push(synth(",", false, at));
                    }
                    let mut ft = Vec::new();
                    self.expr(f, &mut ft, false);
                    if let Some(first) = ft.first_mut() {
                        first.sp = i > 0;
                    }
                    t.extend(ft);
                }
                t.push(synth(")", false, at));
                self.line(t, at);
            }
        }
    }

    fn tok(&self, t: &Tok, sp: bool) -> OTok {
        if let Some(r) = self.o.ops.get(&t.id) {
            let sp = sp && !r.starts_with([',', ')']) && !r.is_empty();
            return OTok { text: r.clone(), sp, id: Some(t.id), exact: None, anchor: (t.line, t.col) };
        }
        let text = if t.k == K::Str { double_quoted(&t.text).unwrap_or_else(|| t.text.clone()) } else { t.text.clone() };
        let sp = sp && !(t.k == K::Raw && t.text.starts_with(['.', ')', ',', ']', ':']));
        let exact = (!t.synth).then_some((t.line, t.col));
        OTok { text, sp, id: Some(t.id), exact, anchor: (t.line, t.col) }
    }
    /// `expr` with no space before its first token.
    fn expr_tight(&mut self, toks: &[Tok], out: &mut Vec<OTok>) {
        let start = out.len();
        self.expr(toks, out, false);
        if let Some(f) = out.get_mut(start) {
            f.sp = false;
        }
    }

    fn for_loop(&mut self, s: &Stmt, target: &[Tok], iter: &[Tok], body: &Body) {
        let at = Self::at(&s.head);
        let names = target_names(target).unwrap_or_default();
        let rename = names.iter().any(|n| self.visible(n).is_some() || assigned_in(body, n) || n == "_" && self.visible("_").is_some());
        let mut t = vec![synth("for", false, at)];
        let tmp = if rename { Some(self.fresh("t")) } else { None };
        match &tmp {
            Some(v) => t.push(synth(v.clone(), true, at)),
            None => {
                let mut tt = Vec::new();
                self.expr(target, &mut tt, false);
                t.extend(tt);
            }
        }
        t.push(synth("in", true, at));
        self.expr(iter, &mut t, false);
        self.line(t, at);
        self.push();
        if let Some(v) = tmp {
            let mut tt = Vec::new();
            self.expr(target, &mut tt, false);
            let single = names.len() == 1 && target.len() == 1;
            if single {
                self.bind_line(&names[0], vec![synth(v, true, at)], at, None);
            } else {
                // Unpack the tuple: each name is declared or assigned on its own.
                for (i, n) in target_elements(target).iter().enumerate() {
                    if let Some(n) = n {
                        self.bind_line(n, vec![synth(format!("{v}[{i}]"), true, at)], at, None);
                    }
                }
            }
        } else {
            for n in &names {
                self.declare(n, format!("for:{}:{}", s.id, n));
            }
        }
        self.block(body, true);
        self.pop(at);
    }

    /// `var n = value` when `n` is not visible, else `n = value`.
    fn bind_line(&mut self, n: &str, value: Vec<OTok>, at: (u32, u32), ann: Option<Vec<OTok>>) {
        let name = self.rename(n);
        match self.visible(n).cloned() {
            Some(key) => {
                let mut t = vec![synth(name, false, at), synth("=", true, at)];
                t.extend(value);
                self.line(t, at);
                self.out.last_mut().unwrap().assigns = Some(key);
            }
            None => {
                let key = format!("bind:{}:{}:{}", at.0, at.1, n);
                let mut t = vec![synth("var", false, at), synth(name, true, at)];
                match (self.o.decls.get(&key), ann) {
                    (Some((a, _)), _) => t.push(synth(format!(": {a}"), false, at)),
                    (None, Some(a)) => {
                        t.push(synth(":", false, at));
                        t.extend(a);
                    }
                    _ => {}
                }
                t.push(synth("=", true, at));
                let literal: String = value.iter().map(|o| o.text.as_str()).collect();
                t.extend(value);
                self.line(t, at);
                self.out.last_mut().unwrap().declares = Some((key.clone(), literal));
                self.declare(n, key);
            }
        }
    }

    fn rename(&self, n: &str) -> String {
        if YUKON_ONLY_KEYWORDS.contains(&n) && self.p.bound.contains(n) { format!("{n}_") } else { n.to_string() }
    }

    fn def(&mut self, s: &Stmt, name: &Tok, params: &[Tok], ret: &[Tok], body: &Body) {
        let at = Self::at(&s.head);
        let saved_scopes = std::mem::replace(&mut self.scopes, vec![HashMap::default()]);
        let saved_def = self.def.replace(s.id);
        let mut t = vec![synth("fn", false, at), synth(self.rename(&name.text), true, Self::at(name))];
        t.last_mut().unwrap().id = Some(name.id);
        t.push(synth("(", false, at));
        let var_params = self.p.var_params.get(&s.id).cloned().unwrap_or_default();
        let mut names = Vec::new();
        let mut i = 0;
        for p in split_top(params, ",").iter() {
            if p.is_empty() {
                continue;
            }
            if p[0].is("*") || p[0].is("**") || p[0].is("/") {
                // `*args`, `**kwargs`: not supported; the checker reports the call.
                continue;
            }
            i += 1;
            let i = i - 1;
            if i > 0 {
                t.push(synth(",", false, at));
            }
            let n = p[0].text.clone();
            let mutable = var_params.contains(&n) || self.o.var_params.contains(&format!("{}:{}", s.id, n));
            let mut pt = Vec::new();
            if mutable {
                pt.push(synth("var", i > 0, Self::at(&p[0])));
            }
            let mut rest = Vec::new();
            self.expr(p, &mut rest, false);
            if let Some(f) = rest.first_mut() {
                f.sp = mutable || i > 0;
            }
            pt.extend(rest);
            t.extend(pt);
            names.push(n.clone());
            self.declare(&n, format!("param:{}:{}", s.id, n));
        }
        t.push(synth(")", false, at));
        if !ret.is_empty() {
            t.push(synth("->", true, at));
            self.expr(ret, &mut t, false);
        }
        self.def_params.insert(s.id, names);
        self.line(t, at);
        self.depth += 1;
        self.scopes.push(HashMap::default());
        self.block(body, true);
        self.pop(at);
        self.scopes = saved_scopes;
        self.def = saved_def;
    }

    fn try_block(&mut self, s: &Stmt, body: &Body, handlers: &[Except], orelse: Option<&Body>, finally: Option<&Body>) {
        let at = Self::at(&s.head);
        if handlers.is_empty() {
            self.block(body, false);
            if let Some(b) = orelse {
                self.block(b, false);
            }
            if let Some(b) = finally {
                self.block(b, false);
            }
            return;
        }
        let mut filter: Vec<String> = Vec::new();
        for h in handlers {
            match exception_codes(&h.classes) {
                None => filter.push("*".into()),
                Some(cs) => filter.extend(cs),
            }
        }
        filter.dedup();
        let filter = if filter.iter().any(|f| f == "*") { "*".to_string() } else { filter.join(",") };
        self.line(vec![synth(format!("if __py_try__ != \"{filter}\""), false, at)], at);
        self.push();
        self.block(body, true);
        if let Some(b) = orelse {
            self.block(b, true);
        }
        self.scopes.pop();
        self.depth -= 1;
        let hat = Self::at(&handlers[0].head);
        self.line(vec![synth("else", false, hat)], hat);
        self.push();
        let e = self.fresh("e");
        self.line(vec![synth(format!("let {e} = __py_caught__"), false, hat)], hat);
        let n = handlers.len();
        for (i, h) in handlers.iter().enumerate() {
            let hat = Self::at(&h.head);
            if n > 1 {
                if i + 1 < n {
                    let cond = match exception_codes(&h.classes) {
                        None => "True".to_string(),
                        Some(cs) => cs
                            .iter()
                            .map(|c| match c.strip_prefix('=') {
                                Some(class) => format!("{e}[2] == \"{class}\""),
                                None if c.len() == 4 => format!("{e}[0] == \"{c}\""),
                                None => format!("{e}[0].startswith(\"{c}\")"),
                            })
                            .collect::<Vec<_>>()
                            .join(" or "),
                    };
                    if i > 0 {
                        self.scopes.pop();
                        self.depth -= 1;
                    }
                    self.line(vec![synth(format!("{} {cond}", if i == 0 { "if" } else { "elif" }), false, hat)], hat);
                    self.push();
                } else {
                    self.scopes.pop();
                    self.depth -= 1;
                    self.line(vec![synth("else", false, hat)], hat);
                    self.push();
                }
            }
            if let Some(name) = &h.name {
                let nat = Self::at(name);
                self.bind_line(&name.text, vec![synth(format!("{e}[1]"), true, nat)], nat, None);
            }
            self.handlers.push(e.clone());
            self.block(&h.body, true);
            self.handlers.pop();
            if n > 1 && i + 1 == n {
                self.pop(hat);
            }
        }
        self.pop(at);
        if let Some(b) = finally {
            self.block(b, false);
        }
    }

    fn simple(&mut self, s: &Stmt, toks: &[Tok]) {
        let at = Self::at(&s.head);
        let w = toks[0].name().unwrap_or("");
        // Docstrings and bare string statements. An f-string runs code, and can be the result.
        let formats = |t: &Tok| t.text.split(['"', '\'']).next().is_some_and(|p| p.contains(['f', 'F']));
        if toks.iter().all(|t| t.k == K::Str && !formats(t)) {
            return; // a docstring (Yukon blocks may be empty)
        }
        match w {
            "pass" if toks.len() == 1 => return,
            "raise" => return self.raise(toks, at),
            "import" | "from" => return,
            "del" | "return" | "assert" | "break" | "continue" => {
                let mut t = Vec::new();
                self.expr(toks, &mut t, false);
                if let Some(f) = t.first_mut() {
                    f.sp = false;
                }
                return self.line(t, at);
            }
            _ => {}
        }
        match classify_stmt(s, toks) {
            Simple::Assign { targets, ann, value } => {
                let mut v = Vec::new();
                self.expr(value, &mut v, false);
                let ann = ann.as_ref().map(|a| {
                    let mut t = Vec::new();
                    self.expr(a, &mut t, false);
                    t
                });
                let first = &targets[0];
                self.assign(first, v, at, ann);
                // `a = b = value`: later targets copy the first.
                for t in &targets[1..] {
                    let mut src = Vec::new();
                    self.expr(first, &mut src, false);
                    if let Some(f) = src.first_mut() {
                        f.sp = true;
                    }
                    self.assign(t, src, at, None);
                }
            }
            Simple::AugAssign { target, op, value } => {
                let mut t = Vec::new();
                self.expr(target, &mut t, false);
                if let Some(f) = t.first_mut() {
                    f.sp = false;
                }
                t.push(self.tok(op, true));
                self.expr(value, &mut t, false);
                let key = target.first().filter(|_| target.len() == 1).and_then(|n| self.visible(&n.text).cloned());
                self.line(t, at);
                self.out.last_mut().unwrap().assigns = key;
            }
            Simple::Declare { target, ann } => {
                if self.visible(&target.text).is_some() {
                    return;
                }
                let text: String = ann.iter().map(|t| t.text.as_str()).collect();
                let Some(z) = zero(&text) else {
                    let mut t = Vec::new();
                    self.expr(ann, &mut t, false);
                    return self.bind_line(&target.text, vec![synth("None", true, at)], at, Some(prepend_none(t)));
                };
                let mut t = Vec::new();
                self.expr(ann, &mut t, false);
                self.bind_line(&target.text, vec![synth(z, true, at)], at, Some(t));
            }
            Simple::Other => {
                let mut t = Vec::new();
                self.expr(toks, &mut t, false);
                if let Some(f) = t.first_mut() {
                    f.sp = false;
                }
                self.line(t, at);
            }
        }
    }

    fn assign(&mut self, target: &[Tok], value: Vec<OTok>, at: (u32, u32), ann: Option<Vec<OTok>>) {
        if let Some((before, star, after)) = target_star_elements(target) {
            let tmp = self.fresh("u");
            let mut t = vec![
                synth("let", false, at),
                synth(tmp.clone(), true, at),
                synth("=", true, at),
                synth("list(", true, at),
            ];
            let mut v = value;
            if let Some(f) = v.first_mut() {
                f.sp = false;
            }
            t.extend(v);
            t.push(synth(")", false, at));
            self.line(t, at);
            let b_len = before.len();
            let a_len = after.len();
            for (i, n) in before.iter().enumerate() {
                if n != "_" {
                    self.bind_line(n, vec![synth(format!("{tmp}[{i}]"), true, at)], at, None);
                }
            }
            if star != "_" {
                let slice = if a_len == 0 {
                    format!("{tmp}[{b_len}:]")
                } else {
                    format!("{tmp}[{b_len}:len({tmp}) - {a_len}]")
                };
                self.bind_line(&star, vec![synth(slice, true, at)], at, None);
            }
            for (j, n) in after.iter().enumerate() {
                if n != "_" {
                    let back = a_len - j;
                    self.bind_line(n, vec![synth(format!("{tmp}[len({tmp}) - {back}]"), true, at)], at, None);
                }
            }
            return;
        }
        match target_names(target) {
            Some(names) if names.len() == 1 && (target.len() == 1 || (target.len() == 3 && target[0].is("("))) => {
                self.bind_line(&names[0], value, at, ann);
            }
            Some(names) => {
                let visible: Vec<bool> = names.iter().map(|n| self.visible(n).is_some()).collect();
                let elements = target_elements(target);
                let flat = elements.iter().all(Option::is_some) && elements.len() == names.len();
                if visible.iter().all(|v| *v) || !flat && visible.iter().all(|v| !*v) {
                    let mut t = Vec::new();
                    if !visible[0] {
                        t.push(synth("var", false, at));
                    }
                    let mut tt = Vec::new();
                    self.expr(target, &mut tt, false);
                    if let Some(f) = tt.first_mut() {
                        f.sp = !visible[0];
                    }
                    t.extend(tt);
                    t.push(synth("=", true, at));
                    t.extend(value);
                    self.line(t, at);
                    if !visible[0] {
                        for n in &names {
                            self.declare(n, format!("bind:{}:{}:{}", at.0, at.1, n));
                        }
                    }
                } else if visible.iter().all(|v| !*v) {
                    let mut t = vec![synth("var", false, at)];
                    let mut tt = Vec::new();
                    self.expr(target, &mut tt, false);
                    if let Some(f) = tt.first_mut() {
                        f.sp = true;
                    }
                    t.extend(tt);
                    t.push(synth("=", true, at));
                    t.extend(value);
                    self.line(t, at);
                    for n in &names {
                        self.declare(n, format!("bind:{}:{}:{}", at.0, at.1, n));
                    }
                } else {
                    // Some names exist, some are new: unpack through a temporary.
                    let tmp = self.fresh("u");
                    let mut t = vec![synth("let", false, at), synth(tmp.clone(), true, at), synth("=", true, at)];
                    t.extend(value);
                    self.line(t, at);
                    for (i, n) in elements.iter().enumerate() {
                        if let Some(n) = n {
                            self.bind_line(n, vec![synth(format!("{tmp}[{i}]"), true, at)], at, None);
                        }
                    }
                }
            }
            None => {
                let mut t = Vec::new();
                self.expr(target, &mut t, false);
                if let Some(f) = t.first_mut() {
                    f.sp = false;
                }
                t.push(synth("=", true, at));
                t.extend(value);
                self.line(t, at);
            }
        }
    }

    fn raise(&mut self, toks: &[Tok], at: (u32, u32)) {
        let toks = match toks.iter().position(|t| t.is("from") && t.k == K::Name) {
            Some(k) => &toks[..k],
            None => toks,
        };
        let mut t = vec![synth("fail(", false, at)];
        if toks.len() == 1 {
            let msg = self.handlers.last().map(|e| format!("{e}[3]")).unwrap_or_else(|| "\"RuntimeError: re-raised\"".into());
            t.push(synth(msg, false, at));
        } else if toks[1].k == K::Name && toks.len() == 2 {
            t.push(synth(format!("\"{}: \"", toks[1].text), false, at));
        } else if toks[1].k == K::Name && toks.get(2).is_some_and(|t| t.is("(")) && matching(toks, 2) == Some(toks.len() - 1) {
            let args = split_top(&toks[3..toks.len() - 1], ",");
            let class = toks[1].text.clone();
            t.push(synth(format!("\"{class}: \" + str("), false, at));
            match args.first().filter(|a| !a.is_empty()) {
                Some(a) => self.expr_tight(a, &mut t),
                None => t.push(synth("\"\"", false, at)),
            }
            t.push(synth(")", false, at));
        } else {
            t.push(synth("str(", false, at));
            self.expr_tight(&toks[1..], &mut t);
            t.push(synth(")", false, at));
        }
        t.push(synth(")", false, at));
        self.line(t, at);
    }

    /// Lower an expression's tokens onto `out` (Python spellings become Yukon builtins).
    fn expr(&mut self, toks: &[Tok], out: &mut Vec<OTok>, _cond: bool) {
        let mut i = 0;
        let mut skip: HashSet<u32> = HashSet::default();
        let has_wraps = !self.o.wraps.is_empty();
        let n = toks.len();
        while i < n {
            let t = &toks[i];
            if !skip.is_empty() && skip.contains(&t.id) {
                i += 1;
                continue;
            }
            let sp = i == 0 || !toks[i - 1].adjacent(t);
            let start = out.len();
            // Outer wraps first (they end later).
            if has_wraps {
                let mut pres: Vec<(u32, &String)> = self.o.wraps.iter().filter(|((a, _), _)| *a == t.id).map(|((_, b), (pre, _))| (*b, pre)).collect();
                pres.sort_by(|x, y| y.0.cmp(&x.0));
                for (_, pre) in pres {
                    if !pre.is_empty() {
                        out.push(synth(pre.clone(), sp, (t.line, t.col)));
                    }
                }
            }
            let wrapped = out.len() > start;
            let prev_dot = i > 0 && toks[i - 1].is(".");
            let consumed = if t.k == K::Name && !prev_dot { self.rewrite(toks, i, out, sp && !wrapped, &mut skip) } else { None };
            let last = match consumed {
                Some(next) => {
                    let last = next - 1;
                    i = next;
                    last
                }
                None => {
                    // `.group()` / `.group(0)` on a `re` match: the match is already its text.
                    if t.is(".") && toks.get(i + 1).is_some_and(|u| u.is("group")) && toks.get(i + 2).is_some_and(|u| u.is("(")) {
                        let close = if toks.get(i + 3).is_some_and(|u| u.is(")")) {
                            Some(i + 3)
                        } else if toks.get(i + 3).is_some_and(|u| u.is("0")) && toks.get(i + 4).is_some_and(|u| u.is(")")) {
                            Some(i + 4)
                        } else {
                            None
                        };
                        if let Some(c) = close {
                            i = c + 1;
                            continue;
                        }
                    }
                    // `.reshape(2, 3)` / `.reshape(6)` take a shape tuple in Yukon.
                    if t.is(".") && toks.get(i + 1).is_some_and(|u| u.is("reshape")) && toks.get(i + 2).is_some_and(|u| u.is("(")) {
                        if let Some(c) = matching(toks, i + 2) {
                            let args = split_top(&toks[i + 3..c], ",");
                            let literal_int = args.len() == 1 && args[0].iter().all(|u| u.k == K::Num || u.is("-"));
                            if args.len() > 1 || literal_int {
                                out.push(self.tok(t, false));
                                out.push(self.tok(&toks[i + 1], false));
                                out.push(synth("((", false, (t.line, t.col)));
                                self.expr_tight(&toks[i + 3..c], out);
                                out.push(synth(if literal_int { ",))" } else { "))" }, false, (t.line, t.col)));
                                i = c + 1;
                                continue;
                            }
                        }
                    }
                    // `isinstance(x, (int, float))` -> `(isinstance(x, int) or isinstance(x, float))`
                    if t.k == K::Name
                        && !prev_dot
                        && t.text == "isinstance"
                        && !self.p.bound.contains("isinstance")
                        && toks.get(i + 1).is_some_and(|u| u.is("("))
                    {
                        if let Some(c) = matching(toks, i + 1) {
                            let args = split_top_slices(&toks[i + 2..c], ",");
                            if args.len() == 2
                                && args[1].len() >= 3
                                && args[1][0].is("(")
                                && matching(args[1], 0) == Some(args[1].len() - 1)
                            {
                                let tys: Vec<&[Tok]> = split_top_slices(&args[1][1..args[1].len() - 1], ",")
                                    .into_iter()
                                    .filter(|p| !p.is_empty())
                                    .collect();
                                if !tys.is_empty() {
                                    let at = (t.line, t.col);
                                    let simple_arg = args[0].len() == 1 && args[0][0].k == K::Name;
                                    if simple_arg {
                                        out.push(synth("(", sp && !wrapped, at));
                                        for (k, ty_toks) in tys.iter().enumerate() {
                                            if k > 0 {
                                                out.push(synth("or", true, at));
                                            }
                                            out.push(synth("isinstance(", k > 0, at));
                                            self.expr_tight(args[0], out);
                                            out.push(synth(",", false, at));
                                            self.expr(ty_toks, out, false);
                                            out.push(synth(")", false, at));
                                        }
                                        out.push(synth(")", false, at));
                                    } else {
                                        let tmp = self.fresh("inst");
                                        out.push(synth(format!("((lambda {tmp}: "), sp && !wrapped, at));
                                        for (k, ty_toks) in tys.iter().enumerate() {
                                            if k > 0 {
                                                out.push(synth(" or ", false, at));
                                            }
                                            out.push(synth(format!("isinstance({tmp}, "), false, at));
                                            self.expr_tight(ty_toks, out);
                                            out.push(synth(")", false, at));
                                        }
                                        out.push(synth(")(", false, at));
                                        self.expr_tight(args[0], out);
                                        out.push(synth("))", false, at));
                                    }
                                    i = c + 1;
                                    continue;
                                }
                            }
                        }
                    }
                    if t.k == K::Name && !prev_dot && toks.get(i + 1).is_some_and(|u| u.is("[")) {
                        if t.text == "Optional" && !self.p.bound.contains("Optional") {
                            if let Some(end) = matching(toks, i + 1).filter(|end| *end > i + 2) {
                                let at = (t.line, t.col);
                                let before_len = out.len();
                                self.expr(&toks[i + 2..end], out, false);
                                if let Some(first) = out.get_mut(before_len) {
                                    first.sp = sp && !wrapped;
                                }
                                out.push(synth("| None", true, at));
                                i = end + 1;
                                continue;
                            }
                        }
                        if t.text == "Callable" && !self.p.bound.contains("Callable") {
                            if let Some(end) = matching(toks, i + 1) {
                                if toks.get(i + 2).is_some_and(|u| u.is("[")) {
                                    if let Some(params_end) = matching(toks, i + 2) {
                                        if params_end + 2 < end {
                                            let at = (t.line, t.col);
                                            out.push(synth("fn(", sp && !wrapped, at));
                                            if params_end > i + 3 {
                                                self.expr_tight(&toks[i + 3..params_end], out);
                                            }
                                            out.push(synth(") ->", false, at));
                                            self.expr(&toks[params_end + 2..end], out, false);
                                            i = end + 1;
                                            continue;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    let mut o = self.tok(t, sp && !wrapped);
                    if t.k == K::Name && !prev_dot && YUKON_ONLY_KEYWORDS.contains(&t.text.as_str()) && self.p.bound.contains(&t.text) && !is_kwarg(toks, i) {
                        o.text.push('_');
                        o.exact = None;
                    }
                    if t.k == K::Name && !prev_dot && toks.get(i + 1).is_some_and(|u| u.is("[")) {
                        if let Some(l) = typing_alias(&t.text) {
                            o.text = l.into();
                            o.exact = None;
                        }
                    }
                    if t.k == K::Name && t.text == "Any" && !prev_dot && !self.p.bound.contains("Any") {
                        o.exact = Some((t.line, t.col));
                    }
                    out.push(o);
                    i += 1;
                    i - 1
                }
            };
            if has_wraps {
                let last_id = toks[last].id;
                // Inner wraps first (they start later).
                let mut posts: Vec<(u32, &String)> = self.o.wraps.iter().filter(|((_, b), _)| *b == last_id).map(|((a, _), (_, post))| (*a, post)).collect();
                posts.sort_by(|x, y| y.0.cmp(&x.0));
                for (_, post) in posts {
                    if !post.is_empty() && (start..out.len()).any(|k| out[k].id.is_some()) {
                        out.push(synth(post.clone(), false, (toks[last].end_line, toks[last].end_col)));
                    }
                }
            }
        }
    }

    /// Rewrite a name at `toks[i]` (module members, imported names, `tools.x(...)`).
    /// Returns the index after the consumed tokens, or None when the name stays as written.
    fn rewrite(&mut self, toks: &[Tok], i: usize, out: &mut Vec<OTok>, sp: bool, skip: &mut HashSet<u32>) -> Option<usize> {
        let t = &toks[i];
        let at = (t.line, t.col);
        let shadowed = |n: &str| self.p.bound.contains(n);
        let dot_member = toks.get(i + 1).is_some_and(|u| u.is(".")) && toks.get(i + 2).is_some_and(|u| u.k == K::Name);
        // tools.name(args) -> tool_call("name", args)
        if t.text == "tools" && dot_member && !shadowed("tools") && toks.get(i + 3).is_some_and(|u| u.is("(")) {
            let name = &toks[i + 2].text;
            let mut o = synth(format!("tool_call(\"{name}\""), sp, at);
            o.id = Some(t.id);
            out.push(o);
            // Keyword-only calls pass one JSON object, like MCP tool arguments:
            // tools.get_weather(city="Paris") -> tool_call("get_weather", {"city": "Paris"})
            if let Some(close) = matching(toks, i + 3) {
                let args = split_top(&toks[i + 4..close], ",");
                let args: Vec<&Toks> = args.iter().filter(|a| !a.is_empty()).collect();
                if !args.is_empty() && args.iter().all(|a| a.len() >= 3 && a[0].k == K::Name && a[1].is("=")) {
                    out.push(synth(", {", false, at));
                    for (k, a) in args.iter().enumerate() {
                        out.push(synth(format!("{}\"{}\": ", if k > 0 { ", " } else { "" }, a[0].text), false, at));
                        self.expr_tight(&a[2..], out);
                    }
                    out.push(synth("})", false, at));
                    return Some(close + 1);
                }
            }
            let empty = toks.get(i + 4).is_some_and(|u| u.is(")"));
            if !empty {
                out.push(synth(",", false, at));
            }
            return Some(i + 4);
        }
        let (module_name, member, next) = if let Some(module) = self.p.aliases.get(&t.text).filter(|_| !shadowed(&t.text) || self.p.aliases.get(&t.text).is_some_and(|m| m == &t.text)) {
            if !dot_member {
                // `from datetime import date`: `date(2024, 1, 15)`.
                if module == "datetime.date" && toks.get(i + 1).is_some_and(|u| u.is("(")) {
                    let mut o = synth("datetime.date", sp, at);
                    o.id = Some(t.id);
                    out.push(o);
                    return Some(i + 1);
                }
                return None;
            }
            let module = module.clone();
            let mut member = toks[i + 2].text.clone();
            let mut next = i + 3;
            let mut module_name = module.clone();
            // np.random.randn, os.path.join, datetime.datetime.now, datetime.date.today
            if toks.get(next).is_some_and(|u| u.is(".")) && toks.get(next + 1).is_some_and(|u| u.k == K::Name) {
                let sub = format!("{module}.{member}");
                if matches!(sub.as_str(), "numpy.random" | "numpy.linalg" | "os.path" | "datetime.datetime" | "datetime.date") {
                    module_name = if sub == "datetime.datetime" { "datetime".into() } else { sub };
                    member = toks[next + 1].text.clone();
                    next += 2;
                }
            }
            (module_name, member, next)
        } else if let Some(q) = self.p.imported.get(&t.text).filter(|_| !shadowed(&t.text)) {
            let (m, member) = q.rsplit_once('.').unwrap_or(("", q));
            (m.to_string(), member.to_string(), i + 1)
        } else {
            return None;
        };
        self.member_use(toks, t, &module_name, &member, next, out, sp, skip)
    }

    /// Fuse `np.arange(<int_lits>).astype(<dtype>)` into `arange(<int_lits>, dtype=<dtype>)`.
    /// Only triggers when every `arange` argument is an exact-precision integer literal and no
    /// keyword arguments are present, so the resulting tensor is bit-for-bit identical.
    fn try_fuse_arange_astype(
        &mut self,
        toks: &[Tok],
        open: usize,
        at: (u32, u32),
        sp: bool,
        id: u32,
        out: &mut Vec<OTok>,
    ) -> Option<usize> {
        let close = matching(toks, open)?;
        if !toks.get(close + 1).is_some_and(|u| u.is("."))
            || !toks.get(close + 2).is_some_and(|u| u.k == K::Name && u.text == "astype")
            || !toks.get(close + 3).is_some_and(|u| u.is("("))
        {
            return None;
        }
        let ast_close = matching(toks, close + 3)?;
        let dtype_toks = &toks[close + 4..ast_close];
        let dtype = match dtype_toks {
            [alias, dot, name]
                if alias.k == K::Name
                    && dot.is(".")
                    && name.k == K::Name
                    && self.p.aliases.get(&alias.text).is_some_and(|m| m == "numpy") =>
            {
                match name.text.as_str() {
                    "float64" => "f64",
                    "float32" => "f32",
                    "int64" => "i64",
                    "int32" => "i32",
                    _ => return None,
                }
            }
            [name] if name.k == K::Name => match self.p.imported.get(&name.text).map(String::as_str) {
                Some("numpy.float64") => "f64",
                Some("numpy.float32") => "f32",
                Some("numpy.int64") => "i64",
                Some("numpy.int32") => "i32",
                _ => return None,
            },
            [lit] if lit.k == K::Str => match lit.text.trim_matches(|c| c == '"' || c == '\'') {
                "float64" | "f64" => "f64",
                "float32" | "f32" => "f32",
                "int64" | "i64" => "i64",
                "int32" | "i32" => "i32",
                _ => return None,
            },
            _ => return None,
        };
        let mut args = split_top_slices(&toks[open + 1..close], ",");
        if args.last().is_some_and(|a| a.is_empty()) {
            args.pop();
        }
        if args.is_empty() || args.len() > 3 {
            return None;
        }
        let max_exact: i64 = match dtype {
            "f64" => 1i64 << 53,
            "f32" => 1i64 << 24,
            "i32" => i32::MAX as i64,
            _ => i64::MAX / 2,
        };
        for arg in &args {
            let (neg, num_tok) = match arg {
                [n] => (false, n),
                [minus, n] if minus.is("-") => (true, n),
                _ => return None,
            };
            if num_tok.k != K::Num || !num_tok.text.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let val = num_tok.text.parse::<i64>().ok()?;
            let signed = if neg { val.checked_neg()? } else { val };
            if signed.abs() > max_exact {
                return None;
            }
        }
        let mut o = synth("arange(", sp, at);
        o.id = Some(id);
        out.push(o);
        for (k, arg) in args.iter().enumerate() {
            if k > 0 {
                out.push(synth(",", false, at));
            }
            self.expr_tight(arg, out);
        }
        out.push(synth(format!(", dtype={dtype})"), false, at));
        Some(ast_close + 1)
    }

    /// Lower `module.member` (or an imported name) whose tokens end before `next`.
    #[allow(clippy::too_many_arguments)]
    fn member_use(&mut self, toks: &[Tok], t: &Tok, module_name: &str, member: &str, next: usize, out: &mut Vec<OTok>, sp: bool, skip: &mut HashSet<u32>) -> Option<usize> {
        let at = (t.line, t.col);
        let call = toks.get(next).is_some_and(|u| u.is("("));
        let mapped = map_member(module_name, member);
        let mut o = synth("", sp, at);
        o.id = Some(t.id);
        match mapped {
            Member::Name(text) => {
                // Fuse `np.arange(<int_lits>).astype(<dtype>)` -> `arange(<int_lits>, dtype=<dtype>)`
                // to skip allocating and converting an intermediate i64 tensor.
                if call && module_name == "numpy" && member == "arange" {
                    if let Some(after) = self.try_fuse_arange_astype(toks, next, at, sp, t.id, out) {
                        return Some(after);
                    }
                }
                o.text = text;
                out.push(o);
                // np.zeros((3, 4)) -> zeros(3, 4)
                if call && module_name.starts_with("numpy") && SHAPE_FNS.contains(&member) {
                    if let Some(close) = matching(toks, next) {
                        if toks.get(next + 1).is_some_and(|u| u.is("(")) {
                            if let Some(inner) = matching(toks, next + 1) {
                                if inner + 1 == close || toks.get(inner + 1).is_some_and(|u| u.is(",")) {
                                    skip.insert(toks[next + 1].id);
                                    skip.insert(toks[inner].id);
                                }
                            }
                        }
                    }
                }
                Some(next)
            }
            Member::MatMul if call => {
                let close = matching(toks, next)?;
                let args = split_top(&toks[next + 1..close], ",");
                if args.len() != 2 {
                    return None;
                }
                o.text = "((".into();
                out.push(o);
                self.expr_tight(&args[0], out);
                out.push(synth(") @ (", false, at));
                self.expr_tight(&args[1], out);
                out.push(synth("))", false, at));
                Some(close + 1)
            }
            Member::Reshape if call => {
                let close = matching(toks, next)?;
                let args = split_top(&toks[next + 1..close], ",");
                if args.len() < 2 {
                    return None;
                }
                o.text = "(".into();
                out.push(o);
                self.expr_tight(&args[0], out);
                out.push(synth(").reshape((", false, at));
                let shape = &toks[next + 1 + args[0].len() + 1..close];
                let shape: Vec<Tok> = if shape.first().is_some_and(|u| u.is("(")) && matching(shape, 0) == Some(shape.len() - 1) { shape[1..shape.len() - 1].to_vec() } else { shape.to_vec() };
                self.expr_tight(&shape, out);
                let literal = shape.iter().all(|u| u.k == K::Num || u.is("-"));
                out.push(synth(if literal && !has_top(&shape, ",") { ",))" } else { "))" }, false, at));
                Some(close + 1)
            }
            // np.var(a, ...) -> (a).var(...); heapq.heappush(h, x) -> h.heappush(x), which
            // changes `h` in place as Python does (a non-place argument is a temporary).
            Member::Method(m) | Member::InPlace(m) if call => {
                let close = matching(toks, next)?;
                let args = split_top(&toks[next + 1..close], ",");
                if args.first().is_none_or(|a| a.is_empty()) {
                    return None;
                }
                let place = matches!(mapped, Member::InPlace(_)) && is_place(&args[0]);
                o.text = if place { String::new() } else { "(".into() };
                out.push(o);
                self.expr_tight(&args[0], out);
                out.push(synth(format!("{}.{m}(", if place { "" } else { ")" }), false, at));
                let rest: Vec<Tok> = toks[next + 1 + args[0].len()..close].iter().skip(1).cloned().collect();
                if !rest.is_empty() {
                    self.expr_tight(&rest, out);
                }
                out.push(synth(")", false, at));
                Some(close + 1)
            }
            // operator.itemgetter(k) -> (lambda __py_g: __py_g[k]); several keys give a tuple.
            Member::ItemGetter | Member::AttrGetter if call => {
                let close = matching(toks, next)?;
                let args: Vec<Toks> = split_top(&toks[next + 1..close], ",").into_iter().filter(|a| !a.is_empty()).collect();
                if args.is_empty() {
                    return None;
                }
                o.text = "(lambda __py_g: ".into();
                out.push(o);
                if args.len() > 1 {
                    out.push(synth("(", false, at));
                }
                for (k, a) in args.iter().enumerate() {
                    if k > 0 {
                        out.push(synth(",", false, at));
                    }
                    if matches!(mapped, Member::AttrGetter) {
                        let name = a.iter().map(|u| u.text.trim_matches(|c| c == '"' || c == '\'')).collect::<String>();
                        out.push(synth(format!("__py_g.{name}"), k > 0, at));
                    } else {
                        out.push(synth("__py_g[", k > 0, at));
                        self.expr_tight(a, out);
                        out.push(synth("]", false, at));
                    }
                }
                out.push(synth(if args.len() > 1 { "))" } else { ")" }, false, at));
                Some(close + 1)
            }
            // operator.add as a value: a lambda (a call is the builtin).
            Member::Operator(op, unary) if !call => {
                o.text = if unary { format!("(lambda __py_a: {op}__py_a)") } else { format!("(lambda __py_a, __py_b: __py_a {op} __py_b)") };
                out.push(o);
                Some(next)
            }
            Member::Keep | Member::MatMul | Member::Reshape | Member::Method(_) | Member::InPlace(_) | Member::ItemGetter | Member::AttrGetter | Member::Operator(..) => {
                o.text = format!("{module_name}.{member}");
                out.push(o);
                Some(next)
            }
        }
    }

    fn finish(self) -> Lowering {
        let mut text = String::with_capacity(self.p.src.len() + self.out.len() * 8 + 32);
        let mut lines: Vec<LineInfo> = Vec::with_capacity(self.out.len());
        for l in &self.out {
            let mut info = LineInfo { anchor: l.anchor, segs: Vec::with_capacity(l.toks.len()), def: l.def, assigns: l.assigns.clone(), declares: l.declares.clone() };
            let indent_bytes = l.depth * 4;
            for _ in 0..l.depth {
                text.push_str("    ");
            }
            let mut col = indent_bytes as u32 + 1;
            for (k, t) in l.toks.iter().enumerate() {
                if t.text.is_empty() {
                    continue;
                }
                if k > 0 && t.sp {
                    text.push(' ');
                    col += 1;
                }
                let start = col;
                if !t.text.as_bytes().contains(&b'\n') {
                    text.push_str(&t.text);
                    col += if t.text.is_ascii() { t.text.len() as u32 } else { t.text.chars().count() as u32 };
                    info.segs.push(Seg { start, end: col, id: t.id, exact: t.exact, anchor: t.anchor });
                } else {
                    let mut multi = false;
                    for (pi, part) in t.text.split('\n').enumerate() {
                        if pi > 0 {
                            multi = true;
                            text.push('\n');
                            lines.push(std::mem::replace(&mut info, LineInfo { anchor: t.anchor, segs: vec![], def: l.def, assigns: None, declares: None }));
                            col = 1;
                        }
                        text.push_str(part);
                        col += if part.is_ascii() { part.len() as u32 } else { part.chars().count() as u32 };
                    }
                    let s = if !multi { start } else { 1 };
                    info.segs.push(Seg { start: s, end: col, id: t.id, exact: if !multi { t.exact } else { None }, anchor: t.anchor });
                }
            }
            text.push('\n');
            lines.push(info);
        }
        let mut aliases: Vec<(String, String)> = self.p.aliases.iter().map(|(a, m)| (a.clone(), m.clone())).collect();
        aliases.sort();
        let mut imported: Vec<(String, String)> = self.p.imported.iter().map(|(a, m)| (a.clone(), m.clone())).collect();
        imported.sort();
        Lowering { text, file: self.p.file.clone(), lines, src: self.p.src.clone(), def_params: self.def_params, aliases, imported, classes: self.p.classes.clone(), dates: self.p.uses_dates() }
    }
}

fn init_literal(decls: &HashMap<String, (String, Option<String>)>, key: &str, guess: &str) -> String {
    match decls.get(key) {
        Some((_, Some(init))) => init.clone(),
        Some((_, None)) => "None".into(),
        None => guess.to_string(),
    }
}

/// `'text'` or `f'text'` as `"text"` / `f"text"` when that is a plain respelling (keeps the
/// Yukon checker from suggesting the canonical quote and skips foreign normalization).
fn double_quoted(t: &str) -> Option<String> {
    if let Some(rest) = t.strip_prefix('f').or_else(|| t.strip_prefix('F')) {
        let body = rest.strip_prefix('\'')?.strip_suffix('\'')?;
        if rest.len() < 2 || body.contains('"') || body.contains('\\') || body.contains('\'') {
            return None;
        }
        return Some(format!("f\"{body}\""));
    }
    let body = t.strip_prefix('\'')?.strip_suffix('\'')?;
    if t.len() < 2 || body.contains('"') || body.contains('\\') || body.contains('\'') {
        return None;
    }
    Some(format!("\"{body}\""))
}

fn prepend_none(mut t: Vec<OTok>) -> Vec<OTok> {
    let at = t.first().map(|o| o.anchor).unwrap_or((1, 1));
    t.push(synth("| None", true, at));
    t
}

/// Flat star-unpacking target (`a, *b, c` -> `Some((["a"], "b", ["c"]))`).
fn target_star_elements(target: &[Tok]) -> Option<(Vec<String>, String, Vec<String>)> {
    let mut t = target;
    if t.first().is_some_and(|u| u.is("(") || u.is("[")) && matching(t, 0) == Some(t.len() - 1) {
        t = &t[1..t.len() - 1];
    }
    let parts = split_top_slices(t, ",");
    let mut before = Vec::new();
    let mut star: Option<String> = None;
    let mut after = Vec::new();
    for p in parts {
        if p.is_empty() {
            continue;
        }
        match p {
            [s, n] if s.is("*") && n.k == K::Name => {
                if star.is_some() {
                    return None;
                }
                star = Some(n.text.clone());
            }
            [n] if n.k == K::Name && !PY_KEYWORDS.contains(&n.text.as_str()) => {
                if star.is_none() {
                    before.push(n.text.clone());
                } else {
                    after.push(n.text.clone());
                }
            }
            _ => return None,
        }
    }
    Some((before, star?, after))
}

/// `a, (b, c)` -> [Some(a), None]; only flat names are unpacked through a temporary.
fn target_elements(target: &[Tok]) -> Vec<Option<String>> {
    let mut t = target;
    if (t.first().is_some_and(|u| u.is("(") || u.is("["))) && matching(t, 0) == Some(t.len() - 1) {
        t = &t[1..t.len() - 1];
    }
    split_top_slices(t, ",")
        .into_iter()
        .filter(|p| !p.is_empty())
        .map(|p| (p.len() == 1 && p[0].k == K::Name).then(|| p[0].text.clone()))
        .collect()
}

fn typing_alias(n: &str) -> Option<&'static str> {
    Some(match n {
        "List" => "list",
        "Dict" => "dict",
        "Set" => "set",
        "Tuple" => "tuple",
        "FrozenSet" => "set",
        _ => return None,
    })
}

/// `datetime.timedelta` for the Python dialect: a record (normalized like Python's: whole
/// days, seconds in a day, microseconds) and the arithmetic the typed repair rounds call. Dates
/// and datetimes are ISO `str` values, so they print, compare, sort and serialize like Python's.
const DATE_PRELUDE: &str = "type timedelta(days: int = 0, seconds: int = 0, microseconds: int = 0)
fn __py_td_us(us: int) -> timedelta
    let p = datetime.td_parts(us)
    return timedelta(p[0], p[1], p[2])
end
fn __py_td(days: float = 0.0, seconds: float = 0.0, microseconds: float = 0.0, milliseconds: float = 0.0, minutes: float = 0.0, hours: float = 0.0, weeks: float = 0.0) -> timedelta
    return __py_td_us(datetime.td_micros(days, seconds, microseconds, milliseconds, minutes, hours, weeks))
end
fn __py_td_total(t: timedelta) -> int
    return (t.days * 86400 + t.seconds) * 1000000 + t.microseconds
end
fn __py_td_seconds(t: timedelta) -> float
    return __py_td_total(t) / 1000000
end
fn __py_dt_add(d: str, t: timedelta) -> str
    return datetime.shift(d, __py_td_total(t))
end
fn __py_dt_radd(t: timedelta, d: str) -> str
    return datetime.shift(d, __py_td_total(t))
end
fn __py_dt_sub(d: str, t: timedelta) -> str
    return datetime.shift(d, -__py_td_total(t))
end
fn __py_dt_diff(a: str, b: str) -> timedelta
    return __py_td_us(datetime.diff_us(a, b))
end
fn __py_td_add(a: timedelta, b: timedelta) -> timedelta
    return __py_td_us(__py_td_total(a) + __py_td_total(b))
end
fn __py_td_sub(a: timedelta, b: timedelta) -> timedelta
    return __py_td_us(__py_td_total(a) - __py_td_total(b))
end
fn __py_td_mul(t: timedelta, k: float) -> timedelta
    return __py_td_us(round(__py_td_total(t) * k))
end
fn __py_td_rmul(k: float, t: timedelta) -> timedelta
    return __py_td_us(round(__py_td_total(t) * k))
end
fn __py_td_div(a: timedelta, b: timedelta) -> float
    return __py_td_total(a) / __py_td_total(b)
end
fn __py_td_divn(t: timedelta, k: float) -> timedelta
    return __py_td_us(round(__py_td_total(t) / k))
end
fn __py_td_floordiv(a: timedelta, b: timedelta) -> int
    return __py_td_total(a) // __py_td_total(b)
end
fn __py_td_neg(t: timedelta) -> timedelta
    return __py_td_us(-__py_td_total(t))
end";

/// NumPy constructors that take a shape: `np.zeros((3, 4))` is `zeros(3, 4)`.
const SHAPE_FNS: &[&str] = &["zeros", "ones", "randn", "rand", "empty"];

enum Member {
    /// Replace `module.member` with this text.
    Name(String),
    /// `np.dot(a, b)` / `np.matmul(a, b)` -> `a @ b`.
    MatMul,
    /// `np.reshape(a, shape)` -> `a.reshape(shape)`.
    Reshape,
    /// `np.var(a, ...)` -> `(a).var(...)` (the function name is a Yukon keyword).
    Method(&'static str),
    /// `heapq.heappush(h, x)` -> `h.heappush(x)`: a list method that changes `h` in place.
    InPlace(&'static str),
    /// `operator.itemgetter(k)` -> `(lambda __py_g: __py_g[k])`.
    ItemGetter,
    /// `operator.attrgetter("x")` -> `(lambda __py_g: __py_g.x)`.
    AttrGetter,
    /// `operator.add` used as a value -> `(lambda __py_a, __py_b: __py_a + __py_b)`.
    Operator(&'static str, bool),
    /// Keep `module.member` (a built-in module function).
    Keep,
}

fn map_member(module: &str, member: &str) -> Member {
    let builtin = crate::fmt::foreign::builtin;
    match module {
        "numpy" | "numpy.random" | "numpy.linalg" => match member {
            "array" | "asarray" => Member::Name("tensor".into()),
            "dot" | "matmul" => Member::MatMul,
            "reshape" => Member::Reshape,
            "var" => Member::Method("var"),
            "pi" => Member::Name("math.pi".into()),
            "e" => Member::Name("math.exp(1.0)".into()),
            "inf" => Member::Name("math.inf".into()),
            "newaxis" => Member::Name("None".into()),
            "empty" => Member::Name("zeros".into()),
            "seed" if module == "numpy.random" => Member::Name("random.seed".into()),
            "float32" => Member::Name("f32".into()),
            "float64" => Member::Name("f64".into()),
            "int32" => Member::Name("i32".into()),
            "int64" => Member::Name("i64".into()),
            "normal" | "standard_normal" => Member::Name("randn".into()),
            "random" if module == "numpy.random" => Member::Name("rand".into()),
            m if builtin(m) => Member::Name(m.into()),
            _ => Member::Keep,
        },
        "math" => match member {
            "e" => Member::Name("math.exp(1.0)".into()),
            "fabs" => Member::Name("abs".into()),
            "pow" => Member::Name("pow".into()),
            "isqrt" => Member::Keep,
            m => Member::Name(format!("math.{m}")),
        },
        "sys" if member == "exit" => Member::Name("exit".into()),
        "string" => match member {
            "ascii_lowercase" => Member::Name("\"abcdefghijklmnopqrstuvwxyz\"".into()),
            "ascii_uppercase" => Member::Name("\"ABCDEFGHIJKLMNOPQRSTUVWXYZ\"".into()),
            "ascii_letters" => Member::Name("\"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ\"".into()),
            "digits" => Member::Name("\"0123456789\"".into()),
            "hexdigits" => Member::Name("\"0123456789abcdefABCDEF\"".into()),
            "octdigits" => Member::Name("\"01234567\"".into()),
            "punctuation" => Member::Name("\"!\\\"#$%&'()*+,-./:;<=>?@[\\\\]^_`{|}~\"".into()),
            "whitespace" => Member::Name("\" \\t\\n\\r\\x0b\\x0c\"".into()),
            "printable" => Member::Name("\"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ!\\\"#$%&'()*+,-./:;<=>?@[\\\\]^_`{|}~ \\t\\n\\r\\x0b\\x0c\"".into()),
            _ => Member::Keep,
        },
        "collections" if member == "OrderedDict" => Member::Name("dict".into()),
        "datetime" => match member {
            "timedelta" => Member::Name("__py_td".into()),
            _ => Member::Keep,
        },
        "datetime.date" => match member {
            "today" => Member::Name("datetime.today".into()),
            "fromisoformat" => Member::Name("datetime.date_fromisoformat".into()),
            _ => Member::Keep,
        },
        "heapq" => match member {
            "heapify" => Member::InPlace("heapify"),
            "heappush" => Member::InPlace("heappush"),
            "heappop" => Member::InPlace("heappop"),
            "heappushpop" => Member::InPlace("heappushpop"),
            "heapreplace" => Member::InPlace("heapreplace"),
            _ => Member::Keep,
        },
        "bisect" => match member {
            "insort" | "insort_right" => Member::InPlace("insort_right"),
            "insort_left" => Member::InPlace("insort_left"),
            "bisect" => Member::Name("bisect.bisect_right".into()),
            _ => Member::Keep,
        },
        "operator" => match member {
            "itemgetter" => Member::ItemGetter,
            "attrgetter" => Member::AttrGetter,
            "add" => Member::Operator("+", false),
            "sub" => Member::Operator("-", false),
            "mul" => Member::Operator("*", false),
            "truediv" => Member::Operator("/", false),
            "floordiv" => Member::Operator("//", false),
            "mod" => Member::Operator("%", false),
            "pow" => Member::Operator("**", false),
            "neg" => Member::Operator("-", true),
            "pos" => Member::Operator("+", true),
            _ => Member::Keep,
        },
        "typing" => Member::Name(typing_alias(member).unwrap_or(member).into()),
        "" => Member::Name(member.into()),
        _ => Member::Keep,
    }
}

/// Runtime fault codes an `except` clause catches (`None` = every catchable fault).
fn exception_codes(classes: &[String]) -> Option<Vec<String>> {
    if classes.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for c in classes {
        let codes: &[&str] = match c.as_str() {
            "Exception" | "BaseException" => return None,
            "ZeroDivisionError" => &["R201"],
            "ArithmeticError" => &["R201", "R202", "R213"],
            "OverflowError" => &["R202"],
            "IndexError" => &["R205"],
            "KeyError" => &["R214"],
            "LookupError" => &["R205", "R214"],
            "TypeError" | "AttributeError" => &["R206", "R207", "R215"],
            "ValueError" => &["R211", "R212", "R213", "R217", "R219", "X4"],
            "NameError" | "UnboundLocalError" => &["R203", "R204"],
            "AssertionError" => &["R209"],
            "RecursionError" => &["R208"],
            "RuntimeError" => &["R200", "R208", "R220", "R221"],
            "EOFError" => &["R210"],
            "OSError" | "IOError" | "FileNotFoundError" | "PermissionError" | "ConnectionError" | "TimeoutError" | "ToolError" => &["R218"],
            "JSONDecodeError" => &["R219"],
            _ => &[],
        };
        out.extend(codes.iter().map(|s| s.to_string()));
        out.push(format!("={c}"));
    }
    Some(out)
}

// =============================================================================================
// lowering passes: nested defs, `with open`, defaultdict/Counter, value `or`/`and`
//
// These run once, after parsing and before planning. They rewrite Python token lists into
// equivalent token lists (synthesized text is `K::Raw`, invisible to the name analyses), so the
// planner, the checker rounds and the emitter keep working on plain statements.

fn reset_memos(b: &mut Body) {
    for s in &mut b.stmts {
        s.memo = Memo::default();
        match &mut s.node {
            Node::Def { body, .. } | Node::With { body, .. } | Node::While { body, .. } | Node::For { body, .. } => reset_memos(body),
            Node::If { arms, otherwise } => {
                for (_, _, b) in arms {
                    reset_memos(b);
                }
                if let Some((_, b)) = otherwise {
                    reset_memos(b);
                }
            }
            Node::Try { body, handlers, orelse, finally } => {
                reset_memos(body);
                for h in handlers {
                    reset_memos(&mut h.body);
                }
                for b in [orelse, finally].into_iter().flatten() {
                    reset_memos(b);
                }
            }
            Node::Simple(_) | Node::Record { .. } => {}
        }
    }
}

/// Where a token list sits in its statement.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Stmt,
    Cond,
    Iter,
}

/// Visit every token list of a body (nested blocks too, not nested defs).
fn each_toks(b: &mut Body, f: &mut dyn FnMut(&mut Toks, Slot)) {
    for s in &mut b.stmts {
        match &mut s.node {
            Node::Simple(t) => f(t, Slot::Stmt),
            Node::If { arms, otherwise } => {
                for (_, c, body) in arms {
                    f(c, Slot::Cond);
                    each_toks(body, f);
                }
                if let Some((_, body)) = otherwise {
                    each_toks(body, f);
                }
            }
            Node::While { cond, body } => {
                f(cond, Slot::Cond);
                each_toks(body, f);
            }
            Node::For { iter, body, .. } => {
                f(iter, Slot::Iter);
                each_toks(body, f);
            }
            Node::Try { body, handlers, orelse, finally } => {
                each_toks(body, f);
                for h in handlers {
                    each_toks(&mut h.body, f);
                }
                for b in [orelse, finally].into_iter().flatten() {
                    each_toks(b, f);
                }
            }
            Node::With { items, body } => {
                for it in items {
                    f(&mut it.path, Slot::Stmt);
                }
                each_toks(body, f);
            }
            Node::Def { .. } | Node::Record { .. } => {}
        }
    }
}

fn is_kw(t: &Tok, w: &str) -> bool {
    t.k == K::Name && t.text == w
}
fn opens(t: &Tok) -> bool {
    t.k == K::Op && matches!(t.text.as_str(), "(" | "[" | "{")
}
fn closes(t: &Tok) -> bool {
    t.k == K::Op && matches!(t.text.as_str(), ")" | "]" | "}")
}

/// Depth-0 positions of the keyword `w`, up to a depth-0 `lambda` (its body belongs to it).
fn top_kw(toks: &[Tok], w: &str) -> Vec<usize> {
    let mut depth = 0i32;
    let mut out = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        if opens(t) {
            depth += 1;
        } else if closes(t) {
            depth -= 1;
        } else if depth == 0 && i > 0 && is_kw(t, "lambda") {
            break;
        } else if depth == 0 && is_kw(t, w) {
            out.push(i);
        }
    }
    out
}

/// Depth-0 positions of the operator `op`, skipping a lambda's parameter list.
fn top_op(toks: &[Tok], op: &str) -> Vec<usize> {
    let mut depth = 0i32;
    let mut params = false;
    let mut out = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        if opens(t) {
            depth += 1;
        } else if closes(t) {
            depth -= 1;
        } else if depth == 0 && is_kw(t, "lambda") {
            params = true;
        } else if depth == 0 && params && t.k == K::Op && t.text == ":" {
            params = false;
        } else if depth == 0 && !params && t.k == K::Op && t.text == op {
            out.push(i);
        }
    }
    out
}

/// Pieces of `toks` between the positions `at` (the separators themselves are dropped).
fn cut<'t>(toks: &'t [Tok], at: &[usize]) -> Vec<&'t [Tok]> {
    let mut out = Vec::new();
    let mut start = 0;
    for &i in at {
        out.push(&toks[start..i]);
        start = i + 1;
    }
    out.push(&toks[start..]);
    out
}

fn strip_parens(t: &[Tok]) -> &[Tok] {
    if t.len() >= 2 && t[0].is("(") && matching(t, 0) == Some(t.len() - 1) {
        strip_parens(&t[1..t.len() - 1])
    } else {
        t
    }
}

/// An operand that is a bool by its shape (a comparison, `not x`, `isinstance(...)`, ...).
fn bool_shaped(t: &[Tok], bool_fns: &HashSet<String>) -> bool {
    let t = strip_parens(t);
    let Some(first) = t.first() else { return false };
    if t.len() == 1 && (is_kw(first, "True") || is_kw(first, "False")) || is_kw(first, "not") {
        return true;
    }
    let ors = top_kw(t, "or");
    if !ors.is_empty() {
        return cut(t, &ors).iter().all(|p| bool_shaped(p, bool_fns));
    }
    let ands = top_kw(t, "and");
    if !ands.is_empty() {
        return cut(t, &ands).iter().all(|p| bool_shaped(p, bool_fns));
    }
    let mut depth = 0i32;
    for u in t {
        if opens(u) {
            depth += 1;
        } else if closes(u) {
            depth -= 1;
        } else if depth == 0 && (u.k == K::Op && matches!(u.text.as_str(), "==" | "!=" | "<" | ">" | "<=" | ">=") || is_kw(u, "in") || is_kw(u, "is")) {
            return true;
        }
    }
    if t.last().is_some_and(|u| u.is(")")) {
        if let Some(open) = (0..t.len()).find(|&k| t[k].is("(") && matching(t, k) == Some(t.len() - 1)) {
            if open >= 1 && t[open - 1].k == K::Name {
                let f = t[open - 1].text.as_str();
                let method = open >= 2 && t[open - 2].is(".");
                if !method && open == 1 && (matches!(f, "isinstance" | "any" | "all" | "bool" | "callable" | "hasattr") || bool_fns.contains(f)) {
                    return true;
                }
                if method && (f.starts_with("is") || matches!(f, "startswith" | "endswith" | "exists" | "isfile" | "isdir")) {
                    return true;
                }
            }
        }
    }
    false
}

fn has_top_for(t: &[Tok]) -> bool {
    !top_kw(t, "for").is_empty()
}

impl Program {
    fn stmt_id(&mut self) -> usize {
        self.next_stmt += 1;
        self.next_stmt
    }
    fn synth(&mut self, k: K, text: &str, at: &Tok) -> Tok {
        self.next_tok += 1;
        Tok { k, text: text.to_string(), id: self.next_tok, line: at.line, col: at.col, end_line: at.line, end_col: at.col, synth: true }
    }
    fn raw(&mut self, text: &str, at: &Tok) -> Tok {
        self.synth(K::Raw, text, at)
    }
    fn simple_stmt(&mut self, toks: Toks) -> Stmt {
        let id = self.stmt_id();
        Stmt { id, head: toks[0].clone(), node: Node::Simple(toks), memo: Memo::default() }
    }

    /// All sugar passes, in order. Returns whether any pass ran and may have mutated the tree.
    fn sugar_with_flags(&mut self, flags: TokFlags) -> bool {
        let do_dict = flags.has_dict_sugar || !self.imported.is_empty();
        let do_toks = flags.has_open || flags.has_and_or;
        if !flags.has_walrus && !flags.has_with && !do_dict && !do_toks {
            return false;
        }
        if flags.has_and_or {
            for s in &self.body.stmts {
                if let Node::Def { name, ret, .. } = &s.node {
                    if ret.len() == 1 && ret[0].is("bool") {
                        self.bool_fns.insert(name.text.clone());
                    }
                }
            }
        }
        let mut body = std::mem::take(&mut self.body);
        if flags.has_walrus {
            self.lower_walrus(&mut body);
        }
        if flags.has_with {
            self.lower_withs(&mut body);
        }
        if do_dict {
            // Each scope (module level, each def) gets its own defaultdict/Counter tracking.
            self.dict_scope(&mut body);
            for s in &mut body.stmts {
                if let Node::Def { body, .. } = &mut s.node {
                    self.dict_scope(body);
                }
            }
        }
        if do_toks {
            let has_open = flags.has_open;
            let has_and_or = flags.has_and_or;
            let f = |this: &mut Program, b: &mut Body| {
                each_toks(b, &mut |t, slot| {
                    if has_open {
                        this.open_reads(t);
                    }
                    if has_and_or && t.iter().any(|u| is_kw(u, "or") || is_kw(u, "and")) {
                        let cond = slot == Slot::Cond;
                        *t = if slot == Slot::Stmt { this.bool_stmt(t) } else { this.xform(t, cond) };
                    }
                });
            };
            f(self, &mut body);
            for s in &mut body.stmts {
                if let Node::Def { body, params, .. } = &mut s.node {
                    f(self, body);
                    // Default values of parameters are values too.
                    if has_and_or && params.iter().any(|u| is_kw(u, "or") || is_kw(u, "and")) {
                        let x = self.args_x(params);
                        *params = x;
                    }
                }
            }
        }
        self.body = body;
        true
    }

    // -----------------------------------------------------------------------------------------
    // nested defs

    /// Lift every `def` nested in a `def` to the top level. Outer names the nested function
    /// reads become leading parameters, and every call passes them (Python reads a closure's
    /// variables at call time, which is what passing them at the call does).
    fn hoist_nested_defs(&mut self) {
        let stmts = std::mem::take(&mut self.body.stmts);
        let mut out = Vec::with_capacity(stmts.len());
        for mut s in stmts {
            if let Node::Def { name, .. } = &s.node {
                let prefix = name.text.clone();
                let mut hoisted = Vec::new();
                self.hoist_from(&mut s, &prefix, &mut hoisted);
                out.extend(hoisted);
            }
            out.push(s);
        }
        self.body.stmts = out;
    }

    fn hoist_from(&mut self, outer: &mut Stmt, prefix: &str, out: &mut Vec<Stmt>) {
        let Node::Def { params, body, .. } = &mut outer.node else { return };
        let mut nested = Vec::new();
        extract_defs(body, &mut nested);
        if nested.is_empty() {
            return;
        }
        let mut visible: HashSet<String> = param_names(params).into_iter().collect();
        visible.extend(scope_binds(body));
        let names: HashSet<String> = nested.iter().filter_map(def_name).collect();
        struct Info {
            old: String,
            new: String,
            params: Vec<String>,
            locals: HashSet<String>,
            reads: HashSet<String>,
            caps: std::collections::BTreeSet<String>,
            /// Captured lists/dicts the function changes: returned with its result and written
            /// back at each call (ptl passes containers by value).
            muts: std::collections::BTreeSet<String>,
        }
        let mut infos: Vec<Info> = nested
            .iter()
            .map(|d| {
                let Node::Def { name, params, body, .. } = &d.node else { unreachable!() };
                let ps = param_names(params);
                let mut locals: HashSet<String> = ps.iter().cloned().collect();
                locals.extend(scope_binds(body));
                let reads = deep_reads(body);
                let caps: std::collections::BTreeSet<String> = reads.iter().filter(|n| !locals.contains(*n) && visible.contains(*n) && !names.contains(*n)).cloned().collect();
                let changed = deep_mutated(body);
                let muts = caps.iter().filter(|c| changed.contains(*c)).cloned().collect();
                Info { old: name.text.clone(), new: format!("{prefix}__{}", name.text), params: ps, locals, reads, caps, muts }
            })
            .collect();
        // A nested def that calls a sibling forwards the sibling's captures.
        loop {
            let mut changed = false;
            for i in 0..infos.len() {
                for j in 0..infos.len() {
                    if i != j && infos[i].reads.contains(&infos[j].old) && !infos[i].locals.contains(&infos[j].old) {
                        let add: Vec<String> = infos[j].caps.iter().filter(|c| !infos[i].locals.contains(*c) && !infos[i].caps.contains(*c)).cloned().collect();
                        if !add.is_empty() {
                            changed = true;
                            infos[i].caps.extend(add);
                        }
                        let add: Vec<String> = infos[j].muts.iter().filter(|c| infos[i].caps.contains(*c) && !infos[i].muts.contains(*c)).cloned().collect();
                        if !add.is_empty() {
                            changed = true;
                            infos[i].muts.extend(add);
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }
        let renames: HashMap<String, Hoisted> = infos
            .iter()
            .map(|i| (i.old.clone(), Hoisted { new: i.new.clone(), caps: i.caps.iter().cloned().collect(), params: i.params.clone(), muts: i.muts.iter().cloned().collect() }))
            .collect();
        self.writeback_calls(body, &renames, &HashSet::default());
        self.rename_calls(body, &renames, &HashSet::default());
        for (mut d, info) in nested.into_iter().zip(&infos) {
            let at = d.head.clone();
            if let Node::Def { name, params, body, .. } = &mut d.node {
                self.writeback_calls(body, &renames, &info.locals);
                self.rename_calls(body, &renames, &info.locals);
                if !info.muts.is_empty() {
                    let muts: Vec<String> = info.muts.iter().cloned().collect();
                    self.return_muts(body, &muts);
                    if !always_returns(body) {
                        let r = self.synth(K::Name, "return", &at);
                        let s = self.simple_stmt(vec![r]);
                        let mut tail = Body { stmts: vec![s] };
                        self.return_muts(&mut tail, &muts);
                        body.stmts.extend(tail.stmts);
                    }
                }
                name.text = info.new.clone();
                let mut ps = Vec::new();
                for (k, c) in info.caps.iter().enumerate() {
                    if k > 0 {
                        ps.push(self.synth(K::Op, ",", &at));
                    }
                    ps.push(self.synth(K::Name, c, &at));
                }
                if !info.caps.is_empty() && !params.is_empty() {
                    ps.push(self.synth(K::Op, ",", &at));
                }
                ps.append(params);
                *params = ps;
            }
            let new = info.new.clone();
            self.hoist_from(&mut d, &new, out);
            out.push(d);
        }
    }

    /// The renamed call `new(cap1, cap2, args...)` for the call tokens `name ( args )`.
    fn hoisted_call(&mut self, h: &Hoisted, call: &[Tok]) -> Toks {
        let at = call[0].clone();
        let mut n = at.clone();
        n.text = h.new.clone();
        let mut out = vec![n, call[1].clone()];
        let empty = call.len() == 3;
        for (k, c) in h.caps.iter().enumerate() {
            if k > 0 {
                out.push(self.synth(K::Op, ",", &at));
            }
            out.push(self.synth(K::Name, c, &at));
        }
        if !h.caps.is_empty() && !empty {
            out.push(self.synth(K::Op, ",", &at));
        }
        out.extend(call[2..].iter().cloned());
        out
    }

    /// Calls of a nested def that changes captured containers run before their statement:
    /// `tmp = f(x)` unpacks its `(result, changed...)` tuple, writes the containers back, and
    /// the statement uses `tmp[0]` (simple statements, `if` conditions and `for` iterables, when
    /// the call is not under a lambda, comprehension, `or`/`and` or conditional expression).
    fn writeback_calls(&mut self, body: &mut Body, renames: &HashMap<String, Hoisted>, shadowed: &HashSet<String>) {
        if !renames.values().any(|h| !h.muts.is_empty()) {
            return;
        }
        let stmts = std::mem::take(&mut body.stmts);
        for mut s in stmts {
            let mut pre = Vec::new();
            match &mut s.node {
                Node::Simple(t) => self.pre_eval(t, renames, shadowed, &mut pre),
                Node::For { iter, body: b, .. } => {
                    self.pre_eval(iter, renames, shadowed, &mut pre);
                    self.writeback_calls(b, renames, shadowed);
                }
                Node::If { arms, otherwise } => {
                    self.pre_eval(&mut arms[0].1, renames, shadowed, &mut pre);
                    for (_, _, b) in arms {
                        self.writeback_calls(b, renames, shadowed);
                    }
                    if let Some((_, b)) = otherwise {
                        self.writeback_calls(b, renames, shadowed);
                    }
                }
                Node::While { body, .. } | Node::With { body, .. } => self.writeback_calls(body, renames, shadowed),
                Node::Try { body, handlers, orelse, finally } => {
                    self.writeback_calls(body, renames, shadowed);
                    for h in handlers {
                        self.writeback_calls(&mut h.body, renames, shadowed);
                    }
                    for b in [orelse, finally].into_iter().flatten() {
                        self.writeback_calls(b, renames, shadowed);
                    }
                }
                Node::Def { .. } | Node::Record { .. } => {}
            }
            body.stmts.extend(pre);
            // A call that was the whole statement leaves only `tmp[0]`: drop it.
            if let Node::Simple(t) = &s.node {
                if t.len() == 2 && t[0].synth && t[1].k == K::Raw && t[1].text == "[0]" {
                    continue;
                }
            }
            body.stmts.push(s);
        }
    }

    fn pre_eval(&mut self, t: &mut Toks, renames: &HashMap<String, Hoisted>, shadowed: &HashSet<String>, pre: &mut Vec<Stmt>) {
        let mut i = 0;
        while i < t.len() {
            let f = &t[i];
            let h = renames.get(&f.text).filter(|h| f.k == K::Name && !h.muts.is_empty() && !shadowed.contains(&f.text) && !(i > 0 && t[i - 1].is(".")));
            let (Some(h), true) = (h, t.get(i + 1).is_some_and(|u| u.is("("))) else {
                i += 1;
                continue;
            };
            let Some(close) = matching(t, i + 1) else { return };
            // Only calls that always run, once, before the rest of the statement: not under a
            // lambda, comprehension or conditional expression, nor right of `or`/`and`.
            let guarded = t.iter().any(|u| u.k == K::Name && matches!(u.text.as_str(), "lambda" | "for" | "if" | "else"))
                || t[..i].iter().any(|u| u.k == K::Name && matches!(u.text.as_str(), "or" | "and"));
            let nested = t[i + 2..close].iter().any(|u| u.k == K::Name && renames.get(&u.text).is_some_and(|h| !h.muts.is_empty()));
            if guarded || nested {
                // rename_calls reports it.
                i = close + 1;
                continue;
            }
            let at = t[i].clone();
            self.files += 1;
            let tmp = self.synth(K::Name, &format!("__py_r{}", self.files), &at);
            let eq = self.synth(K::Op, "=", &at);
            let call = self.hoisted_call(h, &t[i..=close]);
            let mut first = vec![tmp.clone(), eq];
            first.extend(call);
            pre.push(self.simple_stmt(first));
            for (k, m) in h.muts.iter().enumerate() {
                let mt = self.synth(K::Name, m, &at);
                let eq = self.synth(K::Op, "=", &at);
                let ix = self.raw(&format!("[{}]", k + 1), &at);
                pre.push(self.simple_stmt(vec![mt, eq, tmp.clone(), ix]));
            }
            let zero = self.raw("[0]", &at);
            t.splice(i..=close, [tmp, zero]);
            i += 2;
        }
    }

    /// `return x` -> `return (x, changed1, changed2)` in a nested def that changes containers.
    fn return_muts(&mut self, body: &mut Body, muts: &[String]) {
        each_toks(body, &mut |t, slot| {
            if slot != Slot::Stmt || !t[0].is("return") {
                return;
            }
            let at = t[0].clone();
            let mut out = vec![at.clone(), self.raw("(", &at)];
            if t.len() > 1 {
                out.extend(t[1..].iter().cloned());
            } else {
                out.push(self.raw("None", &at));
            }
            for m in muts {
                out.push(self.raw(",", &at));
                out.push(self.synth(K::Name, m, &at));
            }
            out.push(self.raw(")", &at));
            *t = out;
        });
    }

    /// `helper(a)` -> `outer__helper(cap1, cap2, a)`; a bare `helper` becomes a lambda.
    fn rename_calls(&mut self, body: &mut Body, renames: &HashMap<String, Hoisted>, shadowed: &HashSet<String>) {
        each_toks(body, &mut |toks, _| {
            if !toks.iter().any(|t| t.k == K::Name && renames.contains_key(&t.text) && !shadowed.contains(&t.text)) {
                return;
            }
            let old = std::mem::take(toks);
            let mut i = 0;
            while i < old.len() {
                let t = &old[i];
                let hit = t.k == K::Name && !shadowed.contains(&t.text) && !(i > 0 && old[i - 1].is(".")) && !is_kwarg(&old, i);
                let Some(Hoisted { new, caps, params, muts }) = renames.get(&t.text).filter(|_| hit) else {
                    toks.push(t.clone());
                    i += 1;
                    continue;
                };
                if !muts.is_empty() {
                    self.pass_diags.push(
                        Diag::new("E126", format!("`{}` changes {} of the enclosing function, so it cannot be called under a lambda, comprehension, `or`/`and`, a conditional expression, an `elif` or a `while` condition", t.text, muts.join(", ")))
                            .at(Span::new(&self.file, t.line as usize, t.col as usize, t.end_line as usize, t.end_col as usize))
                            .hint("ptl passes lists and dicts by value; call it in a statement (`ok = f(x)`) and use the result"),
                    );
                }
                let mut n = t.clone();
                n.text = new.clone();
                if old.get(i + 1).is_some_and(|u| u.is("(")) {
                    toks.push(n);
                    toks.push(old[i + 1].clone());
                    let empty = old.get(i + 2).is_some_and(|u| u.is(")"));
                    for (k, c) in caps.iter().enumerate() {
                        if k > 0 {
                            toks.push(self.synth(K::Op, ",", t));
                        }
                        toks.push(self.synth(K::Name, c, t));
                    }
                    if !caps.is_empty() && !empty {
                        toks.push(self.synth(K::Op, ",", t));
                    }
                    i += 2;
                } else {
                    let ps = params.join(", ");
                    toks.push(self.raw(&format!("(lambda {ps}:"), t));
                    toks.push(n);
                    toks.push(self.synth(K::Op, "(", t));
                    for (k, c) in caps.iter().enumerate() {
                        if k > 0 {
                            toks.push(self.synth(K::Op, ",", t));
                        }
                        toks.push(self.synth(K::Name, c, t));
                    }
                    if !params.is_empty() {
                        let sep = if caps.is_empty() { "" } else { ", " };
                        toks.push(self.raw(&format!("{sep}{ps}"), t));
                    }
                    toks.push(self.synth(K::Op, ")", t));
                    toks.push(self.raw(")", t));
                    i += 1;
                }
            }
        });
    }

    /// Rewrite walrus expressions `(name := expr)` in statements, `if`/`elif`/`while` headers,
    /// and comprehension `if` clauses into standard Python assignments before planning.
    fn lower_walrus(&mut self, body: &mut Body) {
        fn has_walrus(toks: &[Tok]) -> bool {
            toks.iter().any(|t| t.is(":="))
        }
        /// Rewrite `[e for x in xs if (y := expr) ...]` -> `[e for x in xs for y in [expr] if y ...]`.
        fn rewrite_comp_walrus(this: &mut Program, toks: &mut Toks) {
            if !has_walrus(toks) {
                return;
            }
            let mut i = 0;
            while i < toks.len() {
                if toks[i].is("[") || toks[i].is("{") || toks[i].is("(") {
                    if let Some(c) = matching(toks, i) {
                        let inner = &toks[i + 1..c];
                        if has_top_for(inner) && has_walrus(inner) {
                            let mut new_inner: Toks = Vec::with_capacity(inner.len() + 8);
                            let mut j = 0;
                            while j < inner.len() {
                                if is_kw(&inner[j], "if") {
                                    // Find extent of this `if` filter (until next depth-0 `for` or `if`).
                                    let mut depth = 0i32;
                                    let mut end = j + 1;
                                    while end < inner.len() {
                                        if opens(&inner[end]) {
                                            depth += 1;
                                        } else if closes(&inner[end]) {
                                            depth -= 1;
                                        } else if depth == 0 && (is_kw(&inner[end], "for") || is_kw(&inner[end], "if")) {
                                            break;
                                        }
                                        end += 1;
                                    }
                                    let mut cond = inner[j + 1..end].to_vec();
                                    let hoisted = extract_walrus(&mut cond);
                                    for (name, val) in hoisted {
                                        let at = name.clone();
                                        new_inner.push(this.synth(K::Name, "for", &at));
                                        new_inner.push(name);
                                        new_inner.push(this.synth(K::Name, "in", &at));
                                        new_inner.push(this.synth(K::Op, "[", &at));
                                        new_inner.extend(val);
                                        new_inner.push(this.synth(K::Op, "]", &at));
                                    }
                                    new_inner.push(inner[j].clone());
                                    new_inner.extend(cond);
                                    j = end;
                                    continue;
                                }
                                new_inner.push(inner[j].clone());
                                j += 1;
                            }
                            toks.splice(i + 1..c, new_inner);
                            continue;
                        }
                    }
                }
                i += 1;
            }
        }
        /// Extract `(name := expr)` occurrences (not inside comprehensions or lambdas) in
        /// left-to-right order, replacing each with `name`.
        fn extract_walrus(toks: &mut Toks) -> Vec<(Tok, Toks)> {
            let mut out = Vec::new();
            loop {
                // Find leftmost `:=` not inside a comprehension or lambda.
                let mut found: Option<(usize, usize, usize)> = None; // (replace_start, walrus_idx, replace_end)
                let mut stack: Vec<(usize, bool)> = Vec::new(); // (open_idx, is_comp)
                let mut in_lambda_depth: Option<usize> = None;
                let mut i = 0;
                while i < toks.len() {
                    if let Some(ld) = in_lambda_depth {
                        if stack.len() < ld {
                            in_lambda_depth = None;
                        }
                    }
                    if is_kw(&toks[i], "lambda") && in_lambda_depth.is_none() {
                        in_lambda_depth = Some(stack.len());
                    }
                    if opens(&toks[i]) {
                        let is_comp = matching(toks, i).is_some_and(|c| has_top_for(&toks[i + 1..c]));
                        stack.push((i, is_comp));
                    } else if closes(&toks[i]) {
                        stack.pop();
                    } else if toks[i].is(":=") && in_lambda_depth.is_none() && !stack.iter().any(|(_, c)| *c) {
                        if i >= 1 && toks[i - 1].k == K::Name {
                            if let Some(&(open, _)) = stack.last() {
                                if toks[open].is("(") && open + 1 == i - 1 {
                                    if let Some(close) = matching(toks, open) {
                                        found = Some((open, i, close + 1));
                                        break;
                                    }
                                }
                            } else if i == 1 {
                                found = Some((0, i, toks.len()));
                                break;
                            }
                        }
                    }
                    i += 1;
                }
                let Some((rstart, widx, rend)) = found else { break };
                let name = toks[widx - 1].clone();
                let val_end = if rstart < widx - 1 { rend - 1 } else { rend };
                let mut val = toks[widx + 1..val_end].to_vec();
                // Handle nested walrus inside `val` first so inner evaluates before outer.
                let nested = extract_walrus(&mut val);
                out.extend(nested);
                out.push((name.clone(), val));
                toks.splice(rstart..rend, std::iter::once(name));
            }
            out
        }
        fn make_assign(this: &mut Program, name: Tok, val: Toks) -> Stmt {
            let eq = this.synth(K::Op, "=", &name);
            let mut ts = Vec::with_capacity(val.len() + 2);
            ts.push(name);
            ts.push(eq);
            ts.extend(val);
            this.simple_stmt(ts)
        }
        let stmts = std::mem::take(&mut body.stmts);
        let mut out = Vec::with_capacity(stmts.len());
        for mut s in stmts {
            match &mut s.node {
                Node::Simple(toks) => {
                    if has_walrus(toks) {
                        rewrite_comp_walrus(self, toks);
                        let hoisted = extract_walrus(toks);
                        for (n, v) in hoisted {
                            out.push(make_assign(self, n, v));
                        }
                    }
                    out.push(s);
                }
                Node::If { arms, otherwise } => {
                    for (_, _, ab) in arms.iter_mut() {
                        self.lower_walrus(ab);
                    }
                    if let Some((_, ob)) = otherwise {
                        self.lower_walrus(ob);
                    }
                    // If any `elif` arm has walrus, split from the first such `elif` into a nested `else: if ...`.
                    if let Some(split_at) = arms.iter().enumerate().skip(1).find(|(_, (_, c, _))| has_walrus(c)).map(|(i, _)| i) {
                        let tail_arms = arms.split_off(split_at);
                        let tail_else = otherwise.take();
                        let kw = tail_arms[0].0.clone();
                        let else_kw = self.synth(K::Name, "else", &kw);
                        let nested_if = Stmt {
                            id: self.stmt_id(),
                            head: kw,
                            node: Node::If { arms: tail_arms, otherwise: tail_else },
                            memo: Memo::default(),
                        };
                        let mut nested_body = Body { stmts: vec![nested_if] };
                        self.lower_walrus(&mut nested_body);
                        *otherwise = Some((else_kw, nested_body));
                    }
                    if let Some((_, cond, _)) = arms.first_mut() {
                        if has_walrus(cond) {
                            rewrite_comp_walrus(self, cond);
                            let hoisted = extract_walrus(cond);
                            for (n, v) in hoisted {
                                out.push(make_assign(self, n, v));
                            }
                        }
                    }
                    out.push(s);
                }
                Node::While { cond, body } => {
                    self.lower_walrus(body);
                    if has_walrus(cond) {
                        rewrite_comp_walrus(self, cond);
                        let hoisted = extract_walrus(cond);
                        if !hoisted.is_empty() {
                            let at = s.head.clone();
                            let mut prefix = Vec::with_capacity(hoisted.len() + 1);
                            for (n, v) in hoisted {
                                prefix.push(make_assign(self, n, v));
                            }
                            let mut neg = vec![self.synth(K::Name, "not", &at), self.synth(K::Op, "(", &at)];
                            neg.extend(std::mem::take(cond));
                            neg.push(self.synth(K::Op, ")", &at));
                            let brk_tok = self.synth(K::Name, "break", &at);
                            let brk = self.simple_stmt(vec![brk_tok]);
                            let if_kw1 = self.synth(K::Name, "if", &at);
                            let if_kw2 = self.synth(K::Name, "if", &at);
                            let guard = Stmt {
                                id: self.stmt_id(),
                                head: if_kw1,
                                node: Node::If {
                                    arms: vec![(if_kw2, neg, Body { stmts: vec![brk] })],
                                    otherwise: None,
                                },
                                memo: Memo::default(),
                            };
                            prefix.push(guard);
                            prefix.append(&mut body.stmts);
                            body.stmts = prefix;
                            *cond = vec![self.synth(K::Name, "True", &at)];
                        }
                    }
                    out.push(s);
                }
                Node::For { iter, body, .. } => {
                    self.lower_walrus(body);
                    if has_walrus(iter) {
                        rewrite_comp_walrus(self, iter);
                        let hoisted = extract_walrus(iter);
                        for (n, v) in hoisted {
                            out.push(make_assign(self, n, v));
                        }
                    }
                    out.push(s);
                }
                Node::Def { body, .. } | Node::With { body, .. } => {
                    self.lower_walrus(body);
                    out.push(s);
                }
                Node::Try { body, handlers, orelse, finally } => {
                    self.lower_walrus(body);
                    for h in handlers {
                        self.lower_walrus(&mut h.body);
                    }
                    if let Some(b) = orelse {
                        self.lower_walrus(b);
                    }
                    if let Some(b) = finally {
                        self.lower_walrus(b);
                    }
                    out.push(s);
                }
                Node::Record { .. } => out.push(s),
            }
        }
        body.stmts = out;
    }

    // -----------------------------------------------------------------------------------------
    // with open(...)

    fn lower_withs(&mut self, b: &mut Body) {
        for s in &mut b.stmts {
            match &mut s.node {
                Node::Def { body, .. } | Node::While { body, .. } | Node::For { body, .. } | Node::With { body, .. } => self.lower_withs(body),
                Node::If { arms, otherwise } => {
                    for (_, _, body) in arms {
                        self.lower_withs(body);
                    }
                    if let Some((_, body)) = otherwise {
                        self.lower_withs(body);
                    }
                }
                Node::Try { body, handlers, orelse, finally } => {
                    self.lower_withs(body);
                    for h in handlers {
                        self.lower_withs(&mut h.body);
                    }
                    for b in [orelse, finally].into_iter().flatten() {
                        self.lower_withs(b);
                    }
                }
                Node::Simple(_) | Node::Record { .. } => {}
            }
        }
        if !b.stmts.iter().any(|s| matches!(s.node, Node::With { .. })) {
            return;
        }
        let stmts = std::mem::take(&mut b.stmts);
        for s in stmts {
            if !matches!(s.node, Node::With { .. }) {
                b.stmts.push(s);
                continue;
            }
            let Node::With { items, body } = s.node else { unreachable!() };
            let mut inner = body;
            let mut post = Vec::new();
            for it in &items {
                let at = it.at.clone();
                let n = self.synth(K::Name, &it.name.text, &it.name);
                let eq = self.synth(K::Op, "=", &at);
                match it.mode {
                    FileMode::Read => {
                        // The lines, last first: readline() is a pop().
                        let mut t = vec![n.clone(), eq, self.raw("read_file(", &at)];
                        t.extend(it.path.iter().cloned());
                        t.push(self.raw(").splitlines(True)", &at));
                        let s1 = self.simple_stmt(t);
                        let r = self.raw(".reverse()", &at);
                        let s2 = self.simple_stmt(vec![n.clone(), r]);
                        b.stmts.push(s1);
                        b.stmts.push(s2);
                    }
                    FileMode::Write | FileMode::Append => {
                        self.files += 1;
                        let path = format!("__py_path{}", self.files);
                        let p = self.synth(K::Name, &path, &at);
                        let eq2 = self.synth(K::Op, "=", &at);
                        let mut t = vec![p.clone(), eq2];
                        t.extend(it.path.iter().cloned());
                        let s1 = self.simple_stmt(t);
                        let f = if it.mode == FileMode::Write { "write_file" } else { "append_file" };
                        // Opening truncates (or creates) the file now: a denied path fails here (R222).
                        let open = vec![self.raw(&format!("{f}("), &at), p.clone(), self.raw(", \"\")", &at)];
                        let s2 = self.simple_stmt(open);
                        let lb = self.synth(K::Op, "[", &at);
                        let rb = self.synth(K::Op, "]", &at);
                        let s3 = self.simple_stmt(vec![n.clone(), eq, lb, rb]);
                        b.stmts.extend([s1, s2, s3]);
                        post.push((f, p, n.clone(), at.clone()));
                    }
                }
                self.file_rewrites(&mut inner, &it.name.text, it.mode);
            }
            // Leaving the block writes the buffered text: at its end and before a return (or a
            // break/continue that leaves it).
            let flush = |this: &mut Program| -> Vec<Stmt> {
                post.iter()
                    .rev()
                    .map(|(f, p, n, at)| {
                        let t = vec![this.raw(&format!("{f}("), at), p.clone(), this.raw(", \"\".join(", at), n.clone(), this.raw("))", at)];
                        this.simple_stmt(t)
                    })
                    .collect()
            };
            if !post.is_empty() {
                self.flush_exits(&mut inner, 0, &flush);
            }
            b.stmts.extend(inner.stmts);
            let tail = flush(self);
            b.stmts.extend(tail);
        }
    }

    fn flush_exits(&mut self, b: &mut Body, loops: usize, flush: &dyn Fn(&mut Program) -> Vec<Stmt>) {
        let stmts = std::mem::take(&mut b.stmts);
        for mut s in stmts {
            match &mut s.node {
                Node::Simple(t) => {
                    let w = t[0].name().unwrap_or("");
                    if w == "return" || loops == 0 && (w == "break" || w == "continue") {
                        let f = flush(self);
                        b.stmts.extend(f);
                    }
                }
                Node::While { body, .. } | Node::For { body, .. } => self.flush_exits(body, loops + 1, flush),
                Node::If { arms, otherwise } => {
                    for (_, _, body) in arms {
                        self.flush_exits(body, loops, flush);
                    }
                    if let Some((_, body)) = otherwise {
                        self.flush_exits(body, loops, flush);
                    }
                }
                Node::Try { body, handlers, orelse, finally } => {
                    self.flush_exits(body, loops, flush);
                    for h in handlers {
                        self.flush_exits(&mut h.body, loops, flush);
                    }
                    for b in [orelse, finally].into_iter().flatten() {
                        self.flush_exits(b, loops, flush);
                    }
                }
                Node::With { body, .. } => self.flush_exits(body, loops, flush),
                Node::Def { .. } | Node::Record { .. } => {}
            }
            b.stmts.push(s);
        }
    }

    /// The qualified builtin a call at `toks[i]` names (`json.load`, `csv.reader`, ...) and the
    /// index of its `(`.
    fn callee(&self, toks: &[Tok], i: usize) -> Option<(String, usize)> {
        let t = toks.get(i)?;
        if t.k != K::Name || i > 0 && toks[i - 1].is(".") {
            return None;
        }
        if toks.get(i + 1).is_some_and(|u| u.is(".")) && toks.get(i + 2).is_some_and(|u| u.k == K::Name) && toks.get(i + 3).is_some_and(|u| u.is("(")) {
            let m = self.aliases.get(&t.text)?;
            return Some((format!("{m}.{}", toks[i + 2].text), i + 3));
        }
        if toks.get(i + 1).is_some_and(|u| u.is("(")) {
            if let Some(q) = self.imported.get(&t.text) {
                return Some((q.clone(), i + 1));
            }
            return Some((t.text.clone(), i + 1));
        }
        None
    }

    /// Rewrite uses of the file `name` inside its `with` block.
    fn file_rewrites(&mut self, body: &mut Body, name: &str, mode: FileMode) {
        // `reader = csv.reader(f)`: `next(reader)` takes the first row.
        let mut readers: HashSet<String> = HashSet::default();
        each_toks(body, &mut |t, slot| {
            if slot == Slot::Stmt && t.len() > 3 && t[0].k == K::Name && t[1].is("=") {
                if let Some((q, open)) = self.callee(t, 2) {
                    if matches!(q.as_str(), "csv.reader" | "csv.DictReader") && t.get(open + 1).is_some_and(|u| u.text == name && u.k == K::Name) {
                        readers.insert(t[0].text.clone());
                    }
                }
            }
        });
        let mut writers: HashSet<String> = HashSet::default();
        each_toks(body, &mut |t, slot| {
            if mode != FileMode::Read && slot == Slot::Stmt && t.len() > 3 && t[0].k == K::Name && t[1].is("=") {
                if let Some((q, open)) = self.callee(t, 2) {
                    if q == "csv.writer" && t.get(open + 1).is_some_and(|u| u.text == name) && matching(t, open) == Some(open + 2) && open + 3 == t.len() {
                        // The writer appends to the file's buffer.
                        writers.insert(t[0].text.clone());
                        t.truncate(2);
                        let n = self.synth(K::Name, name, &t[0].clone());
                        t.push(n);
                    }
                }
            }
        });
        each_toks(body, &mut |t, _| {
            if !t.iter().any(|u| u.k == K::Name && (u.text == name || readers.contains(&u.text) || writers.contains(&u.text))) {
                return;
            }
            let old = std::mem::take(t);
            let mut i = 0;
            while i < old.len() {
                let u = &old[i];
                let after_dot = i > 0 && old[i - 1].is(".");
                // f.method(...)
                if u.k == K::Name && u.text == name && !after_dot && old.get(i + 1).is_some_and(|d| d.is(".")) && old.get(i + 3).is_some_and(|p| p.is("(")) {
                    let m = old[i + 2].text.as_str();
                    let empty = old.get(i + 4).is_some_and(|p| p.is(")"));
                    match (mode, m) {
                        (FileMode::Read, "read") if empty => {
                            let r = self.read_all(u);
                            t.extend(r);
                            i += 5;
                            continue;
                        }
                        (FileMode::Read, "readlines") if empty => {
                            let r = self.lines_of(u);
                            t.extend(r);
                            i += 5;
                            continue;
                        }
                        (FileMode::Read, "readline") if empty => {
                            t.push(self.raw("(", u));
                            t.push(u.clone());
                            t.push(self.raw(".pop() if len(", u));
                            t.push(u.clone());
                            t.push(self.raw(") > 0 else \"\")", u));
                            i += 5;
                            continue;
                        }
                        (_, "close") if empty => {
                            t.push(self.raw("None", u));
                            i += 5;
                            continue;
                        }
                        (FileMode::Write | FileMode::Append, "write" | "writelines") => {
                            t.push(u.clone());
                            t.push(old[i + 1].clone());
                            let mut w = old[i + 2].clone();
                            w.text = if m == "write" { "append" } else { "extend" }.into();
                            t.push(w);
                            i += 3;
                            continue;
                        }
                        _ => {}
                    }
                }
                // csv.writer rows
                if u.k == K::Name && writers.contains(&u.text) && !after_dot && old.get(i + 1).is_some_and(|d| d.is(".")) && old.get(i + 3).is_some_and(|p| p.is("(")) {
                    let m = old[i + 2].text.as_str();
                    if let (true, Some(close)) = (matches!(m, "writerow" | "writerows"), matching(&old, i + 3)) {
                        let mut f = u.clone();
                        f.text = name.to_string();
                        t.push(f);
                        t.push(self.raw(if m == "writerow" { ".append(csv.dumps([" } else { ".append(csv.dumps(" }, u));
                        t.extend(old[i + 4..close].iter().cloned());
                        t.push(self.raw(if m == "writerow" { "]))" } else { "))" }, u));
                        i = close + 1;
                        continue;
                    }
                }
                if let Some((q, open)) = self.callee(&old, i) {
                    let close = matching(&old, open);
                    let args = close.map(|c| split_top(&old[open + 1..c], ",")).unwrap_or_default();
                    let is_f = |a: &Toks| a.len() == 1 && a[0].k == K::Name && a[0].text == name;
                    match (q.as_str(), close) {
                        // json.load(f), csv.reader(f, ...), csv.DictReader(f, ...)
                        ("json.load" | "csv.reader" | "csv.DictReader", Some(c)) if mode == FileMode::Read && args.first().is_some_and(is_f) => {
                            let f = match q.as_str() {
                                "json.load" => "json.loads(",
                                "csv.reader" => "csv.loads(",
                                _ => "csv.loads_dicts(",
                            };
                            t.push(self.raw(f, u));
                            let r = self.read_all(&args[0][0]);
                            t.extend(r);
                            // The other arguments (`delimiter=...`) and the `)`.
                            let first_end = open + 1 + args[0].len();
                            t.extend(old[first_end..c].iter().cloned());
                            t.push(self.raw(")", u));
                            i = c + 1;
                            continue;
                        }
                        // json.dump(obj, f, ...) -> f.append(json.dumps(obj, ...))
                        ("json.dump", Some(c)) if mode != FileMode::Read && args.len() >= 2 && is_f(&args[1]) => {
                            t.push(args[1][0].clone());
                            t.push(self.raw(".append(json.dumps(", u));
                            t.extend(args[0].iter().cloned());
                            for a in &args[2..] {
                                t.push(self.raw(",", u));
                                t.extend(a.iter().cloned());
                            }
                            t.push(self.raw("))", u));
                            i = c + 1;
                            continue;
                        }
                        // print(..., file=f) -> f.append(sep.join([str(a), ...]) + end)
                        ("print", Some(c)) if mode != FileMode::Read && args.iter().any(|a| a.len() == 3 && a[0].is("file") && a[1].is("=") && is_f(&a[2..].to_vec())) => {
                            let kw = |k: &str| args.iter().find(|a| a.len() >= 3 && a[0].is(k) && a[1].is("=")).map(|a| a[2..].to_vec());
                            let pos: Vec<&Toks> = args.iter().filter(|a| !a.is_empty() && !(a.len() >= 2 && a[0].k == K::Name && a[1].is("="))).collect();
                            let f = args.iter().find(|a| a.len() == 3 && a[0].is("file")).unwrap()[2].clone();
                            t.push(f);
                            t.push(self.raw(".append((", u));
                            match kw("sep") {
                                Some(sep) => t.extend(sep),
                                None => t.push(self.raw("\" \"", u)),
                            }
                            t.push(self.raw(").join([", u));
                            for (k, a) in pos.iter().enumerate() {
                                t.push(self.raw(if k == 0 { "str(" } else { ", str(" }, u));
                                t.extend(a.iter().cloned());
                                t.push(self.raw(")", u));
                            }
                            t.push(self.raw("]) + (", u));
                            match kw("end") {
                                Some(end) => t.extend(end),
                                None => t.push(self.raw("\"\\n\"", u)),
                            }
                            t.push(self.raw("))", u));
                            i = c + 1;
                            continue;
                        }
                        // next(f), next(reader), next(reader, default)
                        ("next", Some(c)) if !args.is_empty() && args[0].len() == 1 && args[0][0].k == K::Name && (readers.contains(&args[0][0].text) || args[0][0].text == name && mode == FileMode::Read) => {
                            let r = args[0][0].clone();
                            let pop = if r.text == name { ".pop()" } else { ".pop(0)" };
                            match args.get(1) {
                                Some(d) => {
                                    t.push(self.raw("(", u));
                                    t.push(r.clone());
                                    t.push(self.raw(&format!("{pop} if len("), u));
                                    t.push(r);
                                    t.push(self.raw(") > 0 else (", u));
                                    t.extend(d.iter().cloned());
                                    t.push(self.raw("))", u));
                                }
                                None => {
                                    t.push(r);
                                    t.push(self.raw(pop, u));
                                }
                            }
                            i = c + 1;
                            continue;
                        }
                        _ => {}
                    }
                }
                // Any other use of a read-mode file (`for x in f`, `enumerate(f)`, `[l for l in f]`)
                // iterates its remaining lines.
                if mode == FileMode::Read && u.k == K::Name && u.text == name && !after_dot && !old.get(i + 1).is_some_and(|d| d.is(".") || d.is("=")) {
                    let r = self.lines_of(u);
                    t.extend(r);
                    i += 1;
                    continue;
                }
                t.push(u.clone());
                i += 1;
            }
        });
    }

    /// The rest of a read-mode file as one str (consumes it).
    fn read_all(&mut self, f: &Tok) -> Toks {
        vec![self.raw("\"\".join([", f), f.clone(), self.raw(".pop() for __py_i in range(len(", f), f.clone(), self.raw("))])", f)]
    }
    /// The rest of a read-mode file as a list of lines (consumes it).
    fn lines_of(&mut self, f: &Tok) -> Toks {
        vec![self.raw("[", f), f.clone(), self.raw(".pop() for __py_i in range(len(", f), f.clone(), self.raw("))]", f)]
    }

    /// `open(p).read()` / `.readlines()` and `json.load(open(p))` outside a `with`.
    fn open_reads(&mut self, toks: &mut Toks) {
        if !toks.iter().any(|t| is_kw(t, "open")) || self.imported.contains_key("open") {
            return;
        }
        let old = std::mem::take(toks);
        let mut i = 0;
        while i < old.len() {
            let u = &old[i];
            let plain = u.k == K::Name && u.text == "open" && !(i > 0 && old[i - 1].is(".")) && old.get(i + 1).is_some_and(|p| p.is("("));
            if plain {
                if let Some(c) = matching(&old, i + 1) {
                    let args = split_top(&old[i + 2..c], ",");
                    let read_mode = args.len() == 1 || args.get(1).is_some_and(|m| m.len() == 1 && m[0].k == K::Str && m[0].text.trim_matches(|c| c == '"' || c == '\'').trim_end_matches('t') == "r");
                    let method = old.get(c + 1).is_some_and(|d| d.is(".")) && old.get(c + 3).is_some_and(|p| p.is("(")) && old.get(c + 4).is_some_and(|p| p.is(")"));
                    let m = if method { old[c + 2].text.as_str() } else { "" };
                    if read_mode && !args[0].is_empty() && matches!(m, "read" | "readlines") {
                        toks.push(self.raw("read_file(", u));
                        toks.extend(args[0].iter().cloned());
                        toks.push(self.raw(if m == "read" { ")" } else { ").splitlines(True)" }, u));
                        i = c + 5;
                        continue;
                    }
                    // json.load(open(p)): json.load takes the path.
                    let in_load = i >= 4 && old[i - 1].is("(") && old.get(c + 1).is_some_and(|p| p.is(")")) && self.callee(&old, i - 4).is_some_and(|(q, _)| q == "json.load");
                    if read_mode && !args[0].is_empty() && in_load {
                        toks.extend(args[0].iter().cloned());
                        i = c + 1;
                        continue;
                    }
                }
            }
            toks.push(u.clone());
            i += 1;
        }
    }

    // -----------------------------------------------------------------------------------------
    // defaultdict / Counter

    /// In one scope: `d = defaultdict(list)` is a plain dict whose reads `d[k]` become
    /// `d.setdefault(k, [])`; `c = Counter(xs)` is a dict of counts whose reads are `c.get(k, 0)`.
    fn dict_scope(&mut self, body: &mut Body) {
        let mut defaults: HashMap<String, Option<Toks>> = HashMap::default();
        each_toks(body, &mut |t, slot| {
            if slot != Slot::Stmt || t.len() < 4 || t[0].k != K::Name {
                return;
            }
            let eq = if t[1].is("=") {
                2
            } else if t[1].is(":") {
                match t.iter().position(|u| u.is("=")) {
                    Some(k) => k + 1,
                    None => return,
                }
            } else {
                return;
            };
            let Some((q, open)) = self.callee(t, eq) else { return };
            let Some(close) = matching(t, open) else { return };
            if close + 1 != t.len() {
                return;
            }
            match q.as_str() {
                "collections.Counter" => {
                    defaults.insert(t[0].text.clone(), None);
                }
                "collections.defaultdict" => {
                    let arg = &t[open + 1..close];
                    let at = t[open].clone();
                    let d: Toks = match arg {
                        [] | [_] if arg.first().is_none_or(|a| a.is("None")) => vec![self.raw("None", &at)],
                        [a] if a.k == K::Name => match a.text.as_str() {
                            "int" => vec![self.raw("0", a)],
                            "float" => vec![self.raw("0.0", a)],
                            "str" => vec![self.raw("\"\"", a)],
                            "bool" => vec![self.raw("False", a)],
                            "list" => vec![self.raw("[]", a)],
                            "dict" => vec![self.raw("{}", a)],
                            "set" => vec![self.raw("set()", a)],
                            _ => vec![a.clone(), self.raw("()", a)],
                        },
                        [l, rest @ ..] if l.is("lambda") && rest.first().is_some_and(|c| c.is(":")) => rest[1..].to_vec(),
                        _ => return,
                    };
                    defaults.insert(t[0].text.clone(), Some(d));
                    let lb = self.synth(K::Op, "{", &at);
                    let rb = self.synth(K::Op, "}", &at);
                    t.truncate(eq);
                    t.push(lb);
                    t.push(rb);
                }
                _ => {}
            }
        });
        if defaults.is_empty() {
            return;
        }
        self.dict_places(body, &defaults);
        each_toks(body, &mut |t, slot| {
            if !t.iter().any(|u| u.k == K::Name && defaults.contains_key(&u.text)) || t.first().is_some_and(|u| is_kw(u, "del")) {
                return;
            }
            if slot == Slot::Stmt {
                match classify(t) {
                    // d[k] += v  ->  d[k] = d.setdefault(k, 0) + (v)
                    Simple::AugAssign { target, op, value } if target.len() >= 4 && target[0].k == K::Name && defaults.contains_key(&target[0].text) && target[1].is("[") && matching(&target, 1) == Some(target.len() - 1) => {
                        let at = op.clone();
                        let idx = self.dict_reads(&target[2..target.len() - 1], &defaults);
                        let mut out = target.clone();
                        out.push(self.synth(K::Op, "=", &at));
                        out.extend(self.dict_read(&target[0], idx, &defaults));
                        out.push(self.raw(&format!("{} (", op.text.trim_end_matches('=')), &at));
                        out.extend(self.dict_reads(&value, &defaults));
                        out.push(self.raw(")", &at));
                        *t = out;
                        return;
                    }
                    // d[k] = v keeps its target; the value (and nested reads) are rewritten.
                    Simple::Assign { .. } => {
                        let eqs = top_op(t, "=");
                        let last = *eqs.last().unwrap();
                        let mut out = Vec::new();
                        for piece in cut(&t[..last], &eqs[..eqs.len() - 1]) {
                            if !out.is_empty() {
                                out.push(self.synth(K::Op, "=", &t[last]));
                            }
                            let direct = piece.len() >= 4 && piece[0].k == K::Name && defaults.contains_key(&piece[0].text) && piece[1].is("[") && matching(piece, 1) == Some(piece.len() - 1);
                            if direct {
                                out.push(piece[0].clone());
                                out.push(piece[1].clone());
                                out.extend(self.dict_reads(&piece[2..piece.len() - 1], &defaults));
                                out.push(piece[piece.len() - 1].clone());
                            } else {
                                out.extend(self.dict_reads(piece, &defaults));
                            }
                        }
                        out.push(t[last].clone());
                        out.extend(self.dict_reads(&t[last + 1..], &defaults));
                        *t = out;
                        return;
                    }
                    _ => {}
                }
            }
            *t = self.dict_reads(t, &defaults);
        });
    }

    /// `d[k].append(x)` / `d[k][j] = v` on a defaultdict change the stored value in place:
    /// `d.setdefault(k, default)` runs first and the statement keeps `d[k]` (a setdefault
    /// result would be a copy, since ptl containers are values).
    fn dict_places(&mut self, b: &mut Body, defaults: &HashMap<String, Option<Toks>>) {
        let stmts = std::mem::take(&mut b.stmts);
        for mut s in stmts {
            match &mut s.node {
                Node::Simple(t) if !t[0].is("del") && !t.iter().any(|u| is_kw(u, "for") || is_kw(u, "lambda")) => {
                    let mut i = 0;
                    while i < t.len() {
                        let u = &t[i];
                        let place = u.k == K::Name
                            && defaults.get(&u.text).is_some_and(Option::is_some)
                            && !(i > 0 && t[i - 1].is("."))
                            && t.get(i + 1).is_some_and(|x| x.is("["));
                        if let (true, Some(c)) = (place, if place { matching(t, i + 1) } else { None }) {
                            if t.get(c + 1).is_some_and(|x| x.is(".") || x.is("[")) && top_op(&t[i + 2..c], ":").is_empty() {
                                let idx = self.dict_reads(&t[i + 2..c], defaults);
                                let mut pre = vec![u.clone(), self.raw(".setdefault(", u)];
                                pre.extend(idx);
                                pre.push(self.raw(",", u));
                                pre.extend(defaults[&u.text].clone().unwrap());
                                pre.push(self.raw(")", u));
                                let st = self.simple_stmt(pre);
                                b.stmts.push(st);
                                // Keep this `d[k]`: mark its name so the read rewrite skips it.
                                t[i].synth = true;
                                t[i].k = K::Raw;
                            }
                            i = c + 1;
                            continue;
                        }
                        i += 1;
                    }
                }
                Node::If { arms, otherwise } => {
                    for (_, _, body) in arms {
                        self.dict_places(body, defaults);
                    }
                    if let Some((_, body)) = otherwise {
                        self.dict_places(body, defaults);
                    }
                }
                Node::While { body, .. } | Node::For { body, .. } | Node::With { body, .. } => self.dict_places(body, defaults),
                Node::Try { body, handlers, orelse, finally } => {
                    self.dict_places(body, defaults);
                    for h in handlers {
                        self.dict_places(&mut h.body, defaults);
                    }
                    for b in [orelse, finally].into_iter().flatten() {
                        self.dict_places(b, defaults);
                    }
                }
                _ => {}
            }
            b.stmts.push(s);
        }
    }

    fn dict_read(&mut self, d: &Tok, idx: Toks, defaults: &HashMap<String, Option<Toks>>) -> Toks {
        let mut out = vec![d.clone()];
        match defaults.get(&d.text) {
            Some(Some(default)) => {
                out.push(self.raw(".setdefault(", d));
                out.extend(idx);
                out.push(self.raw(",", d));
                out.extend(default.iter().cloned());
                out.push(self.raw(")", d));
            }
            _ => {
                out.push(self.raw(".get(", d));
                out.extend(idx);
                out.push(self.raw(", 0)", d));
            }
        }
        out
    }

    fn dict_reads(&mut self, toks: &[Tok], defaults: &HashMap<String, Option<Toks>>) -> Toks {
        let mut out = Vec::new();
        let mut i = 0;
        while i < toks.len() {
            let u = &toks[i];
            if u.k == K::Name && defaults.contains_key(&u.text) && !(i > 0 && toks[i - 1].is(".")) && toks.get(i + 1).is_some_and(|b| b.is("[")) {
                if let Some(c) = matching(toks, i + 1) {
                    if top_op(&toks[i + 2..c], ":").is_empty() {
                        let idx = self.dict_reads(&toks[i + 2..c], defaults);
                        let r = self.dict_read(u, idx, defaults);
                        out.extend(r);
                        i = c + 1;
                        continue;
                    }
                }
            }
            out.push(u.clone());
            i += 1;
        }
        out
    }

    // -----------------------------------------------------------------------------------------
    // value `or` / `and`

    /// A simple statement: its values get Python's value-returning `or`/`and`.
    fn bool_stmt(&mut self, t: &Toks) -> Toks {
        if !t.iter().any(|u| is_kw(u, "or") || is_kw(u, "and")) {
            return t.clone();
        }
        let w = t[0].name().unwrap_or("");
        match w {
            "return" | "raise" => {
                let mut out = vec![t[0].clone()];
                out.extend(self.xform(&t[1..], false));
                return out;
            }
            "assert" => {
                let mut out = vec![t[0].clone()];
                let commas = top_op(&t[1..], ",");
                let parts = cut(&t[1..], &commas);
                out.extend(self.xform(parts[0], true));
                if parts.len() > 1 {
                    out.push(t[1 + commas[0]].clone());
                    out.extend(self.xform(&t[2 + commas[0]..], false));
                }
                return out;
            }
            "del" | "import" | "from" | "global" | "nonlocal" | "pass" | "break" | "continue" => return t.clone(),
            _ => {}
        }
        match classify(t) {
            Simple::Assign { .. } => {
                let last = *top_op(t, "=").last().unwrap();
                let mut out = t[..=last].to_vec();
                out.extend(self.xform(&t[last + 1..], false));
                out
            }
            Simple::AugAssign { target, op, value } => {
                let mut out = target;
                out.push(op);
                out.extend(self.xform(&value, false));
                out
            }
            Simple::Declare { .. } => t.clone(),
            Simple::Other => self.xform(t, false),
        }
    }

    /// Parameter lists: default values are values.
    fn args_x(&mut self, params: &Toks) -> Toks {
        if !params.iter().any(|u| is_kw(u, "or") || is_kw(u, "and")) {
            return params.clone();
        }
        let commas = top_op(params, ",");
        self.join_pieces(params, &commas, |this, p| match top_op(p, "=").first() {
            Some(&eq) => {
                let mut out = p[..=eq].to_vec();
                out.extend(this.xform(&p[eq + 1..], false));
                out
            }
            None => p.to_vec(),
        })
    }

    /// Lower an expression. In a condition (`cond`), `or`/`and` stay boolean (and keep the
    /// typed fast path); as a value, `a or b` is `a` when `a` is truthy, else `b`, and `b` is
    /// evaluated only when needed (the same for `and`).
    fn xform(&mut self, toks: &[Tok], cond: bool) -> Toks {
        if toks.is_empty() || !toks.iter().any(|u| is_kw(u, "or") || is_kw(u, "and")) {
            return toks.to_vec();
        }
        let commas = top_op(toks, ",");
        if !commas.is_empty() {
            return self.join_pieces(toks, &commas, |this, p| this.xform(p, false));
        }
        if is_kw(&toks[0], "lambda") {
            // The parameter list ends at the first depth-0 `:`.
            let mut depth = 0i32;
            for (k, u) in toks.iter().enumerate() {
                if opens(u) {
                    depth += 1;
                } else if closes(u) {
                    depth -= 1;
                } else if depth == 0 && u.k == K::Op && u.text == ":" {
                    let mut out = toks[..=k].to_vec();
                    out.extend(self.xform(&toks[k + 1..], false));
                    return out;
                }
            }
            return toks.to_vec();
        }
        let ifs = top_kw(toks, "if");
        if let Some(&i) = ifs.first().filter(|&&i| i > 0) {
            if let Some(j) = top_kw(&toks[i..], "else").first().map(|j| j + i) {
                let mut out = self.xform(&toks[..i], cond);
                out.push(toks[i].clone());
                out.extend(self.xform(&toks[i + 1..j], true));
                out.push(toks[j].clone());
                out.extend(self.xform(&toks[j + 1..], cond));
                return out;
            }
        }
        for op in ["or", "and"] {
            let at = top_kw(toks, op);
            if at.is_empty() {
                continue;
            }
            let parts = cut(toks, &at);
            if cond || parts.iter().all(|p| bool_shaped(p, &self.bool_fns)) {
                return self.join_pieces(toks, &at, |this, p| this.xform(p, true));
            }
            let first = toks[at[0]].clone();
            return self.chain(&parts, op == "or", &first);
        }
        if is_kw(&toks[0], "not") {
            let mut out = vec![toks[0].clone()];
            out.extend(self.xform(&toks[1..], true));
            return out;
        }
        self.atoms(toks, cond)
    }

    fn join_pieces(&mut self, toks: &[Tok], at: &[usize], mut f: impl FnMut(&mut Self, &[Tok]) -> Toks) -> Toks {
        let mut out = Vec::new();
        for (k, p) in cut(toks, at).into_iter().enumerate() {
            if k > 0 {
                out.push(toks[at[k - 1]].clone());
            }
            out.extend(f(self, p));
        }
        out
    }

    /// `a or b or c` as nested conditionals that evaluate each operand once, left to right.
    fn chain(&mut self, parts: &[&[Tok]], or: bool, at: &Tok) -> Toks {
        let a = self.xform(parts[0], false);
        if parts.len() == 1 {
            return a;
        }
        let rest = self.chain(&parts[1..], or, at);
        let mut out = Vec::new();
        let simple = a.len() == 1 && a[0].k == K::Name && !PY_KEYWORDS.contains(&a[0].text.as_str());
        if simple {
            // (a if a is not None and bool(a) else (rest))   /   ((rest) if ... else a)
            let v = a[0].clone();
            out.push(self.raw("(", at));
            if or {
                out.push(v.clone());
            } else {
                out.push(self.raw("(", at));
                out.extend(rest.iter().cloned());
                out.push(self.raw(")", at));
            }
            out.push(self.raw("if", at));
            out.push(v.clone());
            out.push(self.raw("is not None and bool(", at));
            out.push(v.clone());
            out.push(self.raw(") else (", at));
            if or {
                out.extend(rest);
            } else {
                out.push(v);
            }
            out.push(self.raw("))", at));
            return out;
        }
        self.files += 1;
        let v = format!("__py_v{}", self.files);
        let truthy = format!("{v} is not None and bool({v})");
        let (pre, mid) = if or {
            (format!("(lambda {v}: {v} if {truthy} else ("), "))(".to_string())
        } else {
            (format!("(lambda {v}: ("), format!(") if {truthy} else {v})("))
        };
        out.push(self.raw(&pre, at));
        out.extend(rest);
        out.push(self.raw(&mid, at));
        out.extend(a);
        out.push(self.raw(")", at));
        out
    }

    fn atoms(&mut self, toks: &[Tok], cond: bool) -> Toks {
        let mut out = Vec::new();
        let mut i = 0;
        while i < toks.len() {
            let t = &toks[i];
            if opens(t) {
                if let Some(m) = matching(toks, i) {
                    let inner = &toks[i + 1..m];
                    let prev = i.checked_sub(1).map(|k| &toks[k]);
                    let callish = prev.is_some_and(|p| p.k == K::Name && !PY_KEYWORDS.contains(&p.text.as_str()) || p.is(")") || p.is("]") || p.k == K::Str);
                    let whole = i == 0 && m == toks.len() - 1;
                    let new = match t.text.as_str() {
                        "(" if callish => self.args(inner),
                        "[" if callish => {
                            let colons = top_op(inner, ":");
                            self.join_pieces(inner, &colons, |this, p| this.xform(p, false))
                        }
                        _ if has_top_for(inner) => self.comp(inner),
                        "(" => self.xform(inner, cond && whole),
                        "[" => self.xform(inner, false),
                        _ => self.items(inner),
                    };
                    out.push(t.clone());
                    out.extend(new);
                    out.push(toks[m].clone());
                    i = m + 1;
                    continue;
                }
            }
            out.push(t.clone());
            i += 1;
        }
        out
    }

    fn args(&mut self, inner: &[Tok]) -> Toks {
        let commas = top_op(inner, ",");
        self.join_pieces(inner, &commas, |this, p| {
            if p.len() >= 2 && p[0].k == K::Name && p[1].is("=") {
                let mut out = p[..2].to_vec();
                out.extend(this.xform(&p[2..], false));
                out
            } else if p.first().is_some_and(|u| u.is("*") || u.is("**")) {
                let mut out = vec![p[0].clone()];
                out.extend(this.xform(&p[1..], false));
                out
            } else if has_top_for(p) {
                this.comp(p)
            } else {
                this.xform(p, false)
            }
        })
    }

    /// Dict/set display items.
    fn items(&mut self, inner: &[Tok]) -> Toks {
        let commas = top_op(inner, ",");
        self.join_pieces(inner, &commas, |this, p| this.item(p))
    }

    fn item(&mut self, p: &[Tok]) -> Toks {
        if p.first().is_some_and(|u| u.is("**")) {
            let mut out = vec![p[0].clone()];
            out.extend(self.xform(&p[1..], false));
            return out;
        }
        match top_op(p, ":").first() {
            Some(&c) => {
                let mut out = self.xform(&p[..c], false);
                out.push(p[c].clone());
                out.extend(self.xform(&p[c + 1..], false));
                out
            }
            None => self.xform(p, false),
        }
    }

    /// `elt for x in xs if c ...`: the element and iterables are values, filters conditions.
    fn comp(&mut self, inner: &[Tok]) -> Toks {
        let fors = top_kw(inner, "for");
        let f0 = fors[0];
        let mut out = self.item(&inner[..f0]);
        let mut bounds: Vec<usize> = top_kw(inner, "for").into_iter().chain(top_kw(inner, "if").into_iter().filter(|&k| k > f0)).collect();
        bounds.sort_unstable();
        for (k, &b) in bounds.iter().enumerate() {
            let end = bounds.get(k + 1).copied().unwrap_or(inner.len());
            let clause = &inner[b..end];
            if is_kw(&clause[0], "if") {
                out.push(clause[0].clone());
                out.extend(self.xform(&clause[1..], true));
            } else {
                match clause.iter().position(|u| is_kw(u, "in")) {
                    Some(k) => {
                        out.extend(clause[..=k].iter().cloned());
                        out.extend(self.xform(&clause[k + 1..], false));
                    }
                    None => out.extend(clause.iter().cloned()),
                }
            }
        }
        out
    }
}

/// A nested def lifted to the top level.
struct Hoisted {
    new: String,
    caps: Vec<String>,
    params: Vec<String>,
    muts: Vec<String>,
}

/// Every path through the body ends in `return` (so no fall-through return is needed).
fn always_returns(b: &Body) -> bool {
    match b.stmts.last().map(|s| &s.node) {
        Some(Node::Simple(t)) => t[0].is("return") || t[0].is("raise"),
        Some(Node::If { arms, otherwise: Some((_, e)) }) => arms.iter().all(|(_, _, b)| always_returns(b)) && always_returns(e),
        _ => false,
    }
}

/// Names a body changes in place (`xs.append(...)`, `d[k] = v`), including in nested defs.
fn deep_mutated(b: &Body) -> HashSet<String> {
    let mut out = HashSet::default();
    mutated_roots(b, &mut out);
    fn nested(b: &Body, out: &mut HashSet<String>) {
        for s in &b.stmts {
            if let Node::Def { params, body, .. } = &s.node {
                let mut locals: HashSet<String> = param_names(params).into_iter().collect();
                locals.extend(scope_binds(body));
                out.extend(deep_mutated(body).into_iter().filter(|n| !locals.contains(n)));
            }
            for (body, _) in bodies(s) {
                nested(body, out);
            }
        }
    }
    nested(b, &mut out);
    out
}

fn def_name(s: &Stmt) -> Option<String> {
    match &s.node {
        Node::Def { name, .. } => Some(name.text.clone()),
        _ => None,
    }
}

/// Parameter names of a `def` parameter list (`*args`/`**kw` names included).
fn param_names(params: &[Tok]) -> Vec<String> {
    split_top(params, ",")
        .iter()
        .filter_map(|p| p.iter().find(|t| t.k == K::Name).map(|t| t.text.clone()))
        .collect()
}

/// Names a body binds (nested blocks too; a nested def binds its name, not its locals).
fn scope_binds(b: &Body) -> HashSet<String> {
    let mut out = HashSet::default();
    for s in &b.stmts {
        out.extend(facts(s).binds.iter().cloned());
        if let Node::Def { name, .. } = &s.node {
            out.insert(name.text.clone());
        }
        for (body, bind) in bodies(s) {
            out.extend(bind);
            out.extend(scope_binds(body));
        }
    }
    out
}

/// Free names a body reads, including the reads of defs nested in it.
fn deep_reads(b: &Body) -> HashSet<String> {
    let mut out = HashSet::default();
    collect_reads(b, &mut out);
    fn nested(b: &Body, out: &mut HashSet<String>) {
        for s in &b.stmts {
            if let Node::Def { params, body, .. } = &s.node {
                let mut locals: HashSet<String> = param_names(params).into_iter().collect();
                locals.extend(scope_binds(body));
                out.extend(deep_reads(body).into_iter().filter(|n| !locals.contains(n)));
            }
            for (body, _) in bodies(s) {
                nested(body, out);
            }
        }
    }
    nested(b, &mut out);
    out
}

/// Move the defs nested in a body (at any block depth) out of it, in source order.
fn extract_defs(b: &mut Body, out: &mut Vec<Stmt>) {
    let stmts = std::mem::take(&mut b.stmts);
    for mut s in stmts {
        if matches!(s.node, Node::Def { .. }) {
            out.push(s);
            continue;
        }
        match &mut s.node {
            Node::If { arms, otherwise } => {
                for (_, _, body) in arms {
                    extract_defs(body, out);
                }
                if let Some((_, body)) = otherwise {
                    extract_defs(body, out);
                }
            }
            Node::While { body, .. } | Node::For { body, .. } | Node::With { body, .. } => extract_defs(body, out),
            Node::Try { body, handlers, orelse, finally } => {
                extract_defs(body, out);
                for h in handlers {
                    extract_defs(&mut h.body, out);
                }
                for b in [orelse, finally].into_iter().flatten() {
                    extract_defs(b, out);
                }
            }
            Node::Simple(_) | Node::Def { .. } | Node::Record { .. } => {}
        }
        b.stmts.push(s);
    }
}

// =============================================================================================
// classes
//
// `class C:` with `__init__` and methods becomes a Yukon record `C` (every field has a default,
// so `C()` is an empty object) plus top-level functions: `__init_C(args) -> C` builds one, and
// `C__m(self: C, args)` is a method. ptl records are values, so a method that changes `self`
// returns the new object (`-> C`, or `-> tuple[C, T]` with its result) and the call site writes
// it back: `c.inc(5)` is `c = Counter__inc(c, 5)`, and `x = c.inc(5)` evaluates the call into
// a temporary first. `b = a` stays a copy, as with every ptl value.

/// Functions that change their first argument in place (`heapq.heappush(self.h, x)`).
const INPLACE_FNS: &[&str] = &["heapify", "heappush", "heappop", "heappushpop", "heapreplace", "insort", "insort_left", "insort_right"];

/// One field of a lowered class: its annotation and default as Yukon text.
#[derive(Debug, Clone)]
struct FieldSpec {
    name: String,
    ann: String,
    default: Option<Toks>,
    default_text: String,
    /// The annotation was inferred from an `int` value (it may widen to `float`).
    inferred_int: bool,
}

/// Where a token list sits, for calls that must run before their statement.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ctx {
    /// A simple statement: calls may run first, and a lone call may become an assignment.
    Stmt,
    /// An `if` condition or `for` iterable: calls may run first.
    Pre,
    /// An `elif` or `while` condition or a default value: nothing may run first.
    NoPre,
}

/// Read-only [`each_toks`].
fn walk_toks(b: &Body, f: &mut dyn FnMut(&Toks, Slot)) {
    for s in &b.stmts {
        match &s.node {
            Node::Simple(t) => f(t, Slot::Stmt),
            Node::If { arms, otherwise } => {
                for (_, c, body) in arms {
                    f(c, Slot::Cond);
                    walk_toks(body, f);
                }
                if let Some((_, body)) = otherwise {
                    walk_toks(body, f);
                }
            }
            Node::While { cond, body } => {
                f(cond, Slot::Cond);
                walk_toks(body, f);
            }
            Node::For { iter, body, .. } => {
                f(iter, Slot::Iter);
                walk_toks(body, f);
            }
            Node::Try { body, handlers, orelse, finally } => {
                walk_toks(body, f);
                for h in handlers {
                    walk_toks(&h.body, f);
                }
                for b in [orelse, finally].into_iter().flatten() {
                    walk_toks(b, f);
                }
            }
            Node::With { items, body } => {
                for it in items {
                    f(&it.path, Slot::Stmt);
                }
                walk_toks(body, f);
            }
            Node::Def { .. } | Node::Record { .. } => {}
        }
    }
}

/// The index of the `(`/`[`/`{` that the closer at `close` matches.
fn matching_back(toks: &[Tok], close: usize) -> Option<usize> {
    let mut depth = 0i32;
    for i in (0..=close).rev() {
        let t = &toks[i];
        if closes(t) {
            depth += 1;
        } else if opens(t) {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

/// Where the primary expression that ends `toks` starts (`a.b[i](x)` in `y = a.b[i](x)`).
fn primary_start(toks: &[Tok]) -> usize {
    let mut j = toks.len();
    loop {
        let Some(t) = j.checked_sub(1).map(|k| &toks[k]) else { return 0 };
        if closes(t) {
            let Some(o) = matching_back(toks, j - 1) else { return j };
            j = o;
            let trailer = !t.is("}") && o > 0 && {
                let p = &toks[o - 1];
                (p.k == K::Name && !PY_KEYWORDS.contains(&p.text.as_str())) || p.k == K::Raw || p.k == K::Str || p.is(")") || p.is("]")
            };
            if !trailer {
                return j;
            }
            continue;
        }
        let atom = match t.k {
            K::Name => !PY_KEYWORDS.contains(&t.text.as_str()) || matches!(t.text.as_str(), "None" | "True" | "False"),
            K::Raw | K::Str | K::Num => true,
            K::Op => false,
        };
        if !atom {
            return j;
        }
        j -= 1;
        if j > 0 && toks[j - 1].is(".") {
            j -= 1;
            continue;
        }
        return j;
    }
}

/// `name`, `name.field`, `name[i].field`, ...: an expression a value can be written back to.
fn is_place(t: &[Tok]) -> bool {
    let Some(first) = t.first() else { return false };
    if first.k != K::Name || PY_KEYWORDS.contains(&first.text.as_str()) {
        return false;
    }
    let mut i = 1;
    while i < t.len() {
        if t[i].is(".") && t.get(i + 1).is_some_and(|u| u.k == K::Name) {
            i += 2;
        } else if t[i].is("[") {
            let Some(c) = matching(t, i) else { return false };
            if t[i + 1..c].iter().any(|u| u.is("(")) {
                return false;
            }
            i = c + 1;
        } else {
            return false;
        }
    }
    true
}

/// A type annotation as Yukon text (`List[int]` is `list[int]`, `"Counter"` is `Counter`).
fn ann_text(toks: &[Tok]) -> String {
    let mut s = String::new();
    for (i, t) in toks.iter().enumerate() {
        let mut text = t.text.clone();
        if t.k == K::Str {
            text = text.trim_matches(|c| c == '"' || c == '\'').to_string();
        } else if t.k == K::Name && toks.get(i + 1).is_some_and(|u| u.is("[")) {
            if let Some(l) = typing_alias(&text) {
                text = l.into();
            }
        }
        if t.is("|") {
            s.push_str(" | ");
            continue;
        }
        s.push_str(&text);
        if t.is(",") {
            s.push(' ');
        }
    }
    s.trim().to_string()
}

/// The type of a literal-looking value (`0` int, `""` str, `[]` list[Any], ...).
fn guess_type(v: &[Tok]) -> Option<String> {
    Some(
        match guess_value(v)?.as_str() {
            "0" => "int",
            "0.0" => "float",
            "\"\"" => "str",
            "False" => "bool",
            "[]" => "list[Any]",
            "{}" => "dict[Any, Any]",
            "set()" => "set[Any]",
            _ => return None,
        }
        .to_string(),
    )
}

/// Whether a value expression is float-valued by its look (`0.5`, `x / 2`, `float(s)`).
fn floatish(v: &[Tok]) -> bool {
    v.iter().any(|t| {
        (t.k == K::Num && {
            let s = t.text.to_ascii_lowercase();
            !s.starts_with("0x") && (s.contains('.') || s.contains('e'))
        }) || t.is("/")
            || t.is("float")
    })
}

/// Whether `body` has a `return <value>` (not `return` / `return None`).
fn returns_value(body: &Body) -> bool {
    let mut found = false;
    walk_toks(body, &mut |t, slot| {
        if slot == Slot::Stmt && t[0].is("return") && !(t.len() == 1 || t.len() == 2 && t[1].is("None")) {
            found = true;
        }
    });
    found
}

/// The first parameter's name (`self`) and the tokens after it.
fn split_self(params: &[Tok]) -> Option<(Tok, Toks)> {
    let parts = split_top(params, ",");
    let first = parts.first()?.first()?.clone();
    if first.k != K::Name || first.is("*") {
        return None;
    }
    let comma = params.iter().enumerate().scan(0i32, |d, (i, t)| {
        if opens(t) {
            *d += 1;
        } else if closes(t) {
            *d -= 1;
        }
        Some((i, *d, t.is(",")))
    });
    let rest = match comma.into_iter().find(|(_, d, c)| *d == 0 && *c) {
        Some((i, _, _)) => params[i + 1..].to_vec(),
        None => vec![],
    };
    Some((first, rest))
}

fn builtin_method(m: &str) -> bool {
    ["str", "list", "dict", "set", "tuple", "tensor"].iter().any(|r| ptl_rt::builtins::lookup(r, m).is_some())
}

impl Program {
    /// Turn every parsed class with methods into a record and functions (see above).
    fn lower_classes(&mut self, mut defs: HashMap<usize, ClassDef>) {
        if defs.is_empty() {
            return;
        }
        let ids: Vec<usize> = self.body.stmts.iter().filter(|s| defs.contains_key(&s.id)).map(|s| s.id).collect();
        // Every class this program can see, so fields and methods can name each other.
        let mut names: HashSet<String> = self.classes.iter().map(|c| c.name.clone()).collect();
        names.extend(ids.iter().map(|id| defs[id].name.text.clone()));
        let mut specs: HashMap<usize, Vec<FieldSpec>> = HashMap::default();
        for id in &ids {
            let c = &defs[id];
            let fields = self.class_fields(c, &names);
            let methods = c
                .methods
                .iter()
                .filter_map(|(st, m)| {
                    let n = def_name(m)?;
                    (n != "__init__").then(|| (n, if *st { MethodKind::Static } else { MethodKind::Plain }))
                })
                .collect();
            let init = c.methods.iter().any(|(_, m)| def_name(m).as_deref() == Some("__init__"));
            let class = PyClass { name: c.name.text.clone(), init, fields: fields.iter().map(|f| (f.name.clone(), f.ann.clone())).collect(), methods };
            self.classes.retain(|k| k.name != class.name);
            self.classes.push(class);
            specs.insert(*id, fields);
        }
        // Which methods change `self` (directly, or through a method that does).
        loop {
            let mut changed = false;
            for id in &ids {
                let c = &defs[id];
                let cname = c.name.text.clone();
                for (st, m) in &c.methods {
                    let Node::Def { name, params, body, .. } = &m.node else { continue };
                    if *st || name.text == "__init__" {
                        continue;
                    }
                    let Some((sname, _)) = split_self(params) else { continue };
                    let own = self.classes.iter().find(|k| k.name == cname).cloned().unwrap();
                    if own.method(&name.text) != Some(MethodKind::Plain) || !self.mutates_self(body, &sname.text, &own) {
                        continue;
                    }
                    let kind = if returns_value(body) { MethodKind::MutatesValue } else { MethodKind::Mutates };
                    let k = self.classes.iter_mut().find(|k| k.name == cname).unwrap();
                    for (n, mk) in &mut k.methods {
                        if *n == name.text {
                            *mk = kind;
                        }
                    }
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        // Emit.
        let stmts = std::mem::take(&mut self.body.stmts);
        for s in stmts {
            let Some(c) = defs.remove(&s.id) else {
                self.body.stmts.push(s);
                continue;
            };
            let cname = c.name.text.clone();
            let class = self.classes.iter().find(|k| k.name == cname).cloned().unwrap();
            let at = c.head.clone();
            let mut fields = Vec::new();
            for f in specs.remove(&s.id).unwrap_or_default() {
                let mut t = vec![self.raw(&f.name, &at), self.raw(&format!(": {} =", f.ann), &at)];
                match f.default {
                    Some(d) => t.extend(d),
                    None => t.push(self.raw(&f.default_text, &at)),
                }
                fields.push(t);
            }
            self.body.stmts.push(Stmt { id: s.id, head: s.head.clone(), node: Node::Record { name: c.name.clone(), fields }, memo: Memo::default() });
            for (st, m) in c.methods {
                let lowered = self.lower_method(&class, &names, st, m);
                if let Some(m) = lowered {
                    self.body.stmts.push(m);
                }
            }
        }
    }

    /// The fields of a class: class-level declarations first, then each `self.x = ...` in its
    /// methods (`__init__` first), typed from annotations, parameters or the value's look.
    fn class_fields(&mut self, c: &ClassDef, classes: &HashSet<String>) -> Vec<FieldSpec> {
        let mut out: Vec<FieldSpec> = Vec::new();
        let at = c.head.clone();
        let typed = |ann: String| -> (String, String) {
            let ann = ann.trim().to_string();
            if let Some(z) = zero(&ann) {
                return (ann, z.to_string());
            }
            if ann == "Any" || ann.starts_with("Optional") || ann.split('|').any(|p| p.trim() == "None") {
                return (ann, "None".into());
            }
            if classes.contains(&ann) {
                return (ann.clone(), format!("{ann}()"));
            }
            ("Any".into(), "None".into())
        };
        for t in &c.fields {
            match classify(t) {
                Simple::Declare { target, ann } => {
                    let (ann, d) = typed(ann_text(&ann));
                    out.push(FieldSpec { name: target.text.clone(), ann, default: None, default_text: d, inferred_int: false });
                }
                Simple::Assign { targets, ann, value } if targets.len() == 1 && targets[0].len() == 1 => {
                    let name = targets[0][0].text.clone();
                    let (ann, inferred) = match ann {
                        Some(a) => (typed(ann_text(&a)).0, false),
                        None => match guess_type(&value) {
                            Some(t) => (t.clone(), t == "int"),
                            None => ("Any".to_string(), false),
                        },
                    };
                    out.push(FieldSpec { name, ann, default: Some(value), default_text: String::new(), inferred_int: inferred });
                }
                _ => {
                    let msg = "a class field is `name: type`, `name: type = value` or `name = value`";
                    self.pass_diags.push(Diag::new("E126", msg).at(Span::new(&self.file, t[0].line as usize, t[0].col as usize, t[0].end_line as usize, t[0].end_col as usize)));
                }
            }
        }
        // `self.x = ...` in the methods, `__init__` first.
        let mut methods: Vec<&Stmt> = c.methods.iter().filter(|(st, _)| !st).map(|(_, m)| m).collect();
        methods.sort_by_key(|m| def_name(m).as_deref() != Some("__init__"));
        // Per field: whether some value written to it looks like a float.
        let mut floats: HashMap<String, bool> = HashMap::default();
        for m in methods {
            let Node::Def { params, body, .. } = &m.node else { continue };
            let Some((sname, _)) = split_self(params) else { continue };
            let mut param_info: HashMap<String, (Option<Toks>, Option<Toks>)> = HashMap::default();
            for p in split_top(params, ",").iter().skip(1) {
                let Some(n) = p.first().filter(|t| t.k == K::Name) else { continue };
                let ann = (p.len() > 2 && p[1].is(":")).then(|| {
                    let end = p.iter().position(|t| t.is("=")).unwrap_or(p.len());
                    p[2..end].to_vec()
                });
                let default = p.iter().position(|t| t.is("=")).map(|e| p[e + 1..].to_vec());
                param_info.insert(n.text.clone(), (ann, default));
            }
            let float_param = |v: &[Tok]| v.iter().any(|u| u.k == K::Name && param_info.get(&u.text).is_some_and(|(a, _)| a.as_ref().is_some_and(|a| ann_text(a) == "float")));
            walk_toks(body, &mut |t, slot| {
                if slot != Slot::Stmt {
                    return;
                }
                let is_field = |tg: &Toks| tg.len() == 3 && tg[0].text == sname.text && tg[0].k == K::Name && tg[1].is(".") && tg[2].k == K::Name;
                match classify(t) {
                    Simple::Assign { targets, ann, value } => {
                        for tg in targets.iter().filter(|tg| is_field(tg)) {
                            let f = tg[2].text.clone();
                            *floats.entry(f.clone()).or_default() |= floatish(&value) || float_param(&value);
                            if out.iter().any(|x| x.name == f) {
                                continue;
                            }
                            let from_param = (value.len() == 1 && value[0].k == K::Name).then(|| param_info.get(&value[0].text)).flatten();
                            let ctor = (value.len() >= 3 && value[0].k == K::Name && classes.contains(&value[0].text) && value[1].is("(") && matching(&value, 1) == Some(value.len() - 1)).then(|| value[0].text.clone());
                            let (ann, inferred) = if let Some(a) = &ann {
                                (typed(ann_text(a)).0, false)
                            } else if let Some((Some(a), _)) = from_param {
                                (typed(ann_text(a)).0, false)
                            } else if let Some((None, Some(d))) = from_param {
                                match guess_type(d) {
                                    Some(t) => (t.clone(), t == "int"),
                                    None => ("Any".into(), false),
                                }
                            } else if let Some(cl) = ctor {
                                (cl, false)
                            } else {
                                match guess_type(&value) {
                                    Some(t) => (t.clone(), t == "int"),
                                    None => ("Any".into(), false),
                                }
                            };
                            let (ann, d) = typed(ann);
                            out.push(FieldSpec { name: f, ann, default: None, default_text: d, inferred_int: inferred });
                        }
                    }
                    Simple::AugAssign { target, value, .. } if is_field(&target) => {
                        *floats.entry(target[2].text.clone()).or_default() |= floatish(&value) || float_param(&value);
                    }
                    _ => {}
                }
            });
        }
        for f in &mut out {
            if f.inferred_int && floats.get(&f.name).copied().unwrap_or(false) {
                f.ann = "float".into();
                f.default_text = "0.0".into();
                if let Some(d) = &mut f.default {
                    if d.len() == 1 && d[0].k == K::Num {
                        let text = format!("{}.0", d[0].text);
                        d[0] = self.raw(&text, &at);
                    }
                }
            }
        }
        out
    }

    /// Whether a method body changes its `self` (`self.x = ...`, `self.xs.append(...)`,
    /// `heapq.heappush(self.h, ...)`, or a call of a method that does).
    fn mutates_self(&self, body: &Body, sname: &str, own: &PyClass) -> bool {
        let mut found = false;
        let rooted = |t: &[Tok]| t.first().is_some_and(|f| f.k == K::Name && f.text == sname);
        walk_toks(body, &mut |t, slot| {
            if found {
                return;
            }
            if slot == Slot::Stmt {
                match classify(t) {
                    Simple::Assign { targets, .. } => {
                        if targets.iter().any(|tg| rooted(tg) && tg.len() > 1) {
                            found = true;
                        }
                    }
                    Simple::AugAssign { target, .. } if rooted(&target) && target.len() > 1 => found = true,
                    _ => {}
                }
                if t[0].is("del") && t.len() > 2 && t[1].text == sname {
                    found = true;
                }
            }
            for i in 0..t.len() {
                let u = &t[i];
                if u.k != K::Name || !t.get(i + 1).is_some_and(|p| p.is("(")) {
                    continue;
                }
                let m = u.text.as_str();
                if i > 0 && t[i - 1].is(".") {
                    let recv = &t[primary_start(&t[..i - 1])..i - 1];
                    if !rooted(recv) {
                        // `heapq.heappush(self.h, x)`
                        if INPLACE_FNS.contains(&m) && t.get(i + 2).is_some_and(|a| a.text == sname) {
                            found = true;
                        }
                        continue;
                    }
                    if recv.len() == 1 {
                        if matches!(own.method(m), Some(MethodKind::Mutates | MethodKind::MutatesValue)) {
                            found = true;
                        }
                    } else if MUTATORS.contains(&m)
                        || INPLACE_FNS.contains(&m)
                        || self.classes.iter().any(|c| matches!(c.method(m), Some(MethodKind::Mutates | MethodKind::MutatesValue)))
                    {
                        found = true;
                    }
                } else if INPLACE_FNS.contains(&m) && t.get(i + 2).is_some_and(|a| a.text == sname) {
                    found = true;
                }
            }
        });
        found
    }

    /// One method as a top-level function (None when it cannot be lowered; the error is
    /// recorded).
    fn lower_method(&mut self, class: &PyClass, classes: &HashSet<String>, is_static: bool, mut m: Stmt) -> Option<Stmt> {
        let at = m.head.clone();
        let cname = class.name.clone();
        let err = |this: &mut Program, t: &Tok, msg: &str, hint: &str| {
            this.pass_diags.push(Diag::new("E126", msg).at(Span::new(&this.file, t.line as usize, t.col as usize, t.end_line as usize, t.end_col as usize)).hint(hint));
        };
        let Node::Def { name, params, ret, body } = &mut m.node else { return None };
        // Quoted class names in annotations (`other: "Counter"`).
        for t in params.iter_mut().chain(ret.iter_mut()) {
            if t.k == K::Str {
                let inner = t.text.trim_matches(|c| c == '"' || c == '\'');
                if classes.contains(inner) {
                    t.text = inner.to_string();
                    t.k = K::Raw;
                }
            }
        }
        let mname = name.text.clone();
        if is_static {
            name.text = format!("{cname}__{mname}");
            return Some(m);
        }
        let Some((sname, rest)) = split_self(params) else {
            err(self, name, &format!("method `{mname}` needs a `self` parameter"), "add `self` as the first parameter, or mark it `@staticmethod`");
            return None;
        };
        let s = sname.text.clone();
        let kind = if mname == "__init__" { MethodKind::Mutates } else { class.method(&mname).unwrap_or(MethodKind::Plain) };
        if mname == "__init__" {
            name.text = format!("__init_{cname}");
            *params = rest;
            // self = C() first; every return gives the object.
            let mut first = vec![sname.clone()];
            first.push(self.synth(K::Op, "=", &at));
            first.push(self.raw(&format!("{cname}()"), &at));
            let st = self.simple_stmt(first);
            body.stmts.insert(0, st);
            *ret = vec![self.raw(&cname, &at)];
        } else {
            name.text = format!("{cname}__{mname}");
            let mut ps = vec![sname.clone(), self.raw(&format!(": {cname}"), &at)];
            if !rest.is_empty() {
                ps.push(self.synth(K::Op, ",", &at));
                ps.extend(rest);
            }
            *params = ps;
            match kind {
                MethodKind::Mutates => *ret = vec![self.raw(&cname, &at)],
                MethodKind::MutatesValue => {
                    let r = ann_text(ret);
                    *ret = if ret.is_empty() || r == "None" { vec![] } else { vec![self.raw(&format!("tuple[{cname}, {r}]"), &at)] };
                }
                _ => {}
            }
        }
        let new_name = name.text.clone();
        if matches!(kind, MethodKind::Mutates | MethodKind::MutatesValue) {
            let value = kind == MethodKind::MutatesValue;
            let falls_through = !always_returns(body);
            each_toks(body, &mut |t, slot| {
                if slot != Slot::Stmt || !t[0].is("return") {
                    return;
                }
                let r = t[0].clone();
                let bare = t.len() == 1 || t.len() == 2 && t[1].is("None");
                let mut out = vec![r.clone()];
                if !value {
                    out.push(self.synth(K::Name, &s, &r));
                } else if bare {
                    out.push(self.raw("(", &r));
                    out.push(self.synth(K::Name, &s, &r));
                    out.push(self.raw(", None)", &r));
                } else {
                    // Rewritten below: the value first (it may change `self`).
                    return;
                }
                *t = out;
            });
            if value {
                self.value_returns(body, &s);
            }
            if falls_through {
                let r = self.synth(K::Name, "return", &at);
                let mut tail = vec![r.clone()];
                if value {
                    tail.push(self.raw("(", &r));
                    tail.push(self.synth(K::Name, &s, &r));
                    tail.push(self.raw(", None)", &r));
                } else {
                    tail.push(self.synth(K::Name, &s, &r));
                }
                let st = self.simple_stmt(tail);
                body.stmts.push(st);
            }
        }
        self.method_of.insert(new_name, (cname, s));
        Some(m)
    }

    /// `return expr` -> `__py_rvN = expr` then `return (self, __py_rvN)`: the value is computed
    /// before the tuple takes `self`, since computing it may change `self`.
    fn value_returns(&mut self, b: &mut Body, sname: &str) {
        let stmts = std::mem::take(&mut b.stmts);
        for mut s in stmts {
            match &mut s.node {
                // (`return (self, None)` from a bare return starts with a synthesized `(`.)
                Node::Simple(t) if t[0].is("return") && t.len() > 1 && t[1].k != K::Raw && !(t.len() == 2 && t[1].is("None")) => {
                    let r = t[0].clone();
                    self.files += 1;
                    let v = format!("__py_rv{}", self.files);
                    let mut first = vec![self.synth(K::Name, &v, &r), self.synth(K::Op, "=", &r)];
                    first.extend(t[1..].iter().cloned());
                    b.stmts.push(self.simple_stmt(first));
                    let back = vec![r.clone(), self.raw("(", &r), self.synth(K::Name, sname, &r), self.raw(", ", &r), self.synth(K::Name, &v, &r), self.raw(")", &r)];
                    b.stmts.push(self.simple_stmt(back));
                    continue;
                }
                Node::If { arms, otherwise } => {
                    for (_, _, body) in arms {
                        self.value_returns(body, sname);
                    }
                    if let Some((_, body)) = otherwise {
                        self.value_returns(body, sname);
                    }
                }
                Node::While { body, .. } | Node::For { body, .. } | Node::With { body, .. } => self.value_returns(body, sname),
                Node::Try { body, handlers, orelse, finally } => {
                    self.value_returns(body, sname);
                    for h in handlers {
                        self.value_returns(&mut h.body, sname);
                    }
                    for b in [orelse, finally].into_iter().flatten() {
                        self.value_returns(b, sname);
                    }
                }
                _ => {}
            }
            b.stmts.push(s);
        }
    }

    // -----------------------------------------------------------------------------------------
    // calls of classes and methods

    /// `C(args)` -> `__init_C(args)`, `C.static(args)` -> `C__static(args)`, `obj.m(args)` ->
    /// `C__m(obj, args)`, with the write-back for methods that change their object.
    fn lower_calls(&mut self) {
        if self.classes.is_empty() {
            return;
        }
        let classes = self.classes.clone();
        let mut body = std::mem::take(&mut self.body);
        let ev = self.evidence(&body, &[], None, &classes);
        self.calls_in(&mut body, &ev, &classes);
        for s in &mut body.stmts {
            if let Node::Def { name, params, body: b, .. } = &mut s.node {
                let own = self.method_of.get(&name.text).cloned();
                let ev = self.evidence(b, params, own.as_ref(), &classes);
                self.calls_in(b, &ev, &classes);
                let old = std::mem::take(params);
                *params = self.call_toks(&old, Ctx::NoPre, &ev, &classes, &mut Vec::new());
            }
        }
        self.body = body;
    }

    /// Which variables of a scope hold which class (`c = Counter()`, `c: Counter`, params).
    fn evidence(&self, body: &Body, params: &[Tok], own: Option<&(String, String)>, classes: &[PyClass]) -> HashMap<String, String> {
        let mut ev: HashMap<String, Option<String>> = HashMap::default();
        let is_class = |n: &str| classes.iter().any(|c| c.name == n);
        let mut add = |n: &str, c: &str| {
            let e = ev.entry(n.to_string()).or_insert_with(|| Some(c.to_string()));
            if e.as_deref() != Some(c) {
                *e = None;
            }
        };
        if let Some((c, s)) = own {
            add(s, c);
        }
        for p in split_top(params, ",") {
            if p.len() >= 2 && p[0].k == K::Name && (p.len() >= 3 && p[1].is(":") || p[1].k == K::Raw && p[1].text.starts_with(':')) {
                let a = if p[1].k == K::Raw { p[1].text.trim_start_matches(':').trim().to_string() } else { ann_text(&p[2..p.iter().position(|t| t.is("=")).unwrap_or(p.len())]) };
                if is_class(&a) {
                    add(&p[0].text, &a);
                }
            }
        }
        walk_toks(body, &mut |t, slot| {
            if slot != Slot::Stmt {
                return;
            }
            match classify(t) {
                Simple::Assign { targets, ann, value } => {
                    for tg in &targets {
                        let [n] = tg.as_slice() else { continue };
                        if n.k != K::Name {
                            continue;
                        }
                        if let Some(a) = ann.as_ref().map(|a| ann_text(a)).filter(|a| is_class(a)) {
                            add(&n.text, &a);
                        } else if value.len() >= 3 && value[0].k == K::Name && is_class(&value[0].text) && value[1].is("(") && matching(&value, 1) == Some(value.len() - 1) {
                            add(&n.text, &value[0].text);
                        }
                    }
                }
                Simple::Declare { target, ann } => {
                    let a = ann_text(&ann);
                    if is_class(&a) {
                        add(&target.text, &a);
                    }
                }
                _ => {}
            }
        });
        ev.into_iter().filter_map(|(k, v)| v.map(|v| (k, v))).collect()
    }

    fn calls_in(&mut self, body: &mut Body, ev: &HashMap<String, String>, classes: &[PyClass]) {
        let stmts = std::mem::take(&mut body.stmts);
        for mut s in stmts {
            let mut pre = Vec::new();
            match &mut s.node {
                Node::Simple(t) => {
                    let old = std::mem::take(t);
                    *t = self.call_toks(&old, Ctx::Stmt, ev, classes, &mut pre);
                }
                Node::If { arms, otherwise } => {
                    for (k, (_, c, b)) in arms.iter_mut().enumerate() {
                        let old = std::mem::take(c);
                        *c = self.call_toks(&old, if k == 0 { Ctx::Pre } else { Ctx::NoPre }, ev, classes, &mut pre);
                        self.calls_in(b, ev, classes);
                    }
                    if let Some((_, b)) = otherwise {
                        self.calls_in(b, ev, classes);
                    }
                }
                Node::While { cond, body } => {
                    let old = std::mem::take(cond);
                    *cond = self.call_toks(&old, Ctx::NoPre, ev, classes, &mut pre);
                    self.calls_in(body, ev, classes);
                }
                Node::For { iter, body, .. } => {
                    let old = std::mem::take(iter);
                    *iter = self.call_toks(&old, Ctx::Pre, ev, classes, &mut pre);
                    self.calls_in(body, ev, classes);
                }
                Node::With { items, body } => {
                    for it in items {
                        let old = std::mem::take(&mut it.path);
                        it.path = self.call_toks(&old, Ctx::Pre, ev, classes, &mut pre);
                    }
                    self.calls_in(body, ev, classes);
                }
                Node::Try { body, handlers, orelse, finally } => {
                    self.calls_in(body, ev, classes);
                    for h in handlers {
                        self.calls_in(&mut h.body, ev, classes);
                    }
                    for b in [orelse, finally].into_iter().flatten() {
                        self.calls_in(b, ev, classes);
                    }
                }
                Node::Def { .. } | Node::Record { .. } => {}
            }
            body.stmts.extend(pre);
            if let Node::Simple(t) = &s.node {
                if t.is_empty() {
                    continue;
                }
            }
            body.stmts.push(s);
        }
    }

    /// Which class's method `recv.m(...)` calls.
    fn resolve(&mut self, recv: &[Tok], m: &Tok, ev: &HashMap<String, String>, classes: &[PyClass]) -> Option<(String, MethodKind)> {
        let cands: Vec<&PyClass> = classes.iter().filter(|c| c.method(&m.text).is_some()).collect();
        if cands.is_empty() {
            return None;
        }
        let by_name = |c: &str| classes.iter().find(|x| x.name == c).and_then(|x| x.method(&m.text).map(|k| (x.name.clone(), k)));
        // `x`, `x.f`, `x.f.g` where `x` has a known class and each field has a class type.
        if let Some(r) = recv.first().filter(|r| r.k == K::Name) {
            if let Some(mut c) = ev.get(&r.text).cloned() {
                let mut k = 1;
                let mut known = true;
                while k < recv.len() {
                    let field = (recv[k].is(".") && recv.get(k + 1).is_some_and(|f| f.k == K::Name)).then(|| recv[k + 1].text.clone());
                    let next = field.and_then(|f| classes.iter().find(|x| x.name == c)?.fields.iter().find(|(n, _)| *n == f).map(|(_, a)| a.clone()));
                    match next.filter(|a| classes.iter().any(|x| x.name == *a)) {
                        Some(a) => c = a,
                        None => {
                            known = false;
                            break;
                        }
                    }
                    k += 2;
                }
                if known {
                    return by_name(&c);
                }
            }
        }
        if let [r] = recv {
            // `Counter.static(...)` is handled before; a class name here is an unbound call.
            if classes.iter().any(|c| c.name == r.text) {
                return None;
            }
        }
        if cands.len() == 1 {
            if builtin_method(&m.text) {
                return None;
            }
            return Some((cands[0].name.clone(), cands[0].method(&m.text).unwrap()));
        }
        let names: Vec<&str> = cands.iter().map(|c| c.name.as_str()).collect();
        self.pass_diags.push(
            Diag::new("E126", format!("cannot tell which class's `{}` this calls ({} define it)", m.text, names.join(", ")))
                .at(Span::new(&self.file, m.line as usize, m.col as usize, m.end_line as usize, m.end_col as usize))
                .hint(format!("give the object a type: `obj: {} = ...` or a typed parameter", names[0])),
        );
        None
    }

    /// Rewrite the class and method calls in one token list. Calls that change their object
    /// and are not a whole statement run first, into a temporary (`pre`).
    fn call_toks(&mut self, t: &[Tok], ctx: Ctx, ev: &HashMap<String, String>, classes: &[PyClass], pre: &mut Vec<Stmt>) -> Toks {
        let mut out: Toks = Vec::with_capacity(t.len());
        let guarded = ctx == Ctx::NoPre || t.iter().any(|u| u.k == K::Name && matches!(u.text.as_str(), "lambda" | "for" | "if" | "else"));
        let mut i = 0;
        while i < t.len() {
            let u = &t[i];
            let after_dot = i > 0 && t[i - 1].is(".");
            if u.k == K::Name && !after_dot {
                if let Some(c) = classes.iter().find(|c| c.name == u.text) {
                    // C(args) with an __init__
                    if c.init && t.get(i + 1).is_some_and(|p| p.is("(")) {
                        let mut n = u.clone();
                        n.text = format!("__init_{}", c.name);
                        out.push(n);
                        i += 1;
                        continue;
                    }
                    if t.get(i + 1).is_some_and(|d| d.is(".")) && t.get(i + 2).is_some_and(|m| m.k == K::Name) {
                        let m = &t[i + 2];
                        // C.m(args): a static method (or an unbound call `C.m(obj, ...)`)
                        if c.method(&m.text).is_some() && t.get(i + 3).is_some_and(|p| p.is("(")) {
                            let mut n = u.clone();
                            n.text = format!("{}__{}", c.name, m.text);
                            out.push(n);
                            i += 3;
                            continue;
                        }
                        // C.field: a class attribute, read from a fresh object
                        if c.fields.iter().any(|(f, _)| *f == m.text) {
                            out.push(self.raw(&format!("{}()", c.name), u));
                            i += 1;
                            continue;
                        }
                    }
                }
            }
            // recv.m(args)
            if u.is(".") && t.get(i + 1).is_some_and(|m| m.k == K::Name) && t.get(i + 2).is_some_and(|p| p.is("(")) && !out.is_empty() {
                let start = primary_start(&out);
                let recv: Toks = out[start..].to_vec();
                if !recv.is_empty() {
                    let m = t[i + 1].clone();
                    if let Some((class, kind)) = self.resolve(&recv, &m, ev, classes) {
                        let Some(close) = matching(t, i + 2) else {
                            out.push(u.clone());
                            i += 1;
                            continue;
                        };
                        let args = self.call_toks(&t[i + 3..close], ctx, ev, classes, pre);
                        let mut f = m.clone();
                        f.text = format!("{class}__{}", m.text);
                        let mut call = vec![f, t[i + 2].clone()];
                        if kind != MethodKind::Static {
                            call.extend(recv.iter().cloned());
                            if !args.is_empty() {
                                call.push(self.raw(",", &m));
                            }
                        }
                        call.extend(args);
                        call.push(t[close].clone());
                        out.truncate(start);
                        match kind {
                            MethodKind::Plain | MethodKind::Static => out.extend(call),
                            MethodKind::Mutates | MethodKind::MutatesValue => {
                                let value = kind == MethodKind::MutatesValue;
                                let whole = ctx == Ctx::Stmt && start == 0 && close + 1 == t.len();
                                if !is_place(&recv) {
                                    out.extend(call);
                                    if value {
                                        out.push(self.raw("[1]", &m));
                                    }
                                } else if whole {
                                    // obj.m(args)  ->  obj = C__m(obj, args)[0]
                                    out.extend(recv.iter().cloned());
                                    out.push(self.synth(K::Op, "=", &m));
                                    out.extend(call);
                                    if value {
                                        out.push(self.raw("[0]", &m));
                                    }
                                } else if guarded || t[..i].iter().any(|x| is_kw(x, "or") || is_kw(x, "and")) {
                                    let obj: String = recv.iter().map(|x| x.text.as_str()).collect();
                                    self.pass_diags.push(
                                        Diag::new("E126", format!("`{obj}.{}(...)` changes `{obj}`, so it cannot run inside a lambda, comprehension, conditional expression, `or`/`and`, an `elif` or a `while` condition", m.text))
                                            .at(Span::new(&self.file, m.line as usize, m.col as usize, m.end_line as usize, m.end_col as usize))
                                            .hint(format!("call it in its own statement first (`r = {obj}.{}(...)`) and use the result", m.text)),
                                    );
                                    out.extend(call);
                                } else {
                                    // tmp = C__m(obj, args); obj = tmp[0]; ... tmp[1] ...
                                    self.files += 1;
                                    let tmp = self.synth(K::Name, &format!("__py_m{}", self.files), &m);
                                    let mut first = vec![tmp.clone(), self.synth(K::Op, "=", &m)];
                                    first.extend(call);
                                    pre.push(self.simple_stmt(first));
                                    let mut back = recv.clone();
                                    back.push(self.synth(K::Op, "=", &m));
                                    back.push(tmp.clone());
                                    if value {
                                        back.push(self.raw("[0]", &m));
                                    }
                                    pre.push(self.simple_stmt(back));
                                    if value {
                                        out.push(tmp);
                                        out.push(self.raw("[1]", &m));
                                    } else {
                                        out.push(self.raw("None", &m));
                                    }
                                }
                            }
                        }
                        i = close + 1;
                        continue;
                    }
                }
            }
            out.push(u.clone());
            i += 1;
        }
        // A lone `None` left by a call that was the whole statement is dropped.
        if ctx == Ctx::Stmt && out.len() == 1 && out[0].k == K::Raw && out[0].text == "None" && t.len() > 1 {
            out.clear();
        }
        out
    }
}

// =============================================================================================
// typed repair: dates and timedeltas
//
// Dates are ISO `str` values and `timedelta` is a record, so `d + timedelta(days=7)` would be
// string concatenation and `d.year` a missing attribute. After a check, the operand types are
// known: these expressions are rewritten to the date helpers (by Python token id, like the
// truthiness repairs) and the program is checked again.

use crate::yukon::ast::{BinOp, CmpOp, Expr, ExprKind, FPart, FSpec, Stmt as YStmt, StmtKind, UnaryOp};
use crate::yukon::hir::Ty;

fn visit_block(b: &[YStmt], f: &mut dyn FnMut(&Expr, bool)) {
    for s in b {
        visit_stmt(s, f);
    }
}

fn visit_stmt(s: &YStmt, f: &mut dyn FnMut(&Expr, bool)) {
    match &s.kind {
        StmtKind::Bind { value, .. } => visit_expr(value, f, false),
        StmtKind::Assign { target, value } | StmtKind::AugAssign { target, value, .. } => {
            visit_expr(target, f, false);
            visit_expr(value, f, false);
        }
        StmtKind::Del(e) | StmtKind::Fail(e) | StmtKind::Expr(e) => visit_expr(e, f, false),
        StmtKind::Assert { cond, message } => {
            visit_expr(cond, f, false);
            if let Some(m) = message {
                visit_expr(m, f, false);
            }
        }
        StmtKind::Return(e) => {
            if let Some(e) = e {
                visit_expr(e, f, false);
            }
        }
        StmtKind::If { arms, otherwise } => {
            for a in arms {
                visit_expr(&a.cond, f, false);
                visit_block(&a.body, f);
            }
            if let Some(b) = otherwise {
                visit_block(b, f);
            }
        }
        StmtKind::While { cond, body } => {
            visit_expr(cond, f, false);
            visit_block(body, f);
        }
        StmtKind::For { iter, body, .. } => {
            visit_expr(iter, f, false);
            visit_block(body, f);
        }
        StmtKind::Fn { params, body, .. } => {
            for p in params {
                if let Some(d) = &p.default {
                    visit_expr(d, f, false);
                }
            }
            visit_block(body, f);
        }
        StmtKind::Test { body, .. } => visit_block(body, f),
        _ => {}
    }
}

/// Visit `e` and every expression in it; the flag says whether `e` is the callee of a call.
fn visit_expr(e: &Expr, f: &mut dyn FnMut(&Expr, bool), callee: bool) {
    f(e, callee);
    let mut v = |x: &Expr| visit_expr(x, f, false);
    match &e.kind {
        ExprKind::Unary { operand, .. } => v(operand),
        ExprKind::Binary { left, right, .. } => {
            v(left);
            v(right);
        }
        ExprKind::BoolOp { values, .. } | ExprKind::Tuple(values) | ExprKind::List(values) | ExprKind::Set(values) => values.iter().for_each(v),
        ExprKind::Compare { first, rest, .. } => {
            v(first);
            rest.iter().for_each(v);
        }
        ExprKind::IfExp { cond, then, other } => {
            v(cond);
            v(then);
            v(other);
        }
        ExprKind::Lambda { params, body } => {
            for p in params {
                if let Some(d) = &p.default {
                    v(d);
                }
            }
            v(body);
        }
        ExprKind::Call { func, args, kwargs } => {
            visit_expr(func, f, true);
            for a in args {
                visit_expr(a, f, false);
            }
            for k in kwargs {
                visit_expr(&k.value, f, false);
            }
        }
        ExprKind::Attr { obj, .. } => v(obj),
        ExprKind::Index { obj, index } => {
            v(obj);
            v(index);
        }
        ExprKind::Slice { lo, hi, step } => {
            for x in [lo, hi, step].into_iter().flatten() {
                v(x);
            }
        }
        ExprKind::Dict(items) => {
            for it in items {
                match it {
                    crate::yukon::ast::DictItem::Pair(a, b) => {
                        v(a);
                        v(b);
                    }
                    crate::yukon::ast::DictItem::Spread(a) => v(a),
                }
            }
        }
        ExprKind::Starred(x) => v(x),
        ExprKind::Comp { elt, gens, .. } => {
            v(elt);
            for g in gens {
                v(&g.iter);
                g.conds.iter().for_each(&mut v);
            }
        }
        ExprKind::DictComp { key, value, gens } => {
            v(key);
            v(value);
            for g in gens {
                v(&g.iter);
                g.conds.iter().for_each(&mut v);
            }
        }
        ExprKind::FStr { parts, .. } => fstr_parts(parts, &mut v),
        _ => {}
    }
}

fn fstr_parts(parts: &[FPart], v: &mut dyn FnMut(&Expr)) {
    for p in parts {
        if let FPart::Field(fl) = p {
            v(&fl.expr);
            if let Some(FSpec::Dynamic(ps)) = &fl.spec {
                fstr_parts(ps, v);
            }
        }
    }
}

impl Lowering {
    fn line_chars(&self, line: usize) -> Vec<char> {
        self.text.lines().nth(line.saturating_sub(1)).map(|l| l.chars().collect()).unwrap_or_default()
    }
    /// The Python token id of the lowered segment that starts at `col`.
    fn id_starting(&self, line: usize, col: u32) -> Option<u32> {
        self.lines.get(line.checked_sub(1)?)?.segs.iter().find(|s| s.start == col && s.end > s.start)?.id
    }
    /// The Python token id of the lowered segment that ends at `end_col` (exclusive).
    fn id_ending(&self, line: usize, end_col: u32) -> Option<u32> {
        self.lines.get(line.checked_sub(1)?)?.segs.iter().rev().find(|s| s.end == end_col && s.end > s.start)?.id
    }
    /// The segment (id, start, end) that holds `col` past its first character (inside a token,
    /// like a field of an f-string).
    fn seg_inside(&self, line: usize, col: u32) -> Option<(u32, u32, u32)> {
        let s = self.lines.get(line.checked_sub(1)?)?.segs.iter().find(|s| s.start < col && col < s.end)?;
        Some((s.id?, s.start, s.end))
    }
    /// The Python token id of the segment between `from` and `to` whose text is `text`.
    fn id_between(&self, line: usize, from: u32, to: u32, text: &str) -> Option<u32> {
        let chars = self.line_chars(line);
        let info = self.lines.get(line.checked_sub(1)?)?;
        info.segs
            .iter()
            .filter(|s| s.start >= from && s.end <= to && s.end > s.start)
            .find(|s| chars.get(s.start as usize - 1..s.end as usize - 1).is_some_and(|c| c.iter().collect::<String>() == text))?
            .id
    }
}

impl Overrides {
    /// Learn the date rewrites from one checked round (see above).
    fn learn_typed(&mut self, checked: &TypedProgram, low: &Lowering, offset: usize) -> bool {
        let types = &checked.hir.expressions;
        // The last-expression capture (`let __sandbox_result = ...`) shifts its line.
        let mut shift: HashMap<u32, u32> = HashMap::default();
        if let Some(YStmt { kind: StmtKind::Bind { target: crate::yukon::ast::Target::Name(n, _), value, .. }, pos }) = checked.hir.program.body.last() {
            if n == "__sandbox_result" && value.pos.line == pos.line {
                shift.insert(pos.line, value.pos.col.saturating_sub(1));
            }
        }
        let local = |line: u32| -> Option<usize> { (line as usize).checked_sub(offset).filter(|l| *l > 0) };
        let start = |e: &Expr| -> Option<u32> {
            let l = local(e.pos.line)?;
            low.id_starting(l, e.pos.col.checked_sub(*shift.get(&e.pos.line).unwrap_or(&0))?)
        };
        let end = |e: &Expr| -> Option<u32> {
            let l = local(e.pos.end_line)?;
            low.id_ending(l, e.pos.end_col.checked_sub(*shift.get(&e.pos.end_line).unwrap_or(&0))?)
        };
        let between = |line: u32, from: u32, to: u32, text: &str| -> Option<u32> {
            let s = *shift.get(&line).unwrap_or(&0);
            low.id_between(local(line)?, from.checked_sub(s)?, to.checked_sub(s)?, text)
        };
        let ty = |e: &Expr| types.get(&e.pos);
        let td = |t: Option<&Ty>| matches!(t, Some(Ty::Record(n)) if n == "timedelta");
        let st = |t: Option<&Ty>| matches!(t, Some(Ty::Str));
        let num = |t: Option<&Ty>| matches!(t, Some(Ty::Int | Ty::Float));
        let mut wraps: Vec<((u32, u32), (String, String))> = Vec::new();
        let mut ops: Vec<(u32, String)> = Vec::new();
        // Edits inside one token (an f-string field): (line, from col, to col, text, span).
        let mut splices: Vec<(u32, u32, u32, String, u32)> = Vec::new();
        let local_col = |line: u32, col: u32| col.saturating_sub(*shift.get(&line).unwrap_or(&0));
        let inside = |e: &Expr| -> bool { local(e.pos.line).is_some_and(|l| e.pos.line == e.pos.end_line && low.seg_inside(l, local_col(e.pos.line, e.pos.col)).is_some()) };
        let span = |e: &Expr| e.pos.end_col.saturating_sub(e.pos.col);
        // The column of `text` between two columns of a line (for operators inside f-strings).
        let find = |line: u32, from: u32, to: u32, text: &str| -> Option<u32> {
            let l = local(line)?;
            let chars = low.line_chars(l);
            let (a, b) = (local_col(line, from) as usize, local_col(line, to) as usize);
            let t: Vec<char> = text.chars().collect();
            (a..b.saturating_sub(t.len() - 1)).find(|&c| chars.get(c - 1..c - 1 + t.len()) == Some(&t[..])).map(|c| c as u32 + *shift.get(&line).unwrap_or(&0))
        };
        visit_block(&checked.hir.program.body, &mut |e, callee| match &e.kind {
            ExprKind::Binary { op, left, right } => {
                let (a, b) = (ty(left), ty(right));
                let helper = match op {
                    BinOp::Add if st(a) && td(b) => "__py_dt_add",
                    BinOp::Add if td(a) && st(b) => "__py_dt_radd",
                    BinOp::Sub if st(a) && td(b) => "__py_dt_sub",
                    BinOp::Sub if st(a) && st(b) => "__py_dt_diff",
                    BinOp::Add if td(a) && td(b) => "__py_td_add",
                    BinOp::Sub if td(a) && td(b) => "__py_td_sub",
                    BinOp::Mul if td(a) && num(b) => "__py_td_mul",
                    BinOp::Mul if num(a) && td(b) => "__py_td_rmul",
                    BinOp::Div if td(a) && td(b) => "__py_td_div",
                    BinOp::Div if td(a) && num(b) => "__py_td_divn",
                    BinOp::FloorDiv if td(a) && td(b) => "__py_td_floordiv",
                    _ => return,
                };
                if left.pos.end_line != right.pos.line {
                    return;
                }
                if inside(e) {
                    let Some(o) = find(left.pos.line, left.pos.end_col, right.pos.col, op.symbol()) else { return };
                    let n = op.symbol().chars().count() as u32;
                    splices.push((e.pos.line, left.pos.col, left.pos.col, format!("{helper}("), span(e)));
                    splices.push((e.pos.line, o, o + n, ",".into(), span(e)));
                    splices.push((e.pos.line, right.pos.end_col, right.pos.end_col, ")".into(), span(e)));
                    return;
                }
                let (Some(x), Some(y), Some(o)) = (start(left), end(right), between(left.pos.end_line, left.pos.end_col, right.pos.col, op.symbol())) else { return };
                wraps.push(((x, y), (format!("{helper}("), ")".into())));
                ops.push((o, ",".into()));
            }
            ExprKind::Unary { op: UnaryOp::Neg, operand } if td(ty(operand)) => {
                if inside(e) {
                    splices.push((e.pos.line, e.pos.col, e.pos.col + 1, "__py_td_neg(".into(), span(e)));
                    splices.push((e.pos.line, operand.pos.end_col, operand.pos.end_col, ")".into(), span(e)));
                    return;
                }
                let (Some(o), Some(y)) = (start(e), end(operand)) else { return };
                wraps.push(((o, y), ("__py_td_neg(".into(), ")".into())));
                ops.push((o, String::new()));
            }
            ExprKind::Compare { first, ops: cmps, rest } => {
                let mut prev = first.as_ref();
                for (c, r) in cmps.iter().zip(rest) {
                    if matches!(c, CmpOp::Lt | CmpOp::Le | CmpOp::Gt | CmpOp::Ge) && td(ty(prev)) && td(ty(r)) {
                        for x in [prev, r] {
                            if inside(x) {
                                splices.push((x.pos.line, x.pos.col, x.pos.col, "__py_td_total(".into(), span(x)));
                                splices.push((x.pos.line, x.pos.end_col, x.pos.end_col, ")".into(), span(x)));
                            } else if let (Some(a), Some(b)) = (start(x), end(x)) {
                                wraps.push(((a, b), ("__py_td_total(".into(), ")".into())));
                            }
                        }
                    }
                    prev = r;
                }
            }
            // d.year, dt.hour, ...
            ExprKind::Attr { obj, name, name_pos } if !callee && st(ty(obj)) && matches!(name.as_str(), "year" | "month" | "day" | "hour" | "minute" | "second" | "microsecond") => {
                if inside(e) {
                    splices.push((e.pos.line, obj.pos.col, obj.pos.col, format!("datetime.{name}("), span(e)));
                    splices.push((e.pos.line, obj.pos.end_col, name_pos.end_col, ")".into(), span(e)));
                    return;
                }
                let (Some(a), Some(b), Some(d), Some(n)) = (start(obj), end(obj), between(obj.pos.end_line, obj.pos.end_col, name_pos.col, "."), start(&Expr { kind: ExprKind::Error, pos: *name_pos })) else { return };
                wraps.push(((a, b), (format!("datetime.{name}("), ")".into())));
                ops.push((d, String::new()));
                ops.push((n, String::new()));
            }
            // d.isoformat(), d.strftime(f), td.total_seconds(), ...
            ExprKind::Call { func, args, kwargs } => {
                let ExprKind::Attr { obj, name, name_pos } = &func.kind else { return };
                let f = if st(ty(obj)) {
                    match name.as_str() {
                        "isoformat" | "weekday" | "isoweekday" | "strftime" | "toordinal" | "timestamp" => format!("datetime.{name}"),
                        _ => return,
                    }
                } else if td(ty(obj)) && name == "total_seconds" {
                    "__py_td_seconds".into()
                } else {
                    return;
                };
                let line = name_pos.end_line;
                let paren_end = e.pos.end_col.max(name_pos.end_col + 1);
                if inside(e) {
                    let Some(p) = find(line, name_pos.end_col, paren_end, "(") else { return };
                    let sep = if args.is_empty() && kwargs.is_empty() { "" } else { "," };
                    splices.push((e.pos.line, obj.pos.col, obj.pos.col, format!("{f}("), span(e)));
                    splices.push((e.pos.line, obj.pos.end_col, p + 1, sep.into(), span(e)));
                    return;
                }
                let (Some(a), Some(b), Some(d), Some(n), Some(p)) = (
                    start(obj),
                    end(obj),
                    between(obj.pos.end_line, obj.pos.end_col, name_pos.col, "."),
                    start(&Expr { kind: ExprKind::Error, pos: *name_pos }),
                    between(line, name_pos.end_col, if e.pos.end_line == line { paren_end } else { u32::MAX }, "("),
                ) else {
                    return;
                };
                wraps.push(((a, b), (format!("{f}("), String::new())));
                ops.push((d, String::new()));
                ops.push((n, String::new()));
                ops.push((p, if args.is_empty() && kwargs.is_empty() { String::new() } else { ",".into() }));
            }
            _ => {}
        });
        let mut changed = false;
        // Splices: rebuild each touched token's text (it already holds earlier rounds' edits).
        let mut by_seg: HashMap<(usize, u32), (u32, u32, Vec<(u32, u32, String, u32)>)> = HashMap::default();
        for (line, from, to, text, sp) in splices {
            let Some(l) = local(line) else { continue };
            let (f, t) = (local_col(line, from), local_col(line, to));
            let Some((id, st, en)) = low.seg_inside(l, f.max(1)) else { continue };
            if t > en {
                continue;
            }
            by_seg.entry((l, id)).or_insert((st, en, Vec::new())).2.push((f, t, text, sp));
        }
        for ((l, id), (st, en, mut edits)) in by_seg {
            let chars = low.line_chars(l);
            let Some(seg) = chars.get(st as usize - 1..en as usize - 1) else { continue };
            let mut text: Vec<char> = seg.to_vec();
            // Right to left; at one column the inner (shorter) expression first, so the outer
            // one's text ends up in front.
            edits.sort_by(|a, b| b.0.cmp(&a.0).then(a.3.cmp(&b.3)));
            for (f, t, ins, _) in edits {
                let (a, b) = ((f - st) as usize, (t - st) as usize);
                if b > text.len() || a > b {
                    continue;
                }
                text.splice(a..b, ins.chars());
            }
            let text: String = text.into_iter().collect();
            if self.ops.get(&id) != Some(&text) {
                self.ops.insert(id, text);
                changed = true;
            }
        }
        for (k, v) in wraps {
            if !self.wraps.contains_key(&k) {
                self.wraps.insert(k, v);
                changed = true;
            }
        }
        for (k, v) in ops {
            if !self.ops.contains_key(&k) {
                self.ops.insert(k, v);
                changed = true;
            }
        }
        changed
    }
}
