//! The x86-64 garbage collector, under stress. Every program in tests/asm/gc/ plus a sample of
//! 60 other tests/asm programs is baked, assembled, linked and run natively with
//! POTATO_GC_STRESS=1 (a collection before EVERY allocation). Its stdout, exit code and error
//! message must match the interpreter. A second test runs a text that keeps growing (like
//! heavy_t16_big.ptl) and checks that its peak resident memory stays under 100 MB.
//! A third test checks that a program with many small holes still allocates quickly (the
//! free-list search must use exact-size bins, not walk every hole).
//! Needs x86-64 Linux with `as` and `ld` (it skips itself, with a note, anywhere else).

mod common;
use common::*;
use potatolang::backends::{bake, Target};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// How many programs from tests/asm (besides tests/asm/gc/) run under the collector.
const SAMPLE: usize = 60;

fn have(tool: &str) -> bool {
    Command::new(tool).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

fn supported() -> bool {
    if !(cfg!(target_os = "linux") && cfg!(target_arch = "x86_64")) {
        eprintln!("🥔 skipping x86-64 garbage collector tests: they need x86-64 Linux");
        return false;
    }
    if !have("as") || !have("ld") {
        eprintln!("🥔 skipping x86-64 garbage collector tests: 'as' and 'ld' (binutils) are not installed");
        return false;
    }
    true
}

/// Every .ptl file under a directory, sorted (the heavy_* programs are left out: they are big).
fn ptl_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            ptl_files(&p, out);
        } else if p.extension().map(|x| x == "ptl").unwrap_or(false) {
            let heavy = p.file_name().map(|n| n.to_string_lossy().starts_with("heavy_")).unwrap_or(false);
            if !heavy {
                out.push(p);
            }
        }
    }
}

/// (stdout, exit code, message, hint) from the interpreter.
fn interpreter(src: &str, stdin: &str) -> (String, i32, Option<String>, Option<String>) {
    let mut io = potatolang::BufferIo::new(stdin);
    let opts = potatolang::RunOptions { seed: Some(42), no_sleep: true, max_depth: 0, tree: false };
    match potatolang::run_program(src, &mut io, &opts) {
        Ok(c) => (io.output, c, None, None),
        Err(e) => (io.output, e.exit_code(), Some(e.message.clone()), e.hint.clone()),
    }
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

/// Bakes a program, assembles and links it. Returns the binary, or the reason it failed.
fn build(src: &str, dir: &Path, name: &str) -> Result<PathBuf, String> {
    let prog = potatolang::parse_program(src).map_err(|_| "syntax error".to_string())?;
    let s_file = dir.join(format!("{name}.s"));
    let o_file = dir.join(format!("{name}.o"));
    let bin = dir.join(name);
    std::fs::write(&s_file, bake(&prog, Target::Asm, "test.ptl")).map_err(|e| e.to_string())?;
    let o = Command::new("as").arg(&s_file).arg("-o").arg(&o_file).output().map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(format!("as failed\n{}", String::from_utf8_lossy(&o.stderr).lines().take(10).collect::<Vec<_>>().join("\n")));
    }
    let o = Command::new("ld").args(["-z", "noseparate-code", "--gc-sections", "-s", "-e", "_start"]).arg(&o_file).arg("-o").arg(&bin).output().map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(format!("ld failed\n{}", String::from_utf8_lossy(&o.stderr)));
    }
    Ok(bin)
}

#[test]
fn asm_programs_survive_the_collector_under_stress() {
    if !supported() {
        return;
    }
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    // Every gc program, then a deterministic sample of the other tests/asm programs.
    let mut gc_programs = Vec::new();
    ptl_files(&crate_dir.join("tests").join("asm").join("gc"), &mut gc_programs);
    let mut others = Vec::new();
    ptl_files(&crate_dir.join("tests").join("asm"), &mut others);
    others.retain(|p| !p.components().any(|c| c.as_os_str() == "gc"));
    let step = (others.len() / SAMPLE).max(1);
    let sample: Vec<PathBuf> = others.iter().step_by(step).take(SAMPLE).cloned().collect();
    let mut files = gc_programs.clone();
    files.extend(sample);
    assert!(!gc_programs.is_empty(), "tests/asm/gc has no programs");
    eprintln!("🥔 {} programs ({} in tests/asm/gc) run natively with POTATO_GC_STRESS=1", files.len(), gc_programs.len());
    let tmp = std::env::temp_dir().join(format!("potato-asm-gc-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let chunks: Vec<Vec<PathBuf>> = files.chunks(files.len().div_ceil(8)).map(|c| c.to_vec()).collect();
    let failures: Vec<String> = std::thread::scope(|s| {
        let handles: Vec<_> = chunks
            .iter()
            .enumerate()
            .map(|(k, chunk)| {
                let tmp = tmp.clone();
                // The interpreter runs on these threads too: give them the big stack that the
                // potato runner uses (main.rs, with_big_stack), not the 2 MB default.
                std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, move || {
                    let mut fails = Vec::new();
                    for (i, path) in chunk.iter().enumerate() {
                        let name = format!("g{}_{}", k, i);
                        let label = path.strip_prefix(crate_dir).unwrap_or(path).display().to_string();
                        let src = std::fs::read_to_string(path).unwrap();
                        let stdin = stdin_for(path);
                        let bin = match build(&src, &tmp, &name) {
                            Ok(b) => b,
                            Err(e) if e == "syntax error" => continue, // syntax-error tests are not about the baker
                            Err(e) => {
                                fails.push(format!("{}: {}", label, e));
                                continue;
                            }
                        };
                        let mut child = Command::new(&bin)
                            .env("POTATO_SEED", "42")
                            .env("POTATO_NO_SLEEP", "1")
                            .env("POTATO_GC_STRESS", "1")
                            .stdin(Stdio::piped())
                            .stdout(Stdio::piped())
                            .stderr(Stdio::piped())
                            .spawn()
                            .unwrap();
                        let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
                        let out = child.wait_with_output().unwrap();
                        let got = String::from_utf8_lossy(&out.stdout).to_string();
                        let got_code = out.status.code().unwrap_or(-1);
                        let (want, want_code, want_msg, want_hint) = interpreter(&src, &stdin);
                        // A real process only keeps the low 8 bits of its exit code.
                        let want_code = want_code as u8 as i32;
                        let mut problems = Vec::new();
                        if norm(&got) != norm(&want) {
                            problems.push(format!("stdout differs\n--- interpreter\n{}\n--- asm (POTATO_GC_STRESS=1)\n{}", want, got));
                        }
                        if got_code != want_code {
                            problems.push(format!("exit code {} (interpreter: {})", got_code, want_code));
                        }
                        if want_code == 1 && got_code == 1 {
                            let (msg, hint) = baked_message(&String::from_utf8_lossy(&out.stderr));
                            if msg != want_msg || hint != want_hint {
                                problems.push(format!("error message differs\n  interpreter: {:?} / hint {:?}\n  asm:         {:?} / hint {:?}", want_msg, want_hint, msg, hint));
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
    assert!(failures.is_empty(), "🥔 {} collector failure(s) out of {} programs:\n\n{}", failures.len(), files.len(), failures.join("\n\n"));
}

/// Waits for a child with wait4(2), so the kernel reports the peak resident size of THAT child.
#[cfg(target_os = "linux")]
mod peak {
    use std::process::Command;

    /// The part of `struct rusage` we read (x86-64 Linux layout). ru_maxrss is in kilobytes.
    #[repr(C)]
    struct Rusage {
        ru_utime: [i64; 2],
        ru_stime: [i64; 2],
        ru_maxrss: i64,
        rest: [i64; 13],
    }

    extern "C" {
        fn wait4(pid: i32, status: *mut i32, options: i32, rusage: *mut Rusage) -> i32;
    }

    /// Runs the command to the end. Returns (exit code, peak resident size in KB).
    pub fn run(cmd: &mut Command) -> Option<(i32, i64)> {
        let child = cmd.spawn().ok()?;
        let pid = child.id() as i32;
        let mut status: i32 = 0;
        let mut ru = Rusage { ru_utime: [0; 2], ru_stime: [0; 2], ru_maxrss: 0, rest: [0; 13] };
        // SAFETY: plain libc call with valid pointers to a status word and a correctly laid out struct.
        let r = unsafe { wait4(pid, &mut status, 0, &mut ru) };
        drop(child); // wait4 has reaped it already
        if r != pid {
            return None;
        }
        let code = if status & 0x7f == 0 { (status >> 8) & 0xff } else { -1 };
        Some((code, ru.ru_maxrss))
    }
}

#[cfg(target_os = "linux")]
#[test]
fn growing_text_stays_under_100_mb() {
    if !supported() {
        return;
    }
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let src_path = crate_dir.join("tests").join("asm").join("text").join("heavy_t16_big.ptl");
    let src = std::fs::read_to_string(&src_path).unwrap();
    let tmp = std::env::temp_dir().join(format!("potato-asm-gc-rss-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let bin = build(&src, &tmp, "growing").unwrap_or_else(|e| panic!("could not build heavy_t16_big: {e}"));
    let out_path = tmp.join("growing.out");
    let mut cmd = Command::new(&bin);
    cmd.env("POTATO_SEED", "42")
        .env("POTATO_NO_SLEEP", "1")
        .env_remove("POTATO_GC_STRESS") // the memory check is about the normal collector, not the torture mode
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(&out_path).unwrap())
        .stderr(Stdio::null());
    let (code, peak_kb) = peak::run(&mut cmd).expect("the baked program did not run");
    let got = std::fs::read_to_string(&out_path).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&tmp);
    let (want, want_code, _, _) = interpreter(&src, "");
    assert_eq!(code, want_code, "exit code of the baked growing text");
    assert!(norm(&got) == norm(&want), "the baked growing text prints something else than the interpreter");
    eprintln!("🥔 growing text (heavy_t16_big): peak resident memory {} KB", peak_kb);
    assert!(peak_kb < 100 * 1024, "the growing text peaked at {} KB of resident memory (limit 100 MB)", peak_kb);
}

/// The free-list search must not walk every small hole one by one. This program leaves a great
/// many single 32-byte holes between its survivors, then makes 48-byte blocks that no hole fits.
/// With a linear walk it took about a minute; with exact-size bins it takes well under a second.
#[cfg(target_os = "linux")]
#[test]
fn many_holes_do_not_slow_allocation() {
    if !supported() {
        return;
    }
    let src = r#"# Survivors and garbage alternate in memory: every 1-character text that is kept has one dropped
# 1-character text right after it, so a collection leaves a great many single holes of that size.
# Then 20-character texts are made: each needs a block that none of those holes fits.
var keep = []
for i in 0..700000
    let kept = "x" * 1                             # a 32-byte block, kept
    keep += kept
    let dropped = "y" * 1                          # a 32-byte block, thrown away at once
end
var longer = 0
for j in 0..100000
    let text = "z" * 20                            # a 48-byte block
    longer += len(text)
end
say "Kept {len(keep)} tiny texts, and the longer texts add up to {longer} characters."
"#;
    let tmp = std::env::temp_dir().join(format!("potato-asm-gc-holes-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let bin = build(src, &tmp, "holes").unwrap_or_else(|e| panic!("could not build the holes program: {e}"));
    let out_path = tmp.join("holes.out");
    let mut child = Command::new(&bin)
        .env("POTATO_SEED", "42")
        .env("POTATO_NO_SLEEP", "1")
        .env_remove("POTATO_GC_STRESS") // the torture mode would collect 700000 times: not this test
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(&out_path).unwrap())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let started = std::time::Instant::now();
    let limit = std::time::Duration::from_secs(30);
    let code = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status.code();
        }
        if started.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the holes program was still running after 30 s: the free-list search has become slow again");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    let got = std::fs::read_to_string(&out_path).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&tmp);
    assert_eq!(code, Some(0), "exit code of the holes program");
    assert_eq!(norm(&got), "Kept 700000 tiny texts, and the longer texts add up to 2000000 characters.\n");
}
