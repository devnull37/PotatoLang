//! R1a acceptance: `s = s + c` repeated 10^5 times is linear (DESIGN-YUKON §2.5, §4.7).
//! Timing ratio test: 10x more appends must cost far less than the 100x of a quadratic build.

use std::time::Instant;

use ptl_rt::Str;

fn build(n: usize) -> f64 {
    let chunk = Str::new("chunk");
    let t = Instant::now();
    let mut s = Str::new("");
    for _ in 0..n {
        s = Str::concat(&s, &chunk);
        assert!(s.len() > 0); // len is O(1) and does not flatten
    }
    assert_eq!(s.as_str().len(), 5 * n); // one read at the end flattens once
    assert_eq!(s.get(-1).unwrap().as_str(), "k");
    t.elapsed().as_secs_f64()
}

fn best_of(k: usize, n: usize) -> f64 {
    (0..k).map(|_| build(n)).fold(f64::INFINITY, f64::min)
}

#[test]
fn concat_loop_is_linear() {
    build(1_000); // warm up
    let small = best_of(5, 10_000);
    let big = best_of(5, 100_000);
    let ratio = big / small;
    eprintln!("10^4: {small:.6}s  10^5: {big:.6}s  ratio {ratio:.1}");
    // Linear gives ~10; quadratic gives ~100. The bound leaves room for a busy shared machine.
    assert!(ratio < 30.0, "s = s + c looks quadratic: ratio {ratio:.1}");
}
