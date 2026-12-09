//! The x86-64 assembly baker, program by program: every .ptl file under tests/asm/ (plus the
//! examples and tests/parity) is baked to assembly, assembled, linked and run. Its stdout and
//! exit code must match the interpreter, and so must the runtime error message and hint.
//! Needs x86-64 Linux with `as` and `ld` (it skips itself, with a note, anywhere else).
//! Programs named heavy_*.ptl use hundreds of MB and only run with POTATO_HEAVY_TESTS=1.

mod common;
use common::*;
use potatolang::backends::{bake, Target};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn have(tool: &str) -> bool {
    Command::new(tool).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

fn ptl_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            ptl_files(&p, out);
        } else if p.extension().map(|x| x == "ptl").unwrap_or(false) {
            // heavy_*.ptl need hundreds of MB; run them with POTATO_HEAVY_TESTS=1.
            let heavy = p.file_name().map(|n| n.to_string_lossy().starts_with("heavy_")).unwrap_or(false);
            if !heavy || std::env::var("POTATO_HEAVY_TESTS").map(|v| v == "1").unwrap_or(false) {
                out.push(p);
            }
        }
    }
}

/// (stdout, exit code, message, hint, line) from the interpreter.
fn interpreter(src: &str, stdin: &str) -> (String, i32, Option<String>, Option<String>, usize) {
    let mut io = potatolang::BufferIo::new(stdin);
    let opts = potatolang::RunOptions { seed: Some(42), no_sleep: true, max_depth: 0, tree: false };
    match potatolang::run_program(src, &mut io, &opts) {
        Ok(c) => (io.output, c, None, None, 0),
        Err(e) => (io.output, e.exit_code(), Some(e.message.clone()), e.hint.clone(), e.line),
    }
}

/// The line from a baked program's error header: "🥔 Potato problem on line N (while running)".
fn baked_line(stderr: &str) -> Option<usize> {
    let header = stderr.lines().find(|l| l.contains("Potato problem"))?;
    let rest = header.split_once("on line ")?.1;
    rest.split(' ').next()?.parse().ok()
}

/// (message, hint) from a baked program's stderr. Messages may contain newlines.
fn baked_message(stderr: &str) -> (Option<String>, Option<String>) {
    let Some((_, rest)) = stderr.split_once("(while running)\n   ") else { return (None, None) };
    let rest = rest.strip_suffix('\n').unwrap_or(rest);
    match rest.split_once("\n   = hint: ") {
        Some((msg, hint)) => (Some(msg.to_string()), Some(hint.to_string())),
        None => (Some(rest.to_string()), None),
    }
}

#[test]
fn asm_programs_match_interpreter() {
    if !(cfg!(target_os = "linux") && cfg!(target_arch = "x86_64")) {
        eprintln!("🥔 skipping x86-64 assembly tests: they need x86-64 Linux");
        return;
    }
    if !have("as") || !have("ld") {
        eprintln!("🥔 skipping x86-64 assembly tests: 'as' and 'ld' (binutils) are not installed");
        return;
    }
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    ptl_files(&crate_dir.join("tests").join("asm"), &mut files);
    ptl_files(&crate_dir.join("tests").join("parity"), &mut files);
    ptl_files(&root().join("examples"), &mut files);
    assert!(!files.is_empty());
    let tmp = std::env::temp_dir().join(format!("potato-asm-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let chunks: Vec<Vec<PathBuf>> = files.chunks(files.len().div_ceil(8)).map(|c| c.to_vec()).collect();
    let failures: Vec<String> = std::thread::scope(|s| {
        let handles: Vec<_> = chunks
            .iter()
            .enumerate()
            .map(|(k, chunk)| {
                let tmp = tmp.clone();
                // The interpreter runs on these threads too, and deep programs (nested lists,
                // deep recursion) need more than the 2 MB default. The potato runner uses a big
                // stack for the same reason (main.rs, with_big_stack).
                std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, move || {
                    let mut fails = Vec::new();
                    for (i, path) in chunk.iter().enumerate() {
                        let name = format!("p{}_{}", k, i);
                        let label = path.strip_prefix(crate_dir).or_else(|_| path.strip_prefix(root())).unwrap_or(path).display().to_string();
                        let src = std::fs::read_to_string(path).unwrap();
                        let stdin = stdin_for(path);
                        let prog = match potatolang::parse_program(&src) {
                            Ok(p) => p,
                            Err(_) => continue, // syntax-error tests are not about the baker
                        };
                        let s_file = tmp.join(format!("{}.s", name));
                        let o_file = tmp.join(format!("{}.o", name));
                        let bin = tmp.join(&name);
                        std::fs::write(&s_file, bake(&prog, Target::Asm, "test.ptl")).unwrap();
                        let o = Command::new("as").arg(&s_file).arg("-o").arg(&o_file).output().unwrap();
                        if !o.status.success() {
                            fails.push(format!("{}: as failed\n{}", label, String::from_utf8_lossy(&o.stderr).lines().take(10).collect::<Vec<_>>().join("\n")));
                            continue;
                        }
                        let o = Command::new("ld").args(["-z", "noseparate-code", "--gc-sections", "-s", "-e", "_start"]).arg(&o_file).arg("-o").arg(&bin).output().unwrap();
                        if !o.status.success() {
                            fails.push(format!("{}: ld failed\n{}", label, String::from_utf8_lossy(&o.stderr)));
                            continue;
                        }
                        let mut child = Command::new(&bin)
                            .env("POTATO_SEED", "42")
                            .env("POTATO_NO_SLEEP", "1")
                            .stdin(Stdio::piped())
                            .stdout(Stdio::piped())
                            .stderr(Stdio::piped())
                            .spawn()
                            .unwrap();
                        let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
                        let out = child.wait_with_output().unwrap();
                        let got = String::from_utf8_lossy(&out.stdout).to_string();
                        let got_code = out.status.code().unwrap_or(-1);
                        let (want, want_code, want_msg, want_hint, want_line) = interpreter(&src, &stdin);
                        // A real process only keeps the low 8 bits of its exit code.
                        let want_code = want_code as u8 as i32;
                        let mut problems = Vec::new();
                        if norm(&got) != norm(&want) {
                            problems.push(format!("stdout differs\n--- interpreter\n{}\n--- asm\n{}", want, got));
                        }
                        if got_code != want_code {
                            problems.push(format!("exit code {} (interpreter: {})", got_code, want_code));
                        }
                        if want_code == 1 && got_code == 1 {
                            let stderr = String::from_utf8_lossy(&out.stderr);
                            let (msg, hint) = baked_message(&stderr);
                            if msg != want_msg || hint != want_hint {
                                problems.push(format!("error message differs\n  interpreter: {:?} / hint {:?}\n  asm:         {:?} / hint {:?}", want_msg, want_hint, msg, hint));
                            }
                            if baked_line(&stderr) != Some(want_line) {
                                problems.push(format!("error line differs: interpreter says line {}, asm says {:?}", want_line, baked_line(&stderr)));
                            }
                        }
                        if !problems.is_empty() {
                            fails.push(format!("{}: {}", label, problems.join("\n")));
                        }
                    }
                    fails
                }).unwrap()
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    let _ = std::fs::remove_dir_all(&tmp);
    assert!(failures.is_empty(), "🥔 {} x86-64 failure(s) out of {} programs:\n\n{}", failures.len(), files.len(), failures.join("\n\n"));
}
