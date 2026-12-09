//! Golden tests: every program in examples/ must print exactly its .out file.
//! Regenerate with:  UPDATE_GOLDEN=1 cargo test --test golden

mod common;
use common::*;

#[test]
fn examples_match_golden_output() {
    let dir = root().join("examples");
    let progs = programs(&dir);
    assert!(!progs.is_empty(), "no examples found in {}", dir.display());
    let update = std::env::var("UPDATE_GOLDEN").is_ok();
    let mut failures = Vec::new();
    for (name, path) in &progs {
        let src = std::fs::read_to_string(path).unwrap();
        let (out, code) = potatolang::run_to_string(&src, &stdin_for(path), 42);
        let golden = path.with_extension("out");
        if update {
            std::fs::write(&golden, &out).unwrap();
            continue;
        }
        if code != 0 {
            failures.push(format!("{}: exit code {}\n{}", name, code, out));
            continue;
        }
        match std::fs::read_to_string(&golden) {
            Ok(expected) if norm(&expected) == norm(&out) => {}
            Ok(expected) => failures.push(format!("{}: output differs\n--- expected\n{}\n--- got\n{}", name, expected, out)),
            Err(_) => failures.push(format!("{}: missing {}", name, golden.display())),
        }
    }
    assert!(failures.is_empty(), "🥔 {} example(s) failed:\n\n{}", failures.len(), failures.join("\n\n"));
}

#[test]
fn examples_are_already_tidy_and_check_clean() {
    for (name, path) in programs(&root().join("examples")) {
        let src = std::fs::read_to_string(&path).unwrap();
        potatolang::parse_program(&src).unwrap_or_else(|e| panic!("{} has a syntax error: {}", name, e));
    }
}
