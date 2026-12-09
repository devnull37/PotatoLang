//! Parity tests: baked JavaScript, Python, Rust and x86-64 assembly must print exactly what the
//! interpreter prints. Each backend is skipped (with a note) when its tool (node, python3, rustc,
//! as + ld) is not installed. The assembly backend only runs on x86-64 Linux.
//! Set POTATO_SKIP_BACKENDS=1 to skip all of them.

mod common;
use common::*;
use potatolang::backends::{bake, Target};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn have(tool: &str) -> bool {
    Command::new(tool).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

fn run_with_stdin(mut cmd: Command, stdin: &str) -> (String, i32) {
    cmd.env("POTATO_SEED", "42").env("POTATO_NO_SLEEP", "1").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn");
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    (String::from_utf8_lossy(&out.stdout).to_string(), out.status.code().unwrap_or(-1))
}

fn all_programs() -> Vec<(String, PathBuf)> {
    let mut v = programs(&root().join("examples"));
    v.extend(programs(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("parity")));
    v
}

/// The interpreter's stdout and exit code (errors go to stderr in real runs, so leave them out).
fn interpreter(src: &str, stdin: &str) -> (String, i32) {
    let mut io = potatolang::BufferIo::new(stdin);
    let opts = potatolang::RunOptions { seed: Some(42), no_sleep: true, max_depth: 0, tree: false };
    let code = match potatolang::run_program(src, &mut io, &opts) {
        Ok(c) => c,
        Err(e) => e.exit_code(),
    };
    (io.output, code)
}

fn check_backend(target: Target, tool: &str) {
    if std::env::var("POTATO_SKIP_BACKENDS").map(|v| v == "1").unwrap_or(false) {
        return;
    }
    if !have(tool) {
        eprintln!("🥔 skipping {} parity tests: '{}' is not installed", target.name(), tool);
        return;
    }
    let tmp = std::env::temp_dir().join(format!("potato-parity-{}-{}", target.extension(), std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let progs = all_programs();
    let failures: Vec<String> = std::thread::scope(|s| {
        let handles: Vec<_> = progs
            .iter()
            .map(|(name, path)| {
                let tmp = tmp.clone();
                s.spawn(move || -> Option<String> {
                    let src = std::fs::read_to_string(path).unwrap();
                    let stdin = stdin_for(path);
                    let prog = potatolang::parse_program(&src).unwrap();
                    let code = bake(&prog, target, &format!("{}.ptl", name));
                    let file = tmp.join(format!("{}.{}", name, target.extension()));
                    std::fs::write(&file, code).unwrap();
                    let cmd = match target {
                        Target::Js => {
                            let mut c = Command::new("node");
                            c.arg(&file);
                            c
                        }
                        Target::Python => {
                            let mut c = Command::new(tool);
                            c.arg(&file);
                            c
                        }
                        Target::Asm => {
                            let bin = tmp.join(name);
                            let obj = tmp.join(format!("{}.o", name));
                            let o = Command::new("as").arg(&file).arg("-o").arg(&obj).output().unwrap();
                            if !o.status.success() {
                                return Some(format!("{}: as failed\n{}", name, String::from_utf8_lossy(&o.stderr).lines().take(20).collect::<Vec<_>>().join("\n")));
                            }
                            let o = Command::new("ld").args(["-z", "noseparate-code", "--gc-sections", "-s", "-e", "_start"]).arg(&obj).arg("-o").arg(&bin).output().unwrap();
                            if !o.status.success() {
                                return Some(format!("{}: ld failed\n{}", name, String::from_utf8_lossy(&o.stderr)));
                            }
                            Command::new(bin)
                        }
                        Target::Rust => {
                            let bin = tmp.join(format!("{}{}", name, std::env::consts::EXE_SUFFIX));
                            let o = Command::new("rustc").arg("-C").arg("opt-level=1").arg(&file).arg("-o").arg(&bin).output().unwrap();
                            if !o.status.success() {
                                return Some(format!("{}: rustc failed\n{}", name, String::from_utf8_lossy(&o.stderr)));
                            }
                            Command::new(bin)
                        }
                    };
                    let (got, got_code) = run_with_stdin(cmd, &stdin);
                    let (want, want_code) = interpreter(&src, &stdin);
                    let want_code = want_code as u8 as i32; // a process keeps 8 bits of its exit code
                    if norm(&got) != norm(&want) || got_code != want_code {
                        return Some(format!("{} ({}): exit {} vs {}\n--- interpreter\n{}\n--- baked\n{}", name, target.name(), want_code, got_code, want, got));
                    }
                    None
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().unwrap()).collect()
    });
    let _ = std::fs::remove_dir_all(&tmp);
    assert!(failures.is_empty(), "🥔 {} {} parity failure(s):\n\n{}", failures.len(), target.name(), failures.join("\n\n"));
}

#[test]
fn javascript_matches_interpreter() {
    check_backend(Target::Js, "node");
}

#[test]
fn python_matches_interpreter() {
    let py = if have("python3") { "python3" } else { "python" };
    check_backend(Target::Python, py);
}

#[test]
fn rust_matches_interpreter() {
    check_backend(Target::Rust, "rustc");
}

#[test]
fn asm_matches_interpreter() {
    if !(cfg!(target_os = "linux") && cfg!(target_arch = "x86_64")) {
        eprintln!("🥔 skipping x86-64 assembly parity tests: they need x86-64 Linux");
        return;
    }
    if !have("ld") {
        eprintln!("🥔 skipping x86-64 assembly parity tests: 'ld' is not installed");
        return;
    }
    check_backend(Target::Asm, "as");
}
