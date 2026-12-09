//! P5 four-tier race. Successful tiers must agree before best-of-seven timing.
use crate::error::{envelope::Usage, render::Obj};
use std::{
    fs, path::PathBuf, process::{Command, Stdio},
    time::Instant,
};
pub fn dispatch(args: &[String]) -> Option<i32> {
    if args.first().map(String::as_str) != Some("race") { return None; }
    let json = args.iter().any(|a| a == "--json");
    let mut path = None;
    let mut seed = 0u64;
    let mut k = 1;
    while k < args.len() {
        match args[k].as_str() {
            "--json" | "--no-color" => {}
            "--seed" => {
                k += 1;
                let Some(n) =
                    args.get(k).and_then(|s|
                            s.parse().ok()) else {
                        return Some(usage("--seed needs an unsigned integer",
                                    json));
                    };
                seed = n;
            }
            a if a.starts_with('-') =>
                return Some(usage("unknown race option", json)),
            s => {
                if path.replace(s.to_string()).is_some() {
                    return Some(usage("race needs exactly one file", json));
                }
            }
        }
        k += 1;
    }
    let Some(path) =
        path else { return Some(usage("race needs a file", json)); };
    Some(run(&path, seed, json))
}
fn usage(msg: &str, json: bool) -> i32 {
    let u = Usage::new(msg, "potato race FILE [--seed N] [--json]");
    if json {
        println!("{}",u.to_json());
    } else { eprintln!("{}",u.to_text()); }
    2
}
fn run(path: &str, seed: u64, json: bool) -> i32 {
    let exe =
        match std::env::current_exe() {
            Ok(p) => p,
            Err(e) => return usage(&e.to_string(), json),
        };
    let scratch =
        std::env::temp_dir().join(format!("potato-p5-race-{}",std::process::id()));
    if let Err(e) = fs::create_dir_all(&scratch) {
        return usage(&e.to_string(), json);
    }
    let asm = scratch.join("program.s");
    let native = scratch.join("program");
    // The main bake command still has the legacy dialect adapter. Use the
    // existing Yukon emitter directly, without changing the baker's ownership.
    let built = fs::read_to_string(path).map_err(|e| e.to_string())
        .and_then(|source| crate::backends::asm::bake_source(&source, path)
            .map_err(|e| e.one_line()))
        .and_then(|code| fs::write(&asm, code).map_err(|e| e.to_string()));
    let mut asm_error = built.err();
    if asm_error.is_none() {
            for (tool, args) in
                [("as",
                            vec![asm.clone(),PathBuf::from("-o"),scratch.join("program.o")]),
                        ("ld",
                            vec![scratch.join("program.o"),PathBuf::from("-o"),native.clone()])]
                {
                match Command::new(tool).args(args).output() {
                    Ok(o) if o.status.success() => {}
                    Ok(o) => {
                        asm_error =
                            Some(String::from_utf8_lossy(&o.stderr).into_owned());
                        break;
                    }
                    Err(e) => { asm_error = Some(e.to_string()); break; }
                }
            }
    }
    let mut records = vec![];
    let mut runnable = vec![];
    let mut reference = None;
    let mut ok = true;
    // Preflight every available tier before timing any of them.
    for tier in ["interp", "vm", "jit", "asm"] {
        let unavailable = if tier == "jit" && !cfg!(feature = "jit") {
            Some("this build has no JIT support".to_string())
        } else if tier == "asm" { asm_error.clone() } else { None };
        if let Some(reason) = unavailable {
            records.push(Obj::new().str("tier", tier).bool("available", false)
                .str("reason", &reason).finish());
            continue;
        }
        let mut command = if tier == "asm" {
            Command::new(&native)
        } else {
            let mut c = Command::new(&exe);
            c.args(["run", path, "--tier", tier, "--seed", &seed.to_string(), "--no-sleep"]);
            c
        };
        command.env("POTATO_SEED", seed.to_string()).env("POTATO_NO_SLEEP", "1")
            .env("NO_COLOR", "1").stdin(Stdio::null());
        match command.output() {
            Ok(out) => {
                let observed = (out.stdout, out.status.code().unwrap_or(70));
                let same = reference.as_ref().is_none_or(|r| r == &observed);
                if reference.is_none() { reference = Some(observed.clone()); }
                ok &= same;
                runnable.push((tier, command, observed, same));
            }
            Err(e) => records.push(Obj::new().str("tier", tier).bool("available", false)
                .str("reason", &e.to_string()).finish()),
        }
    }
    for (tier, mut command, expected, preflight_same) in runnable {
        if !ok {
            records.push(Obj::new().str("tier", tier).bool("available", true)
                .bool("same_output", preflight_same).num("exit", expected.1).finish());
            continue;
        }
        let mut samples = vec![];
        let mut same = true;
        let mut failure = None;
        for _ in 0..7 {
            let start = Instant::now();
            match command.output() {
                Ok(out) => {
                    samples.push(start.elapsed().as_secs_f64() * 1000.);
                    same &= (out.stdout, out.status.code().unwrap_or(70)) == expected;
                }
                Err(e) => { failure = Some(e.to_string()); break; }
            }
        }
        if let Some(reason) = failure {
            ok = false;
            records.push(Obj::new().str("tier", tier).bool("available", true)
                .bool("same_output", false).str("reason", &reason).finish());
            continue;
        }
        ok &= same;
        let mut sorted = samples.clone();
        sorted.sort_by(f64::total_cmp);
        let mut record = Obj::new().str("tier", tier).bool("available", true)
            .bool("same_output", same).num("exit", expected.1);
        // A tier whose timed observations diverged must not publish a speedup.
        if same {
            record = record.raw("best_ms", &format!("{:.6}", sorted[0]))
                .raw("median_ms", &format!("{:.6}", sorted[sorted.len()/2]))
                .raw("samples_ms", &format!("{samples:?}"));
        }
        records.push(record.finish());
    }
    let _ = fs::remove_dir_all(scratch);
    if json {
        println!("{}", Obj::new().str("schema", "ptl.race/2").str("program", path)
            .num("seed", seed).bool("ok", ok)
            .raw("results", &format!("[{}]", records.join(","))).finish());
    } else {
        for record in records { println!("{record}"); }
    }
    if ok { 0 } else { 1 }
}
