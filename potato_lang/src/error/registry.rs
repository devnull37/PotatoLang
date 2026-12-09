//! The code registry (`codes.toml`, DESIGN-YUKON §3.4). One file feeds `potato explain`,
//! `codes.md` and the spec's error section. Codes never change meaning; retired and reserved
//! codes stay in the file.
//!
//! The file uses a small TOML subset (no dependencies): `[CODE]` tables with `key = "string"`,
//! `key = """multi-line"""`, `key = true|false` and `key = ["a", "b"]` values, and `#` comments.

use std::sync::OnceLock;

/// The registry text, compiled in.
pub const CODES_TOML: &str = include_str!("../../codes.toml");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeInfo {
    pub code: String,
    /// `error`, `warning` or `info`.
    pub sev: String,
    /// `active`, `retired` or `reserved`.
    pub status: String,
    pub title: String,
    pub summary: String,
    pub why: String,
    pub wrong: String,
    pub right: String,
    /// Kinds of fix this code can carry (`machine`, `maybe`, `placeholder`).
    pub fix_kinds: Vec<String>,
    pub related: Vec<String>,
}

/// Every code in the registry, in file order.
pub fn all() -> &'static [CodeInfo] {
    static ALL: OnceLock<Vec<CodeInfo>> = OnceLock::new();
    ALL.get_or_init(|| parse(CODES_TOML).unwrap_or_else(|e| panic!("codes.toml: {e}")))
}

pub fn lookup(code: &str) -> Option<&'static CodeInfo> {
    all().iter().find(|c| c.code == code)
}

/// Parse registry text.
pub fn parse(text: &str) -> Result<Vec<CodeInfo>, String> {
    let mut out: Vec<CodeInfo> = Vec::new();
    let mut lines = text.lines().enumerate().peekable();
    while let Some((n, raw)) = lines.next() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let err = |m: &str| format!("line {}: {m}", n + 1);
        if let Some(rest) = line.strip_prefix('[') {
            let code = rest.strip_suffix(']').ok_or_else(|| err("bad table header"))?.trim().to_string();
            if out.iter().any(|c| c.code == code) {
                return Err(err(&format!("{code} is listed twice")));
            }
            out.push(CodeInfo {
                code,
                sev: String::new(),
                status: "active".into(),
                title: String::new(),
                summary: String::new(),
                why: String::new(),
                wrong: String::new(),
                right: String::new(),
                fix_kinds: Vec::new(),
                related: Vec::new(),
            });
            continue;
        }
        let (key, value) = line.split_once('=').ok_or_else(|| err("expected key = value"))?;
        let (key, value) = (key.trim(), value.trim());
        let cur = out.last_mut().ok_or_else(|| err("key before any [CODE]"))?;
        if key == "fix_kinds" || key == "related" {
            let list = parse_list(value).ok_or_else(|| err("bad list"))?;
            if key == "fix_kinds" {
                cur.fix_kinds = list;
            } else {
                cur.related = list;
            }
            continue;
        }
        let s = if let Some(first) = value.strip_prefix("\"\"\"") {
            // Multi-line string; a newline right after the opening quotes is dropped.
            let mut acc = String::new();
            let mut piece = first.to_string();
            loop {
                if let Some(end) = piece.find("\"\"\"") {
                    acc.push_str(&piece[..end]);
                    break;
                }
                acc.push_str(&piece);
                acc.push('\n');
                piece = match lines.next() {
                    Some((_, l)) => l.to_string(),
                    None => return Err(err("unterminated \"\"\"")),
                };
            }
            acc.strip_prefix('\n').map(str::to_string).unwrap_or(acc)
        } else {
            parse_str(value).ok_or_else(|| err("bad string"))?
        };
        match key {
            "sev" => cur.sev = s,
            "status" => cur.status = s,
            "title" => cur.title = s,
            "summary" => cur.summary = s,
            "why" => cur.why = s,
            "wrong" => cur.wrong = s,
            "right" => cur.right = s,
            other => return Err(err(&format!("unknown key {other}"))),
        }
    }
    Ok(out)
}

/// A one-line `"..."` string with `\"`, `\\`, `\n`, `\t` escapes.
fn parse_str(v: &str) -> Option<String> {
    let body = v.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                let rest: String = chars.collect();
                let rest = rest.trim();
                return (rest.is_empty() || rest.starts_with('#')).then_some(out);
            }
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                _ => return None,
            },
            c => out.push(c),
        }
    }
    None
}

fn parse_list(v: &str) -> Option<Vec<String>> {
    let body = v.strip_prefix('[')?.trim_end().strip_suffix(']')?;
    body.split(',').map(str::trim).filter(|s| !s.is_empty()).map(parse_str).collect()
}

impl CodeInfo {
    /// Stable compact `ptl.explain/2` output. Field order is part of deterministic rendering.
    pub fn to_json(&self) -> String {
        use super::json_str;
        let list = |xs: &[String]| format!("[{}]", xs.iter().map(|s| json_str(s)).collect::<Vec<_>>().join(","));
        format!("{{\"schema\":\"ptl.explain/2\",\"code\":{},\"title\":{},\"summary\":{},\"why\":{},\"wrong\":{},\"right\":{},\"fix_kinds\":{},\"related\":{}}}",
            json_str(&self.code), json_str(&self.title), json_str(&self.summary), json_str(&self.why),
            json_str(&self.wrong), json_str(&self.right), list(&self.fix_kinds), list(&self.related))
    }

    pub fn to_text(&self) -> String {
        let state = if self.status == "active" { String::new() } else { format!(" ({})", self.status) };
        let mut out = format!("🥔 {}: {}{}\n\n{}\n\n{}\n", self.code, self.title, state, self.summary, self.why);
        for (label, example) in [("Wrong", &self.wrong), ("Right", &self.right)] {
            out.push_str(&format!("\n{label}:\n"));
            for line in example.lines() { out.push_str(&format!("    {line}\n")); }
        }
        out.push_str(&format!("\nFix kinds: {}\n", if self.fix_kinds.is_empty() { "none".into() } else { self.fix_kinds.join(", ") }));
        if !self.related.is_empty() { out.push_str(&format!("Related: {}\n", self.related.join(", "))); }
        out
    }
}

/// CLI adapter, kept here so the shared CLI dispatch needs only one narrow integration hook.
/// Usage failures always use stdout and exit 2, including an unknown code; inactive codes remain explainable.
pub fn cmd_explain(args: &[String]) -> i32 {
    let json = args.iter().any(|a| a == "--json");
    let positional: Vec<_> = args.iter().filter(|a| !a.starts_with('-')).collect();
    let problem = if args.iter().any(|a| a.starts_with('-') && a != "--json") {
        Some("unknown explain option".to_string())
    } else if positional.len() != 1 {
        Some("explain needs exactly one diagnostic code".to_string())
    } else if lookup(positional[0]).is_none() {
        Some(format!("unknown diagnostic code `{}`", positional[0]))
    } else { None };
    if let Some(msg) = problem {
        let usage = super::envelope::Usage::new(msg, "potato explain E107 [--json]");
        println!("{}", if json { usage.to_json() } else { usage.to_text() });
        return usage.exit_code();
    }
    let info = lookup(positional[0]).unwrap();
    print!("{}", if json { format!("{}\n", info.to_json()) } else { info.to_text() });
    0
}

/// Full generated code reference. Fences are `text`: runtime and tool examples need their own
/// fixture runner rather than being treated as standalone runnable spec blocks.
pub fn codes_markdown() -> String {
    let mut out = String::from("# PotatoLang (ptl) Yukon: diagnostic codes\n\n<!-- Generated from potato_lang/codes.toml by scripts/codes.py. Do not edit. -->\n\nCodes never change meaning. `potato explain CODE [--json]` returns the same explanation.\n\n");
    for c in all() {
        out.push_str(&format!("## {} — {}\n\n{}\n\n{}\n\n", c.code, c.title, c.summary, c.why));
        if c.status != "active" { out.push_str(&format!("Status: {}. No wrong program emits this code.\n\n", c.status)); }
        out.push_str(&format!("Wrong:\n\n```text\n{}\n```\n\nRight:\n\n```text\n{}\n```\n\n", c.wrong, c.right));
        out.push_str(&format!("Fix kinds: {}.\n\n", if c.fix_kinds.is_empty() { "none".into() } else { c.fix_kinds.join(", ") }));
        if !c.related.is_empty() { out.push_str(&format!("Related: {}.\n\n", c.related.join(", "))); }
    }
    out
}

/// The spec's short errors page, generated from the very same registry.
pub fn errors_markdown() -> String {
    let mut out = String::from("# PotatoLang (ptl) Yukon: error codes\n\n<!-- Generated from potato_lang/codes.toml by scripts/codes.py. Do not edit. -->\n\nOne line per code. `potato explain CODE` gives why, wrong/right examples and fix kinds.\n\n");
    let mut group = '\0';
    for c in all() {
        let next = c.code.chars().next().unwrap();
        if next != group {
            group = next;
            let name = match group { 'E' => "syntax and names", 'R' => "runtime faults", 'T' => "types", 'X' => "tensors", 'W' => "warnings", 'A' => "agent interface", 'I' => "limits and internal", _ => "performance notes" };
            out.push_str(&format!("## {} — {}\n\n", group, name));
        }
        out.push_str(&format!("- {} {}\n", c.code, c.summary));
    }
    out
}

#[path = "registry/fixes.rs"]
pub mod fixes;
