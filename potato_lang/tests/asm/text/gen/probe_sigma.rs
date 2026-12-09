// probe_sigma.rs: asks Rust's own str::to_lowercase (the std the interpreter uses) about the
// final sigma rule for every code point, and prints the ranges the rule needs:
//   IGN    = Case_Ignorable code points
//   CASED  = Cased code points that are not Case_Ignorable
// "AΣ<c>A" lowercases to "aς" exactly when c is neither cased nor ignorable, and
// "<c>Σ" lowercases to "...ς" exactly when c is cased and not ignorable.
// Build and run:  rustc -O probe_sigma.rs && ./probe_sigma > sigma_ranges.txt
// final_a(c): "A" "Σ" c "A"  -> the Σ becomes ς  iff c is not Case_Ignorable and not Cased
// final_b(c): c "Σ"          -> the Σ becomes ς  iff c is not Case_Ignorable and is Cased
fn main() {
    let mut ign: Vec<u32> = Vec::new();
    let mut cased: Vec<u32> = Vec::new();
    let mut unicode_count = 0u32;
    for cp in 0u32..=0x10FFFF {
        let c = match char::from_u32(cp) { Some(c) => c, None => continue };
        unicode_count += 1;
        let a = format!("AΣ{}A", c).to_lowercase();
        let final_a = a.chars().nth(1) == Some('ς');
        let b = format!("{}Σ", c).to_lowercase();
        let final_b = b.chars().last() == Some('ς');
        if !final_a && !final_b {
            ign.push(cp);
        } else if final_b {
            cased.push(cp);
        }
        // sanity: a non-ignorable char is either cased (final_b) or not (final_a), never both
        if final_a && final_b { println!("ODD: U+{:04X}", cp); }
    }
    let runs = |v: &Vec<u32>| -> Vec<(u32, u32)> {
        let mut out: Vec<(u32, u32)> = Vec::new();
        for &cp in v {
            if let Some(last) = out.last_mut() {
                if last.1 + 1 == cp { last.1 = cp; continue; }
            }
            out.push((cp, cp));
        }
        out
    };
    let ri = runs(&ign);
    let rc = runs(&cased);
    eprintln!("assigned scalar values: {}", unicode_count);
    eprintln!("ignorable: {} code points in {} runs", ign.len(), ri.len());
    eprintln!("cased (non-ignorable): {} code points in {} runs", cased.len(), rc.len());
    println!("IGN {}", ri.len());
    for (lo, hi) in &ri { println!("{:x} {:x}", lo, hi); }
    println!("CASED {}", rc.len());
    for (lo, hi) in &rc { println!("{:x} {:x}", lo, hi); }
}
