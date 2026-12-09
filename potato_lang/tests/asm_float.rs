//! Fuzzing the x86-64 float runtime (src/backends/asm/rt_float.s) against Rust itself.
//!
//! The harness (tests/asm/float_harness.s) is linked with the runtime and reads one request
//! per line on stdin. This test writes the requests, runs the harness, and compares every
//! answer with what Rust says:
//!   (a) sb_float          vs  value::format_float          (must match exactly)
//!   (b) p_parse_number    vs  interp::parse_number         (must match exactly; includes the
//!                             exact decimal midpoints between neighbouring doubles)
//!   (c) p_fmodf           vs  a % b                        (must match exactly)
//!   (d) p_powf            vs  a.powf(b)                    (exact when the result is exact,
//!                                                           else <= 1 ULP and < 0.5% differ)
//! Every call is also checked by the harness itself (hx_guard): callee-saved registers, the
//! x87 control word and the x87 stack. A broken call shows up as a " !GUARD" mark, which is
//! a mismatch here.
//! Needs x86-64 Linux with `as` and `ld`; it skips itself (with a note) without them.
//! Run: POTATO_ASM_RUNTIME_DIR=src/backends/asm cargo test --release --test asm_float -- --nocapture

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use potatolang::interp::parse_number;
use potatolang::value::{format_float, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// splitmix64: a small, seeded, deterministic generator (no crates).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    /// A random bit pattern of a finite double (no NaN, no infinity).
    fn finite_bits(&mut self) -> u64 {
        loop {
            let b = self.next();
            if (b >> 52) & 0x7FF != 0x7FF {
                return b;
            }
        }
    }
}

const SIGN: u64 = 0x8000_0000_0000_0000;
const INF_BITS: u64 = 0x7FF0_0000_0000_0000;
const NAN_BITS: u64 = 0x7FF8_0000_0000_0000;

fn have(tool: &str) -> bool {
    Command::new(tool).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

/// Bakes the harness into an executable under `dir`. Returns None when binutils are missing.
fn build_harness(dir: &Path) -> Option<PathBuf> {
    if !have("as") || !have("ld") {
        eprintln!("🥔 skipping float runtime tests: 'as' and 'ld' (binutils) are not installed");
        return None;
    }
    // The runtime parts are read from this folder at run time (no rebuild needed for .s edits).
    if std::env::var_os("POTATO_ASM_RUNTIME_DIR").is_none() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("backends").join("asm");
        std::env::set_var("POTATO_ASM_RUNTIME_DIR", dir);
    }
    let src = potatolang::backends::asm::harness_source(include_str!("asm/float_harness.s"), false);
    std::fs::create_dir_all(dir).unwrap();
    let s_path = dir.join("float_harness.s");
    let o_path = dir.join("float_harness.o");
    let bin = dir.join("float_harness");
    std::fs::write(&s_path, src).unwrap();
    let a = Command::new("as").arg(&s_path).arg("-o").arg(&o_path).output().unwrap();
    assert!(a.status.success(), "as failed:\n{}", String::from_utf8_lossy(&a.stderr));
    let l = Command::new("ld").args(["-z", "noseparate-code", "--gc-sections", "-s", "-e", "_start"]).arg(&o_path).arg("-o").arg(&bin).output().unwrap();
    assert!(l.status.success(), "ld failed:\n{}", String::from_utf8_lossy(&l.stderr));
    Some(bin)
}

/// Runs the harness on `input` (one request per line) and returns its output text.
fn run_harness(bin: &Path, input: &str) -> String {
    let mut child = Command::new(bin).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let data = input.as_bytes().to_vec();
    // Write from another thread: the harness reads all of stdin before it answers.
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&data);
    });
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(out.status.success(), "the harness died: {:?}\nstderr: {}", out.status, String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

/// Compares the answer lines with the expected ones. Prints the first 20 failures.
fn compare_lines(name: &str, inputs: &[String], expected: &[String], got: &str) -> usize {
    let got_lines: Vec<&str> = got.split('\n').collect();
    assert!(got_lines.len() >= inputs.len(), "{}: only {} answers for {} requests", name, got_lines.len(), inputs.len());
    let mut bad = 0;
    for (i, (inp, exp)) in inputs.iter().zip(expected).enumerate() {
        let g = got_lines[i];
        if g != exp {
            bad += 1;
            if bad <= 20 {
                println!("  {} FAIL #{}: input {:?}\n      expected {:?}\n      got      {:?}", name, i, inp, exp, g);
            }
        }
    }
    println!("{}: {} cases, {} mismatches", name, inputs.len(), bad);
    bad
}

/// Compares 16-hex-digit answers with the expected bit patterns. Every NaN counts as the same
/// answer (the sign and payload of a NaN are not part of the contract). Prints 20 failures.
fn compare_bits(name: &str, inputs: &[String], expected: &[u64], got: &str) -> usize {
    let got_lines: Vec<&str> = got.split('\n').collect();
    assert!(got_lines.len() >= inputs.len(), "{}: only {} answers for {} requests", name, got_lines.len(), inputs.len());
    let mut bad = 0;
    for (i, (inp, want)) in inputs.iter().zip(expected).enumerate() {
        let g = got_lines[i];
        let got_bits = u64::from_str_radix(g, 16).ok();
        let same = match got_bits {
            Some(gb) => {
                let (wn, gn) = (f64::from_bits(*want).is_nan(), f64::from_bits(gb).is_nan());
                if wn || gn {
                    wn && gn
                } else {
                    gb == *want
                }
            }
            None => false,
        };
        if !same {
            bad += 1;
            if bad <= 20 {
                println!("  {} FAIL #{}: input {}\n      expected {:016x} ({:e})\n      got      {:?} ({:?})", name, i, inp, want, f64::from_bits(*want), g, got_bits.map(f64::from_bits));
            }
        }
    }
    println!("{}: {} cases, {} mismatches", name, inputs.len(), bad);
    bad
}

/// The answer text for an interpreter parse result, in the harness format.
fn parse_answer(v: Option<Value>) -> String {
    match v {
        Some(Value::Int(n)) => format!("I {}", n),
        Some(Value::Float(f)) => format!("F {:016x}", f.to_bits()),
        Some(_) => unreachable!("parse_number gives numbers only"),
        None => "N".to_string(),
    }
}

/// Makes one parse request: plain text when it has no newline, else the hex form.
fn parse_request(s: &str) -> String {
    if !s.contains('\n') && !s.contains('\r') {
        format!("P {}", s)
    } else {
        let hex: String = s.bytes().map(|b| format!("{:02x}", b)).collect();
        format!("Q {}", hex)
    }
}

/// Decimal digits of an exact expansion, for building random long numbers.
fn random_long_number(rng: &mut Rng) -> String {
    let len = 1 + (rng.next() % 1000) as usize;
    let mut s = String::new();
    if rng.next() % 3 == 0 {
        s.push('-');
    }
    let point = (rng.next() as usize) % (len + 1);
    for i in 0..len {
        if i == point {
            s.push('.');
        }
        let d = if rng.next() % 4 == 0 { 0 } else { rng.next() % 10 };
        s.push((b'0' + d as u8) as char);
    }
    if point == len {
        s.push('.');
    }
    if rng.next() % 2 == 0 {
        let e = (rng.next() % 800) as i64 - 400;
        s.push_str(&format!("e{}", e));
    }
    s
}

/// (m, q) with x = m * 2^q for a positive finite double (subnormals included).
fn decompose(bits: u64) -> (u64, i32) {
    let e = ((bits >> 52) & 0x7FF) as i32;
    let f = bits & 0x000F_FFFF_FFFF_FFFF;
    if e == 0 {
        (f, -1074)
    } else {
        (f | (1u64 << 52), e - 1075)
    }
}

/// The exact decimal text of (2m+1) * 2^(q-1): the midpoint between the double x = m*2^q and
/// the next double up. Written as "digits.digits", so the parser takes the float path.
fn exact_midpoint_text(m: u64, q: i32) -> String {
    let e = q - 1;
    // base 1e9 limbs, least significant first
    let mut limbs: Vec<u64> = Vec::new();
    let mut x = 2 * m as u128 + 1;
    while x > 0 {
        limbs.push((x % 1_000_000_000) as u64);
        x /= 1_000_000_000;
    }
    // (2m+1) * 2^e: for e >= 0 that is an integer; for e < 0 it is (2m+1) * 5^-e shifted by -e
    // places in decimal, because 2^e = 5^-e / 10^-e.
    let (base, chunk) = if e >= 0 { (2u64, 29) } else { (5u64, 12) };
    let mut left = e.abs();
    while left > 0 {
        let take = left.min(chunk);
        let f = base.pow(take as u32);
        let mut carry = 0u64;
        for l in limbs.iter_mut() {
            let v = *l * f + carry;
            *l = v % 1_000_000_000;
            carry = v / 1_000_000_000;
        }
        while carry > 0 {
            limbs.push(carry % 1_000_000_000);
            carry /= 1_000_000_000;
        }
        left -= take;
    }
    let mut digits = String::new();
    for (i, l) in limbs.iter().rev().enumerate() {
        if i == 0 {
            digits.push_str(&l.to_string());
        } else {
            digits.push_str(&format!("{:09}", l));
        }
    }
    if e >= 0 {
        format!("{}.0", digits)
    } else {
        let shift = (-e) as usize;
        if digits.len() <= shift {
            format!("0.{}{}", "0".repeat(shift - digits.len()), digits)
        } else {
            let cut = digits.len() - shift;
            format!("{}.{}", &digits[..cut], &digits[cut..])
        }
    }
}

/// Three texts around the midpoint above the double `bits`: the exact midpoint (a tie), a
/// little above it, and a little below it (the last non-zero digit goes down by one).
fn midpoint_texts(bits: u64) -> [String; 3] {
    let (m, q) = decompose(bits);
    let mid = exact_midpoint_text(m, q);
    let above = format!("{}1", mid);
    let mut below_bytes = mid.clone().into_bytes();
    if let Some(i) = below_bytes.iter().rposition(|&c| (b'1'..=b'9').contains(&c)) {
        below_bytes[i] -= 1;
    }
    let below = String::from_utf8(below_bytes).unwrap();
    [mid, above, below]
}

/// The bits of 2^e for -1074 <= e <= 1023.
fn pow2_bits(e: i32) -> u64 {
    if e >= -1022 {
        ((e + 1023) as u64) << 52
    } else {
        1u64 << (e + 1074)
    }
}

#[test]
fn float_runtime_matches_rust() {
    let dir = std::env::temp_dir().join(format!("potato-float-test-{}", std::process::id()));
    let Some(bin) = build_harness(&dir) else { return };
    let mut rng = Rng(0x5EED_F10A_7000_0001);
    let mut total_bad = 0usize;

    // ---------------------------------------------------------------- (a) sb_float
    {
        let mut bits: Vec<u64> = vec![
            0,
            SIGN,                                               // -0.0
            1,                                                  // min subnormal
            0x000F_FFFF_FFFF_FFFF,                              // max subnormal
            0x0010_0000_0000_0000,                              // min normal
            0x7FEF_FFFF_FFFF_FFFF,                              // max finite
            0xFFEF_FFFF_FFFF_FFFF,                              // -max finite
            1.0f64.to_bits(),
            0.1f64.to_bits(),
            0.2f64.to_bits(),
            0.3f64.to_bits(),
            (1.0f64 / 3.0).to_bits(),
            1e16f64.to_bits(),
            1e16f64.to_bits() - 1,
            1e16f64.to_bits() + 1,
            1e-4f64.to_bits(),
            1e-4f64.to_bits() - 1,
            1e-4f64.to_bits() + 1,
            (2f64.powi(53)).to_bits(),
            (2f64.powi(53) - 1.0).to_bits(),
            (2f64.powi(53) + 2.0).to_bits(),
            9007199254740993f64.to_bits(),
        ];
        for k in -323..=308 {
            let p: f64 = format!("1e{}", k).parse().unwrap();
            bits.push(p.to_bits());
            bits.push((-p).to_bits());
            bits.push((2f64.powi(k.clamp(-1074, 1023))).to_bits());
        }
        // every power of two, and the neighbours of each one (the F == 0 decoding path)
        for e in -1074..=1023 {
            let p = pow2_bits(e);
            bits.push(p);
            bits.push(p + 1);
            bits.push(p - 1);
            bits.push(p | SIGN);
        }
        // exact ties in the shortest digits: Rust rounds them up (2^50 + 0.25 prints as ...624.3)
        for b in [0x4310_0000_0000_0001u64, 0x4300_0000_0000_0001, 0x42F0_0000_0000_0001, 0x4320_0000_0000_0001] {
            bits.push(b);
        }
        for j in 1..=8 {
            for _ in 0..3_000 {
                // an odd 53-bit numerator times 2^-(j+1): about one in sixteen of these is a tie
                let o = (rng.next() % (1u64 << 53)) | 1;
                bits.push((o as f64 * 2f64.powi(-(j + 1))).to_bits());
            }
        }
        // subnormals: random ones, and the first and last few thousand of them
        for _ in 0..20_000 {
            bits.push((rng.next() & 0x000F_FFFF_FFFF_FFFF) | (rng.next() & SIGN));
        }
        for f in 1..3000u64 {
            bits.push(f);
            bits.push(0x000F_FFFF_FFFF_FFFF - f);
        }
        for _ in 0..300_000 {
            bits.push(rng.finite_bits());
        }
        let inputs: Vec<String> = bits.iter().map(|b| format!("F {:016x}", b)).collect();
        let expected: Vec<String> = bits.iter().map(|b| format_float(f64::from_bits(*b))).collect();
        let mut input = inputs.join("\n");
        input.push('\n');
        let got = run_harness(&bin, &input);
        total_bad += compare_lines("format (sb_float)", &inputs, &expected, &got);
    }

    // ---------------------------------------------------------------- (b) p_parse_number
    {
        let mut texts: Vec<String> = Vec::new();
        for s in [
            "0", "-0", "007", "+5", "-9223372036854775808", "9223372036854775808", "1e400", "1e-400",
            "2.5e-324", "4.9406564584124654e-324", "2.4703282292062327e-324", "2.4703282292062328e-324",
            "1.7976931348623157e308", "1.7976931348623158e308", "1.7976931348623159e308", ".5", "5.", ".", "e5",
            "1e", "1e+", "1_000", " 42 ", "\t3.5\n", "1.5E3", "--1", "1.2.3", "+-5", "-.5", "+.5e+3", "1e-5",
            "1e+5", "inf", "NaN", "infinity", "", " ", "-", "+", "0x1A", "9223372036854775807",
            "-9223372036854775809", "1e308", "1e309", "0e400", "-0e400", "-0.0", "+0.0",
            "123456789012345678901234567890", "1e1000000000000000000000", "0.000e-99999999999999999999",
            "\u{a0}12\u{3000}", "1\u{2003}", "\u{feff}1", "12e", "12e-", "12e+5x",
            // more of the same kind: Unicode white space, signs, exponent edge cases
            "\u{85}5\u{85}", "\u{1680}-2.5\u{2029}", "\u{200b}5", "\u{180e}5", "5\u{202f}", "\u{205f}\u{3000}",
            "\u{3000}", "- 5", "+ 5", "1 e5", "1e5 ", " 1e5", "1e5e5", "1e5.5", "1..", "..5", "5.e3", ".e3",
            "00.5", "-00", "+0", "-0.", "1e00000000000000000000000000000000000000000000000000000000000000005",
            "1e-00000000000000000000000000000000000000000000000000000000000000001",
            "+0000000000000000000000000000000000000000000000000000000009223372036854775807",
            "-0000000000000000000000000000000000000000000000000000000009223372036854775808",
            "-9223372036854775808.0", "-1000000000000000000", "1e-324", "3e-324", "7e-324", "1e-323",
            "9007199254740993", "9007199254740993.0", "1e16", "9999999999999999.0", "0.1e1", "4e-5",
        ] {
            texts.push(s.to_string());
        }
        texts.push(format!("0.{}1", "0".repeat(400)));
        texts.push(format!("1{}", "0".repeat(1000)));
        texts.push(format!("1{}", "0".repeat(400)));
        texts.push(format!("1.{}1", "0".repeat(999)));
        texts.push("9".repeat(1000));
        texts.push(format!("{}.{}", "1".repeat(500), "2".repeat(500)));
        texts.push(format!("0.{}5", "0".repeat(323)));
        texts.push(format!("0.{}25", "0".repeat(322)));
        // Extreme sizes: 800 significant digits with huge or tiny powers of ten.
        texts.push(format!("0.{}{}", "0".repeat(300), "1234567890".repeat(80)));
        texts.push(format!("0.{}{}", "0".repeat(300), "1234567890".repeat(80)) + "e-1");
        texts.push(format!("{}.{}", "9".repeat(400), "9".repeat(400)));
        texts.push(format!("{}e-300", "1".repeat(810)));
        texts.push(format!("0.{}1e+1000", "0".repeat(300)));
        texts.push(format!("1{}e-1100", "0".repeat(1000)));
        texts.push(format!("1{}e-1000", "0".repeat(1000)));
        texts.push(format!("2.{}e-1074", "0".repeat(800)));
        texts.push(format!("0.{}1{}", "0".repeat(1000), "7".repeat(900)));
        for _ in 0..200_000 {
            let x = f64::from_bits(rng.finite_bits());
            texts.push(format!("{:e}", x));
            texts.push(format!("{:.17e}", x));
            texts.push(format!("{}", x));
        }
        for _ in 0..2_000 {
            let x = f64::from_bits(rng.finite_bits());
            texts.push(format!("{:.800e}", x)); // exact decimal expansion of x
            texts.push(format!("{:.790e}", x));
            texts.push(format!("{:.800e}1", x));
            texts.push(format!("{:.20e}", x));
        }
        for _ in 0..500 {
            texts.push(random_long_number(&mut rng));
        }
        // The exact midpoints between neighbouring doubles: the hardest rounding decisions.
        // Each one is given as a tie, a little above it, and a little below it.
        let mut mids: Vec<u64> = vec![0, 1, 2, 0x000F_FFFF_FFFF_FFFF, 0x0010_0000_0000_0000, 0x7FEF_FFFF_FFFF_FFFE, 0x7FEF_FFFF_FFFF_FFFF];
        for e in (-1074..=1023).step_by(37) {
            mids.push(pow2_bits(e));
            mids.push(pow2_bits(e) + 1);
        }
        for k in -323..=308 {
            let p: f64 = format!("1e{}", k).parse().unwrap();
            mids.push(p.to_bits());
        }
        for _ in 0..6_000 {
            mids.push(rng.finite_bits() & !SIGN);
        }
        // subnormals (their midpoints have the most digits) and the top of the range
        for _ in 0..3_000 {
            mids.push(rng.next() & 0x000F_FFFF_FFFF_FFFF);
        }
        for k in 0..300u64 {
            mids.push(0x7FEF_FFFF_FFFF_FFFF - k);
        }
        for b in mids {
            texts.extend(midpoint_texts(b));
        }
        let requests: Vec<String> = texts.iter().map(|s| parse_request(s)).collect();
        let expected: Vec<String> = texts.iter().map(|s| parse_answer(parse_number(s))).collect();
        let mut input = requests.join("\n");
        input.push('\n');
        let got = run_harness(&bin, &input);
        // Show the request text (not the encoded one) in the failure report.
        let shown: Vec<String> = texts
            .iter()
            .map(|s| {
                if s.len() > 120 {
                    let head: String = s.chars().take(60).collect();
                    format!("text {:?}... ({} bytes)", head, s.len())
                } else {
                    format!("text {:?}", s)
                }
            })
            .collect();
        total_bad += compare_lines("parse (p_parse_number)", &shown, &expected, &got);
    }

    // ---------------------------------------------------------------- (c) p_fmodf
    {
        let mut inputs = Vec::new();
        let mut expected = Vec::new();
        for _ in 0..50_000 {
            let a = rng.finite_bits();
            let mut b = rng.finite_bits();
            while f64::from_bits(b) == 0.0 {
                b = rng.finite_bits();
            }
            inputs.push(format!("M {:016x} {:016x}", a, b));
            expected.push((f64::from_bits(a) % f64::from_bits(b)).to_bits());
        }
        // b close to a in size: many fprem steps, and remainders that are tiny
        for _ in 0..20_000 {
            let a = rng.finite_bits() & !SIGN;
            let scale = 2f64.powf(rng.unit() * 40.0 - 20.0);
            let mut b = (f64::from_bits(a) * scale).abs().to_bits();
            if f64::from_bits(b) == 0.0 || b >= INF_BITS {
                b = 1.0f64.to_bits();
            }
            let a = if rng.next() % 2 == 0 { a | SIGN } else { a };
            inputs.push(format!("M {:016x} {:016x}", a, b));
            expected.push((f64::from_bits(a) % f64::from_bits(b)).to_bits());
        }
        for (a, b) in [(5.0, 2.0), (-5.0, 2.0), (5.0, -2.0), (-4.0, 2.0), (0.0, 3.0), (-0.0, 3.0), (1e300, 1e-300), (1.0, 3.0), (7.5, 0.25)] {
            inputs.push(format!("M {:016x} {:016x}", f64::to_bits(a), f64::to_bits(b)));
            expected.push((a % b).to_bits());
        }
        // infinities and NaNs (the answers are NaN or a itself)
        let specials = [INF_BITS, INF_BITS | SIGN, NAN_BITS, 0, SIGN, 1.0f64.to_bits(), (-1.0f64).to_bits(), 5e-324f64.to_bits()];
        for &a in &specials {
            for &b in &specials {
                inputs.push(format!("M {:016x} {:016x}", a, b));
                expected.push((f64::from_bits(a) % f64::from_bits(b)).to_bits());
            }
        }
        let mut input = inputs.join("\n");
        input.push('\n');
        let got = run_harness(&bin, &input);
        total_bad += compare_bits("fmod (p_fmodf)", &inputs, &expected, &got);
    }

    // ---------------------------------------------------------------- (d) p_powf
    {
        // Each case: (a, b, exact?). An exact case has an exact result that is a double (or a
        // special value, where C pow has a fixed answer).
        let mut cases: Vec<(f64, f64, bool)> = Vec::new();
        // Whole powers of small dyadic bases with small results: exact by construction.
        for k in [1u64, 3, 5, 7, 9, 11, 13, 15, 17, 25, 99, 1023, 4095] {
            for j in [0i32, 1, 2, 3, 10, 30] {
                for n in -40i32..=40 {
                    let a = k as f64 / 2f64.powi(j);
                    // k^n must fit in 53 bits (k odd), or the base must be a power of two.
                    let exact = if n >= 0 {
                        (k as u128).checked_pow(n as u32).map(|v| v < (1u128 << 53)).unwrap_or(false)
                    } else {
                        k == 1
                    };
                    cases.push((a, n as f64, exact));
                }
            }
        }
        // Powers of two (any exponent in range): the results are exact, also the subnormal ones.
        // (2^-1075 is a tie between 0 and the smallest subnormal, not a double: left out.)
        for j in -60..=60 {
            for n in -40..=40 {
                if j * n == -1075 {
                    continue;
                }
                let a = 2f64.powi(j);
                cases.push((a, n as f64, true));
                cases.push((-a, n as f64, true));
            }
        }
        // Powers of ten that are exact doubles (10^0 .. 10^22).
        for n in 0..=22 {
            cases.push((10.0, n as f64, true));
        }
        // Square roots of exact squares, and the trivial exponents.
        for k in 1..=1000u64 {
            cases.push(((k * k) as f64, 0.5, true));
            cases.push(((k as f64) / 1024.0, 1.0, true));
            cases.push(((k as f64) * 1.5, 0.0, true));
        }
        // Whole exponents on random bases: rounding matters, so these may differ by 1 ULP.
        for _ in 0..20_000 {
            let a = 0.5 + rng.unit() * 99.5;
            let n = (rng.next() % 81) as i64 - 40;
            cases.push((a, n as f64, false));
        }
        // Results in the subnormal range (rounded once, when stored): negative whole exponents,
        // and fractional exponents chosen so that the answer is about 1e-310.
        for _ in 0..2_000 {
            let a = 2.0 + rng.unit() * 398.0;
            let n = -((rng.next() % 126) as i64 + 2);
            let want = a.powf(n as f64);
            if want != 0.0 && want < f64::MIN_POSITIVE {
                cases.push((a, n as f64, false));
            }
        }
        for _ in 0..2_000 {
            let a = 0.01 + rng.unit() * 0.98;
            let target = 10f64.powf(-323.0 + rng.unit() * 15.0);
            let b = target.ln() / a.ln();
            let want = a.powf(b);
            if want != 0.0 && want < f64::MIN_POSITIVE {
                cases.push((a, b, false));
            }
        }
        // Larger whole exponents (the exp2 path), on bases near 1 and far from 1.
        for _ in 0..4_000 {
            let a = if rng.next() % 2 == 0 { 1.0 + rng.unit() * 0.01 - 0.005 } else { 0.5 + rng.unit() * 1.5 };
            let n = (rng.next() % 1800) as i64 - 900;
            cases.push((a, n as f64, false));
        }
        // Non-whole exponents on random bases.
        for _ in 0..30_000 {
            let a = 0.01 + rng.unit() * 99.99;
            let mut b = (rng.unit() * 16.0) - 8.0;
            if b.fract() == 0.0 {
                b += 0.5;
            }
            cases.push((a, b, false));
        }
        // Special values (NaN results, signs, zeros, sqrt, huge and tiny results).
        for (a, b) in [
            (0.0, -1.0), (-0.0, -1.0), (-0.0, -3.0), (0.0, 3.0), (-0.0, 3.0), (-2.0, 3.0), (-2.0, 2.0), (-2.0, -3.0),
            (-2.0, 0.5), (-8.0, 1.0 / 3.0), (2.0, 1024.0), (2.0, -1075.0), (2.0, 0.5), (4.0, 0.5), (0.5, 0.5),
            (1.0, 0.3), (-1.0, 3.0), (-1.0, 0.5), (10.0, 20.0), (10.0, 0.5), (3.0, 5.0), (2.5, 3.7),
            (1e300, 1.5), (1e-300, 1.5), (2.0, -0.5), (2.0, 1e10 + 0.5), (1.0000000001, 1e15),
            (0.999999, 1e6), (7.0, 0.0), (7.0, -0.0), (-3.0, 0.0),
        ] {
            cases.push((a, b, false));
        }
        // Infinities, NaNs, zeros: C99 gives fixed answers, so these must match exactly.
        let bases = [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 0.0, -0.0, 1.0, -1.0, 0.5, -0.5, 2.0, -2.0, 1e-300, -1e300];
        let exps = [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 0.0, -0.0, 1.0, -1.0, 0.5, -0.5, 2.0, -2.0, 2.5, -2.5, 3.0, -3.0, 1e-300, -1e300, 1e300];
        for &a in &bases {
            for &b in &exps {
                cases.push((a, b, true));
            }
        }
        // Keep the exact ones (and the specials) strict. Inexact ones are measured below.
        let mut inputs = Vec::new();
        let mut expected: Vec<u64> = Vec::new();
        for (a, b, _) in &cases {
            inputs.push(format!("W {:016x} {:016x}", a.to_bits(), b.to_bits()));
            expected.push(a.powf(*b).to_bits());
        }
        let mut input = inputs.join("\n");
        input.push('\n');
        let got = run_harness(&bin, &input);
        let got_lines: Vec<&str> = got.split('\n').collect();

        let mut exact_fail: Vec<String> = Vec::new();
        let mut inexact_total = 0usize;
        let mut inexact_differ = 0usize;
        let mut worst: Vec<(u64, String)> = Vec::new();
        let mut ulp_over_one = 0usize;
        for (i, (a, b, exact)) in cases.iter().enumerate() {
            let want = expected[i];
            let line = got_lines[i];
            if line.contains("!GUARD") {
                // the harness saw a broken calling convention (registers or x87 state)
                exact_fail.push(format!("{:e} ^ {:e}: the harness reports a guard violation: {:?}", a, b, line));
                continue;
            }
            let got_bits = u64::from_str_radix(line, 16).unwrap_or(0xDEAD);
            let want_nan = f64::from_bits(want).is_nan();
            let got_nan = f64::from_bits(got_bits).is_nan();
            if want_nan || got_nan {
                if want_nan != got_nan {
                    exact_fail.push(format!("{} ^ {}: expected {:?}, got {:?}", a, b, f64::from_bits(want), f64::from_bits(got_bits)));
                }
                continue;
            }
            if *exact {
                if got_bits != want {
                    exact_fail.push(format!("{:e} ^ {:e}: expected {:e}, got {:e}", a, b, f64::from_bits(want), f64::from_bits(got_bits)));
                }
                continue;
            }
            inexact_total += 1;
            if got_bits != want {
                inexact_differ += 1;
                let ulp = if (got_bits >> 63) != (want >> 63) {
                    u64::MAX
                } else {
                    (got_bits as i64 - want as i64).unsigned_abs()
                };
                if ulp > 1 {
                    ulp_over_one += 1;
                }
                worst.push((ulp, format!("{} ^ {}: expected {:e}, got {:e} ({} ULP)", a, b, f64::from_bits(want), f64::from_bits(got_bits), ulp)));
            }
        }
        worst.sort_by(|x, y| y.0.cmp(&x.0));
        println!("powf: {} exact cases, {} exact failures", cases.iter().filter(|c| c.2).count(), exact_fail.len());
        for f in exact_fail.iter().take(20) {
            println!("  EXACT FAIL {}", f);
        }
        println!(
            "powf: {} inexact cases, {} differ from glibc ({:.3}%), {} differ by more than 1 ULP",
            inexact_total,
            inexact_differ,
            100.0 * inexact_differ as f64 / inexact_total.max(1) as f64,
            ulp_over_one
        );
        for (_, w) in worst.iter().take(20) {
            println!("  worst: {}", w);
        }
        let rate = inexact_differ as f64 / inexact_total.max(1) as f64;
        let powf_bad = exact_fail.len() + ulp_over_one + usize::from(rate >= 0.005);
        total_bad += powf_bad;
    }

    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(total_bad, 0, "the float runtime differs from Rust (see the report above)");
}
