//! The bakers: turn a PotatoLang program into Rust, JavaScript, Python or x86-64 assembly.
//!
//! Every baked program starts with a small runtime ("prelude") that implements PotatoLang's
//! values, operators and built-ins, so the baked program behaves like the interpreter: same
//! printing, same errors, and the same random numbers for the same `POTATO_SEED`.

pub mod asm;
#[cfg(feature = "jit")]
pub mod c;
mod js;
mod python;
mod rust;

use crate::ast::Program;
use crate::facts;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Rust,
    Js,
    Python,
    /// x86-64 assembly for Linux (GNU as, Intel syntax, no libc).
    Asm,
}

impl Target {
    pub fn parse(s: &str) -> Option<Target> {
        match s.to_ascii_lowercase().as_str() {
            "rust" | "rs" => Some(Target::Rust),
            "js" | "javascript" | "node" => Some(Target::Js),
            "py" | "python" | "python3" => Some(Target::Python),
            "asm" | "s" | "assembly" | "x86" | "x86_64" | "x86-64" | "x64" => Some(Target::Asm),
            _ => None,
        }
    }
    pub fn from_extension(ext: &str) -> Option<Target> {
        match ext {
            "rs" => Some(Target::Rust),
            "js" | "mjs" | "cjs" => Some(Target::Js),
            "py" => Some(Target::Python),
            "s" | "asm" => Some(Target::Asm),
            _ => None,
        }
    }
    pub fn extension(self) -> &'static str {
        match self {
            Target::Rust => "rs",
            Target::Js => "js",
            Target::Python => "py",
            Target::Asm => "s",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Target::Rust => "Rust",
            Target::Js => "JavaScript",
            Target::Python => "Python",
            Target::Asm => "x86-64 assembly",
        }
    }
}

/// Bake a parsed program. `source_name` only appears in the header comment.
pub fn bake(prog: &Program, target: Target, source_name: &str) -> String {
    bake_with_source(prog, target, source_name, None)
}

/// Like `bake`, and when the source text is given, backends that can (assembly) quote each
/// source line next to the code made for it.
pub fn bake_with_source(prog: &Program, target: Target, source_name: &str, source: Option<&str>) -> String {
    match target {
        Target::Rust => rust::bake(prog, source_name),
        Target::Js => js::bake(prog, source_name),
        Target::Python => python::bake(prog, source_name),
        Target::Asm => asm::bake(prog, source_name, source),
    }
}

/// A double-quoted string literal that is valid in JavaScript and Python (JSON-style escapes).
pub(crate) fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Fill in the facts / varieties / Spud placeholders of a prelude.
pub(crate) fn fill_prelude(prelude: &str, open: &str, close: &str, quote_fn: fn(&str) -> String) -> String {
    let list = |items: &[&str]| format!("[{}]", items.iter().map(|s| quote_fn(s)).collect::<Vec<_>>().join(", "));
    prelude
        .replace(&format!("{}SPUD{}", open, close), &quote_fn(facts::SPUD.trim_start_matches('\n')))
        .replace(&format!("{}VARIETIES{}", open, close), &list(facts::VARIETIES))
        .replace(&format!("{}FACTS{}", open, close), &list(facts::FACTS))
}

/// Where a variable lives, from the point of view of the code being generated.
pub(crate) enum Place {
    Local,
    Global,
    Unknown,
}

pub(crate) fn place_of(name: &str, locals: Option<&[String]>, prog: &Program) -> Place {
    if let Some(l) = locals {
        if l.iter().any(|n| n == name) {
            return Place::Local;
        }
    }
    if prog.globals.iter().any(|n| n == name) {
        Place::Global
    } else {
        Place::Unknown
    }
}
