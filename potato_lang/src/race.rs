//! `potato race`: bake one program into every backend and let them race. 🥔🏁
//!
//! Every racer gets the same seed and no sleeps, so they must all print the same thing. The
//! race on screen is a replay of the real timings, squeezed into a few seconds.

use super::{build_native, python_cmd, read_file, say, tool_exists, Style};
use potatolang::backends::{bake, bake_with_source, Target};
use potatolang::parse_program;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

struct Racer {
    name: &'static str,
    cmd: Option<Command>,
    note: String,
    ms: Option<f64>,
    same: Option<bool>,
}

fn racer(name: &'static str, cmd: Option<Command>, note: impl Into<String>) -> Racer {
    Racer { name, cmd, note: note.into(), ms: None, same: None }
}

/// Run a command (no stdin, no sleeps, the given seed). Returns (stdout, exit code, ms).
fn time_run(cmd: &mut Command, seed: u64) -> Option<(Vec<u8>, i32, f64)> {
    cmd.env("POTATO_SEED", seed.to_string()).env("POTATO_NO_SLEEP", "1").env("NO_COLOR", "1").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut best: Option<(Vec<u8>, i32, f64)> = None;
    for round in 0..3 {
        let start = Instant::now();
        let out = cmd.output().ok()?;
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        let better = best.as_ref().map(|b| ms < b.2).unwrap_or(true);
        if better {
            best = Some((out.stdout, out.status.code().unwrap_or(-1), ms));
        }
        // Slow programs only run once; quick ones get the best of three.
        if round == 0 && ms > 300.0 {
            break;
        }
    }
    best
}

fn fmt_ms(ms: f64) -> String {
    if ms < 10.0 {
        format!("{:.2} ms", ms)
    } else if ms < 1000.0 {
        format!("{:.1} ms", ms)
    } else {
        format!("{:.2} s", ms / 1000.0)
    }
}

fn group_digits(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn cmd_race(path: &str, seed: u64, json: bool, style: Style) -> i32 {
    let src = match read_file(path) {
        Ok(s) => s,
        Err(c) => return c,
    };
    let prog = match parse_program(&src) {
        Ok(p) => p,
        Err(e) => {
            eprint!("{}", e.render(path, &src, style.color));
            return 2;
        }
    };
    let tmp = std::env::temp_dir().join(format!("potato-race-{}", std::process::id()));
    if let Err(e) = fs::create_dir_all(&tmp) {
        say(&format!("I couldn't make a scratch folder: {}", e));
        return 3;
    }
    let file_name = Path::new(path).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string());
    if !json {
        say(&format!("Lining up the racers for {} ...", file_name));
    }

    let mut racers: Vec<Racer> = Vec::new();

    // The interpreters: this very program, running the file with the bytecode VM (the
    // default) and with the tree walker (the reference).
    for (name, tree) in [("Bytecode VM", false), ("Tree walker", true)] {
        match std::env::current_exe() {
            Ok(exe) => {
                let mut c = Command::new(exe);
                c.arg("run").arg(path).arg("--seed").arg(seed.to_string()).arg("--no-sleep").arg("--no-color");
                if tree {
                    c.arg("--tree");
                }
                racers.push(racer(name, Some(c), ""));
            }
            Err(_) => racers.push(racer(name, None, "(could not find myself)")),
        }
    }

    // x86-64 assembly, cooked into a native program.
    let s_path = tmp.join("race.s");
    let asm_racer = if !(cfg!(target_os = "linux") && cfg!(target_arch = "x86_64")) {
        racer("x86-64 asm (native)", None, "(needs x86-64 Linux)")
    } else if !tool_exists("as") || !tool_exists("ld") {
        racer("x86-64 asm (native)", None, "(needs binutils: as + ld)")
    } else if fs::write(&s_path, bake_with_source(&prog, Target::Asm, &file_name, Some(&src))).is_err() {
        racer("x86-64 asm (native)", None, "(could not write the .s file)")
    } else {
        match build_native(&s_path, &tmp.join("race_asm")) {
            Ok(bin) => {
                let size = fs::metadata(&bin).map(|m| m.len()).unwrap_or(0);
                racer("x86-64 asm (native)", Some(Command::new(bin)), format!("{}-byte binary, no libc", group_digits(size)))
            }
            Err(e) => racer("x86-64 asm (native)", None, format!("(build failed: {})", e.lines().next().unwrap_or(""))),
        }
    };
    racers.push(asm_racer);

    // Rust, compiled with rustc -O (compile time is not part of the race).
    if tool_exists("rustc") {
        let rs = tmp.join("race.rs");
        let bin = tmp.join(if cfg!(windows) { "race_rs.exe" } else { "race_rs" });
        if !json {
            say("Warming up the Rust oven (rustc -O) ...");
        }
        let ok = fs::write(&rs, bake(&prog, Target::Rust, &file_name)).is_ok()
            && Command::new("rustc").arg("-O").arg(&rs).arg("-o").arg(&bin).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
        racers.push(if ok { racer("Rust (rustc -O)", Some(Command::new(&bin)), "") } else { racer("Rust (rustc -O)", None, "(rustc failed)") });
    } else {
        racers.push(racer("Rust (rustc -O)", None, "(rustc is not installed)"));
    }

    // JavaScript on node.
    if tool_exists("node") {
        let js = tmp.join("race.js");
        let _ = fs::write(&js, bake(&prog, Target::Js, &file_name));
        let mut c = Command::new("node");
        c.arg(&js);
        racers.push(racer("JavaScript (node)", Some(c), ""));
    } else {
        racers.push(racer("JavaScript (node)", None, "(node is not installed)"));
    }

    // Python.
    let py = python_cmd();
    if tool_exists(py) {
        let p = tmp.join("race.py");
        let _ = fs::write(&p, bake(&prog, Target::Python, &file_name));
        let mut c = Command::new(py);
        c.arg(&p);
        racers.push(racer("Python", Some(c), ""));
    } else {
        racers.push(racer("Python", None, "(python3 is not installed)"));
    }

    // Run them, one at a time so they don't fight over the CPU.
    let mut reference: Option<(Vec<u8>, i32)> = None;
    for r in racers.iter_mut() {
        if let Some(cmd) = r.cmd.as_mut() {
            if !json && io::stderr().is_terminal() {
                eprint!("\r\x1b[K🥔 {} is running ...", r.name);
                let _ = io::stderr().flush();
            }
            if let Some((out, code, ms)) = time_run(cmd, seed) {
                r.ms = Some(ms);
                match &reference {
                    None => reference = Some((out, code)),
                    Some((want, want_code)) => r.same = Some(*want == out && *want_code == code),
                }
            }
        }
    }
    if !json && io::stderr().is_terminal() {
        eprint!("\r\x1b[K");
    }
    let _ = fs::remove_dir_all(&tmp);

    let interp_ms = racers[0].ms;
    let mut order: Vec<usize> = (0..racers.len()).filter(|&i| racers[i].ms.is_some()).collect();
    order.sort_by(|&a, &b| racers[a].ms.partial_cmp(&racers[b].ms).unwrap());

    if json {
        let items: Vec<String> = racers
            .iter()
            .filter(|r| r.ms.is_some())
            .map(|r| {
                format!(
                    "{{\"name\": \"{}\", \"ms\": {:.3}, \"same_output\": {}, \"note\": \"{}\"}}",
                    r.name,
                    r.ms.unwrap(),
                    r.same.map(|b| b.to_string()).unwrap_or_else(|| "null".into()),
                    r.note.replace('"', "'")
                )
            })
            .collect();
        println!("{{\"program\": \"{}\", \"seed\": {}, \"results\": [{}]}}", file_name.replace('"', "'"), seed, items.join(", "));
        return 0;
    }

    let animate = io::stdout().is_terminal() && style.color;
    if animate {
        replay(&racers, style);
    }

    println!();
    println!("{}", style.gold(&format!("🏁 The results for {} (seed {})", file_name, seed)));
    for (place, &i) in order.iter().enumerate() {
        let r = &racers[i];
        let ms = r.ms.unwrap();
        let speed = match interp_ms {
            Some(base) if i != 0 && ms > 0.0 => format!("{:>7.1}x faster", base / ms),
            Some(_) if i == 0 => "   (the reference)".to_string(),
            _ => String::new(),
        };
        let speed = if speed.contains("faster") && interp_ms.map(|b| b < ms).unwrap_or(false) {
            format!("{:>7.1}x slower", ms / interp_ms.unwrap())
        } else {
            speed
        };
        let check = match r.same {
            Some(true) => style.green("✓ same output"),
            Some(false) => style.red("✗ DIFFERENT output"),
            None => String::new(),
        };
        let medal = ["🥇", "🥈", "🥉"].get(place).copied().unwrap_or("  ");
        println!("  {} {:<20} {:>10}  {:<18} {}  {}", medal, r.name, fmt_ms(ms), speed, check, style.dim(&r.note));
    }
    for r in racers.iter().filter(|r| r.ms.is_none()) {
        println!("     {:<20} {:>10}  {}", r.name, "-", style.dim(if r.note.is_empty() { "(did not finish)" } else { &r.note }));
    }
    let all_same = racers.iter().all(|r| r.same != Some(false));
    if !all_same {
        say("Some racers printed something different. That's a bug in a baker: please report it!");
        return 1;
    }
    0
}

/// Replay the race on the terminal: the slowest racer crosses the line after about 3 seconds.
fn replay(racers: &[Racer], style: Style) {
    const WIDTH: usize = 36;
    let slowest = racers.iter().filter_map(|r| r.ms).fold(0.0f64, f64::max).max(0.001);
    let total = Duration::from_millis(3000);
    let lanes: Vec<&Racer> = racers.iter().filter(|r| r.ms.is_some()).collect();
    let start = Instant::now();
    let mut first = true;
    loop {
        let t = start.elapsed().as_secs_f64() / total.as_secs_f64();
        if !first {
            print!("\x1b[{}A", lanes.len());
        }
        first = false;
        for r in &lanes {
            let finish = r.ms.unwrap() / slowest;
            let p = if finish <= 0.0 { 1.0 } else { (t / finish).min(1.0) };
            let pos = (p * WIDTH as f64).round() as usize;
            let track = format!("{}🥔{}", "·".repeat(pos), " ".repeat(WIDTH - pos));
            let tail = if p >= 1.0 { format!("🏁 {}", fmt_ms(r.ms.unwrap())) } else { String::new() };
            println!("  {:<20} {}{}{} {}\x1b[K", r.name, style.dim("|"), track, style.dim("|"), style.gold(&tail));
        }
        let _ = io::stdout().flush();
        if t >= 1.0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}
