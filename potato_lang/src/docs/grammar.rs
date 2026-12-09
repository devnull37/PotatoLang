//! Export the shared parser table in GBNF and Lark dialects. The identifier trie is
//! generated from the lexer's live keyword table, so keywords cannot be bare expressions.
use std::collections::BTreeMap;
use super::GRAMMAR_TABLE;

#[derive(Default)]
struct Node { reserved: bool, children: BTreeMap<char, Node> }
fn identifier_rules() -> String {
    let mut trie = Node::default();
    for (word, _) in crate::yukon::lexer::KEYWORDS {
        let mut node = &mut trie;
        for c in word.chars() {node = node.children.entry(c).or_default();}
        node.reserved = true;
    }
    // Each prefix can stop unless it is a keyword, follow a keyword-trie branch,
    // or take any other identifier character and continue without restriction.
    fn emit(node: &Node, root: bool, id: usize, next: &mut usize, rules: &mut String) {
        let mut alternatives = Vec::new();
        let chars = ('a'..='z').chain('A'..='Z').chain(std::iter::once('_'))
            .chain('0'..='9').filter(|c| (!root || !c.is_ascii_digit()) && !node.children.contains_key(c)).collect::<String>();
        alternatives.push(format!("[{chars}\\u0080-\\U0010ffff] id-tail"));
        for (c, child) in &node.children {
            let child_id = *next; *next += 1;
            alternatives.push(format!("\"{c}\" id-{child_id}"));
            emit(child, false, child_id, next, rules);
        }
        if !root && !node.reserved {alternatives.push("\"\"".to_string());}
        rules.push_str(&format!("{} ::= {}\n", if root {"name".into()} else {format!("id-{id}")}, alternatives.join(" | ")));
    }
    let mut rules = String::from("id-tail ::= [a-zA-Z_0-9\\u0080-\\U0010ffff]*\n");
    emit(&trie, true, 0, &mut 1, &mut rules);
    rules
}

pub fn gbnf() -> String {
    let mut table = GRAMMAR_TABLE.lines().filter(|line| !line.starts_with("name ::="))
        .collect::<Vec<_>>().join("\n");
    table.push('\n'); table.push_str(&identifier_rules()); table
}

/// GBNF EBNF operators are shared with Lark; translate identifiers, rule separators
/// and character classes. Quoted literals remain byte-for-byte intact.
fn lexical(name: &str) -> bool {
    name.starts_with("id-") || matches!(name, "name" | "number" | "exponent" | "string" | "double-string" | "single-string" | "triple-double" | "triple-single" | "escape" | "comment" | "newline")
}
fn label(name: &str) -> String {
    let label = name.replace('-', "_");
    if lexical(name) {label.to_uppercase()} else {label}
}
pub fn lark() -> String {
    let mut out = String::from("// Generated from the Yukon parser grammar table. Start rule: root.\n");
    for line in gbnf().lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
        let (name, body) = line.split_once("::=").expect("grammar table rule");
        let name = name.trim();
        if name == "h" {out.push_str("h: /[ \\t]+/?\n"); continue;}
        if name == "ws" {out.push_str("ws: (SPACE | COMMENT)*\nSPACE: /[ \\t\\r\\n]+/\n"); continue;}
        out.push_str(&label(name)); out.push_str(": ");
        let mut chars = body.trim().chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '"' => {
                    let mut literal = String::from("\"");
                    while let Some(c) = chars.next() {
                        literal.push(c);
                        if c == '\\' { if let Some(c) = chars.next() {literal.push(c);} }
                        else if c == '"' {break;}
                    }
                    if literal != "\"\"" {out.push_str(&literal);}
                }
                '[' => {
                    out.push_str("/[");
                    while let Some(c) = chars.next() {
                        if c == '/' {out.push('\\');}
                        out.push(c);
                        if c == '\\' {if let Some(c) = chars.next() {out.push(c);}}
                        else if c == ']' {break;}
                    }
                    out.push('/');
                }
                c if c.is_ascii_lowercase() => {
                    let mut name = c.to_string();
                    while chars.peek().is_some_and(|c| c.is_ascii_alphanumeric() || *c == '-') {name.push(chars.next().unwrap());}
                    out.push_str(&label(&name));
                }
                _ => out.push(c),
            }
        }
        out.push('\n');
    }
    out
}
