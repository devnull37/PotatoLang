//! A6 acceptance: single-binary docs, executable fixtures, project template and grammar exports.
#[path = "diag/json.rs"]
#[allow(dead_code)]
mod json;

use potatolang::{docs, interp::yukon::{Interpreter, Options}};
use ptl_rt::builtins::host::MemoryHost;
use std::{fs, path::PathBuf, process::Command, sync::atomic::{AtomicUsize, Ordering}};

fn potato(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_potato")).args(args).output().unwrap()
}
fn text(args: &[&str]) -> String {
    let out = potato(args);
    assert!(out.status.success(), "{args:?}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}
struct Project(PathBuf);
impl Project {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        Self(std::env::temp_dir().join(format!("a6-project-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))))
    }
}
impl Drop for Project {fn drop(&mut self) {let _ = fs::remove_dir_all(&self.0);}}

#[test]
fn cli_bundle_matches_shipped_pages_and_rejects_unknown_options() {
    assert_eq!(text(&["docs", "--llms"]), docs::LLMS);
    assert_eq!(text(&["docs", "--llms-full"]), docs::LLMS_FULL);
    for page in ["index", "spec", "builtins", "ml", "errors", "tools", "codes", "examples/core_01"] {
        assert_eq!(text(&["docs", "--md", page]), docs::page(page).unwrap());
    }
    for args in [vec!["docs"], vec!["docs", "--md"], vec!["docs", "--md", "missing"],
        vec!["docs", "--llms", "--llms-full"], vec!["spec", "--section", "missing"],
        vec!["spec", "--gbnf", "--lark"], vec!["spec", "--gbnf", "--json"], vec!["new", "a", "b"]] {
        assert_eq!(potato(&args).status.code(), Some(2), "{args:?}");
    }
    let json = text(&["docs", "--md", "spec", "--json"]);
    assert!(json.starts_with("{\"schema\":\"ptl.docs/2\""));
    assert!(json.contains("Yukon"));
}

#[test]
fn spec_sections_keep_a1_registry_content_and_token_metadata() {
    assert_eq!(text(&["spec"]), potatolang::SPEC);
    assert_eq!(text(&["spec", "--section=errors"]), potatolang::error::registry::errors_markdown());
    for section in ["core", "builtins", "ml", "errors", "tools"] {
        assert_eq!(text(&["spec", "--section", section]), docs::section(section).unwrap());
        let first = text(&["spec", "--section", section, "--json"]);
        assert_eq!(first, text(&["spec", "--json", "--section", section]));
        assert!(first.contains("\"schema\":\"ptl.spec/2\""));
        assert!(first.contains("\"tokens\":"));
    }
}

#[test]
fn every_embedded_block_passes_without_repository_files() {
    let project = Project::new(); fs::create_dir(&project.0).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_potato")).current_dir(&project.0)
        .args(["spec", "--check", "--json"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    let json = String::from_utf8(out.stdout).unwrap();
    assert!(json.contains("\"failed\":0"));
    assert!(json.contains("\"passed\":16"));
    assert!(text(&["spec", "--section", "core", "--check", "--json"]).contains("\"passed\":13"));
}

#[test]
fn new_project_has_passing_tests_and_preserves_existing_work() {
    let project = Project::new();
    let path = project.0.to_str().unwrap();
    text(&["new", path]);
    let source = fs::read_to_string(project.0.join("main.ptl")).unwrap();
    assert_eq!(source, docs::MAIN_TEMPLATE);
    assert_eq!(fs::read_to_string(project.0.join("AGENTS.md")).unwrap(), docs::AGENTS_TEMPLATE);
    let mut it = Interpreter::new(MemoryHost::new(""), Options::default());
    assert_eq!(it.run(&source, "main.ptl").unwrap(), 0);
    assert_eq!(it.runtime.host.output, "Hello, Spud!\n");
    it.run_test("greeting").unwrap();
    fs::write(project.0.join("main.ptl"), "# existing work\n").unwrap();
    fs::write(project.0.join("notes.txt"), "keep me").unwrap();
    assert_eq!(potato(&["new", path]).status.code(), Some(3));
    assert_eq!(fs::read_to_string(project.0.join("main.ptl")).unwrap(), "# existing work\n");
    text(&["new", path, "--force"]);
    assert_eq!(fs::read_to_string(project.0.join("notes.txt")).unwrap(), "keep me");
    assert_eq!(fs::read_to_string(project.0.join("main.ptl")).unwrap(), docs::MAIN_TEMPLATE);
}

#[test]
fn grammar_dialects_share_the_parser_table() {
    assert_eq!(text(&["spec", "--gbnf"]), docs::gbnf());
    assert_eq!(text(&["spec", "--lark"]), docs::lark());
    assert!(docs::gbnf().contains("power ::= primary (ws \"**\" ws unary)?"));
    assert!(docs::lark().contains("power: primary (ws \"**\" ws unary)?"));
    assert_eq!(docs::gbnf().lines().filter(|l| l.contains("::=")).count(),
        docs::lark().lines().filter(|l| !l.starts_with("//") && !l.starts_with("SPACE:") && l.contains(": ")).count());
    for (keyword, _) in potatolang::yukon::lexer::KEYWORDS {
        assert!(docs::GRAMMAR_TABLE.contains(&format!("\"{keyword}\"")) || ["None", "True", "False"].contains(keyword), "keyword {keyword}");
    }
}

#[cfg(unix)]
#[test]
fn force_refuses_template_symlinks_before_overwriting_either_file() {
    let project = Project::new(); fs::create_dir(&project.0).unwrap();
    let original = project.0.join("notes.txt"); fs::write(&original, "private work").unwrap();
    fs::write(project.0.join("main.ptl"), "# do not overwrite\n").unwrap();
    std::os::unix::fs::symlink(&original, project.0.join("AGENTS.md")).unwrap();
    assert!(docs::new_project(&project.0, true).is_err());
    assert_eq!(fs::read_to_string(original).unwrap(), "private work");
    assert_eq!(fs::read_to_string(project.0.join("main.ptl")).unwrap(), "# do not overwrite\n");
}

#[test]
fn json_envelopes_match_the_published_schemas() {
    let schemas = json::Schemas::load(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../schemas"), Vec::new());
    for (schema, args) in [
        ("ptl.spec-2.schema.json", vec!["spec", "--json"]),
        ("ptl.docs-2.schema.json", vec!["docs", "--llms", "--json"]),
        ("ptl.spec-check-2.schema.json", vec!["spec", "--check", "--json"]),
        ("ptl.usage-2.schema.json", vec!["docs", "--bad", "--json"]),
    ] {
        let output = potato(&args);
        let value = json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
        schemas.validate(schema, &value).unwrap();
    }
    let project = Project::new();
    let value = json::parse(&text(&["new", project.0.to_str().unwrap(), "--json"])).unwrap();
    schemas.validate("ptl.new-2.schema.json", &value).unwrap();
}
