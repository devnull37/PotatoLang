//! Unsigned division by a constant as a multiply-high and shifts (Hacker's Delight, chapter 10;
//! Granlund and Montgomery, "Division by invariant integers using multiplication", 1994).
//!
//! For a divisor `d >= 2` and dividends below `2^bits` (`bits` is 63 or 64):
//!
//! - `add == false`: `q = mulhi(x, mul) >> shift`;
//! - `add == true` (the multiplier needs 65 bits, `mul` holds its low 64):
//!   `t = mulhi(x, mul); q = (((x - t) >> 1) + t) >> shift`.
//!
//! The JIT divides non-negative `i64` dividends (`bits == 63`), whose multiplier always fits in
//! 64 bits, so its quotient is one multiply-high and one shift. Then `x % d == x - q * d`.

/// A multiply-high-and-shift replacement for unsigned division by one constant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UMagic {
    pub mul: u64,
    pub add: bool,
    pub shift: u32,
}

impl UMagic {
    /// The magic numbers for `x / d` with `0 <= x < 2^bits` (`bits` is 63 or 64; `d >= 2`).
    pub fn new(d: u64, bits: u32) -> UMagic {
        assert!(d >= 2 && (bits == 63 || bits == 64), "UMagic::new({d}, {bits})");
        // l = ceil(log2 d), so 2^(l-1) < d <= 2^l.
        let l = 64 - (d - 1).leading_zeros();
        // First try the smaller exponent p = bits + l - 1: it is exact when m*d - 2^p <= 2^(p-bits).
        let p = bits + l - 1;
        if p >= 64 {
            let m = (1u128 << p) / d as u128 + 1;
            if m < (1u128 << 64) && m * d as u128 - (1u128 << p) <= 1u128 << (p - bits) {
                return UMagic { mul: m as u64, add: false, shift: p - 64 };
            }
        }
        // p = bits + l always works (Granlund-Montgomery theorem 4.2): m < 2^(bits+1).
        // (p == 128 only for d > 2^63, which is not a power of two, so 2^128 / d rounds down
        // to the same quotient as (2^128 - 1) / d.)
        let p = bits + l;
        let m = if p < 128 { (1u128 << p) / d as u128 } else { u128::MAX / d as u128 } + 1;
        if m < (1u128 << 64) {
            UMagic { mul: m as u64, add: false, shift: p - 64 }
        } else {
            // A 65-bit multiplier (only for 64-bit dividends): q = (x * m) >> p with
            // m = 2^64 + mul. ((x - t) >> 1) + t is (x + t) >> 1 without overflow, the high
            // word of x * m shifted right once, so the last shift is p - 65 = l - 1.
            UMagic { mul: (m - (1u128 << 64)) as u64, add: true, shift: p - 65 }
        }
    }

    /// `x / d`, computed exactly as the JIT computes it.
    pub fn div(self, x: u64) -> u64 {
        let t = ((x as u128 * self.mul as u128) >> 64) as u64;
        if self.add {
            (((x - t) >> 1) + t) >> self.shift
        } else {
            t >> self.shift
        }
    }
}

#[cfg(test)]
mod tests {
    use super::UMagic;

    const DIVISORS: &[u64] = &[
        2, 3, 5, 6, 7, 9, 10, 11, 12, 13, 17, 19, 25, 31, 100, 127, 255, 641, 1000, 1023, 1025,
        65537, 1000003, 1_000_000_007, 4_294_967_291, 4_294_967_295, 4_294_967_297,
        (1 << 62) - 1, (1 << 62) + 1, (1 << 63) - 25, (1 << 63) - 1, 1 << 63, (1 << 63) + 1,
        u64::MAX - 1, u64::MAX,
    ];

    fn dividends(d: u64, bits: u32) -> Vec<u64> {
        let top = if bits == 64 { u64::MAX } else { (1u64 << 63) - 1 };
        let mut xs = vec![0, 1, 2, 3, top, top - 1, top / 2, top / 3, i64::MAX as u64, 1 << 32, (1 << 32) - 1];
        for k in [d.wrapping_sub(1), d, d.wrapping_add(1)] {
            xs.push(k);
        }
        // Around multiples of d (the boundaries where the quotient steps).
        let mut mults = vec![1u64, 2, 3, 7, 1000, 1 << 20, 1 << 31];
        if let Some(q) = top.checked_div(d) {
            mults.extend([q, q.saturating_sub(1), q / 2, q / 3]);
        }
        for q in mults {
            if let Some(base) = q.checked_mul(d) {
                for off in [-2i64, -1, 0, 1, 2] {
                    xs.push(base.wrapping_add(off as u64));
                }
            }
        }
        // A deterministic pseudo-random sweep across magnitudes.
        let mut s = 0x9e37_79b9_7f4a_7c15u64 ^ d;
        for _ in 0..4000 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            xs.push(s >> (s % 64));
        }
        xs.into_iter().filter(|x| *x <= top).collect()
    }

    #[test]
    fn magic_division_is_exact() {
        for &d in DIVISORS {
            for bits in [63, 64] {
                let m = UMagic::new(d, bits);
                for x in dividends(d, bits) {
                    assert_eq!(m.div(x), x / d, "x={x} d={d} bits={bits} magic={m:?}");
                }
            }
        }
    }

    #[test]
    fn non_negative_i64_dividends_never_need_the_add_step() {
        for d in (2..5000u64).chain(DIVISORS.iter().copied()) {
            let m = UMagic::new(d, 63);
            assert!(!m.add, "d={d}: {m:?}");
            let top = i64::MAX as u64;
            for x in [0, 1, d - 1, d, d.wrapping_add(1), top, top.wrapping_sub(d), (top / d) * d] {
                if x <= top {
                    assert_eq!(m.div(x), x / d, "x={x} d={d}");
                }
            }
        }
    }

    /// Python floor division and modulo (the oracle for the JIT).
    fn py_divmod(x: i64, y: i64) -> (i64, i64) {
        let (q, r) = (x.wrapping_div(y), x.wrapping_rem(y));
        if r != 0 && (r < 0) != (y < 0) { (q - 1, r + y) } else { (q, r) }
    }

    /// The JIT gives Python's `x // k` and `x % k` for constant divisors, through the unsigned
    /// multiply-high path for dividends proven non-negative (`if x >= 0`) and through the
    /// signed path otherwise, for primes, powers of two, edge values and negative values.
    #[test]
    fn jit_constant_divisors_are_bit_exact() {
        use crate::ir::{build::*, Function, Module, Ty};
        let ks: &[i64] = &[2, 3, 5, 7, 8, 10, 16, 17, 100, 1024, 1000003, 1_000_000_007, i64::MAX];
        let mut m = Module::new();
        for &k in ks {
            for (op, name) in [("mod", "m"), ("div", "d")] {
                let e = |x| if op == "mod" { rem(var(x), int(k)) } else { floordiv(var(x), int(k)) };
                // Proven non-negative: the unsigned magic path.
                let mut f = Function::new(&format!("{name}_pos_{k}"), &[("x", Ty::I64)], Some(Ty::I64));
                let x = f.param(0);
                f.body = vec![if_(ge(var(x), int(0)), vec![ret(e(x))], vec![ret(int(-1))])];
                m.add(f);
                // Unknown sign: the signed path.
                let mut g = Function::new(&format!("{name}_any_{k}"), &[("x", Ty::I64)], Some(Ty::I64));
                let x = g.param(0);
                g.body = vec![ret(e(x))];
                m.add(g);
            }
        }
        let code = crate::Jit::new().compile(&m).unwrap();
        for &k in ks {
            let mut xs = vec![0, 1, 2, k - 1, k, k.saturating_add(1), 2 * (k / 2), i64::MAX, i64::MAX - 1, i64::MAX - k, i64::MAX / k * k,
                i64::MAX / k * k - 1, 1 << 32, (1 << 32) - 1, 999_999_999_999, 1 << 62, (1 << 62) + 1];
            let mut s = 0x2545_f491_4f6c_dd1du64 ^ k as u64;
            for _ in 0..300 {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                xs.push((s >> 1 >> (s % 63)) as i64);
            }
            let negatives: Vec<i64> = xs.iter().filter(|x| **x > 0).map(|x| -x).chain([i64::MIN, i64::MIN + 1]).collect();
            for &x in &xs {
                let (q, r) = py_divmod(x, k);
                assert_eq!(code.call_i64(&format!("m_pos_{k}"), &[x]).unwrap(), r, "{x} % {k}");
                assert_eq!(code.call_i64(&format!("d_pos_{k}"), &[x]).unwrap(), q, "{x} // {k}");
                assert_eq!(code.call_i64(&format!("m_any_{k}"), &[x]).unwrap(), r, "{x} % {k}");
                assert_eq!(code.call_i64(&format!("d_any_{k}"), &[x]).unwrap(), q, "{x} // {k}");
            }
            for &x in &negatives {
                let (q, r) = py_divmod(x, k);
                assert_eq!(code.call_i64(&format!("m_any_{k}"), &[x]).unwrap(), r, "{x} % {k}");
                assert_eq!(code.call_i64(&format!("d_any_{k}"), &[x]).unwrap(), q, "{x} // {k}");
                assert_eq!(code.call_i64(&format!("m_pos_{k}"), &[x]).unwrap(), -1);
            }
        }
    }

    /// Accumulators kept below a modulus (`t = (t + e) % c`, lowered without the remainder on
    /// the loop-carried chain) give the reference interpreter's values and overflow errors.
    #[test]
    fn jit_modular_accumulators_match_the_reference() {
        use crate::ir::{build::*, Function, Module, Ty, Value};
        let mut m = Module::new();
        // kernel(n, c): t = (t + i*i + (i % 7) * 3) % c, as bench/sandbox/workloads/kernel.py.
        for (name, c) in [("k1000003", 1000003i64), ("k7", 7), ("k1024", 1024), ("k2", 2), ("kbig", i64::MAX / 2)] {
            let mut f = Function::new(name, &[("n", Ty::I64), ("x", Ty::I64)], Some(Ty::I64));
            let (n, x) = (f.param(0), f.param(1));
            let t = f.local("t", Ty::I64);
            let i = f.local("i", Ty::I64);
            // `x >= 0` makes every term provably non-negative (the accumulator path).
            f.body = vec![if_(ge(var(x), int(0)), vec![
                set(t, int(0)).at(2),
                for_range(i, int(0), var(n), vec![
                    set(t, rem(add(add(add(var(t), mul(var(i), var(i))), mul(rem(var(i), int(7)), int(3))), var(x)), int(c)).at(4)).at(4),
                ]).at(3),
                ret(var(t)).at(5),
            ], vec![ret(int(-1)).at(6)]).at(1)];
            m.add(f);
        }
        // The accumulator in the middle of the sum, and a sum whose terms can be negative (not
        // the pattern: the general path).
        let mut g = Function::new("mid", &[("n", Ty::I64)], Some(Ty::I64));
        let n = g.param(0);
        let (t, i) = (g.local("t", Ty::I64), g.local("i", Ty::I64));
        g.body = vec![
            set(t, int(0)).at(2),
            for_range(i, int(0), var(n), vec![set(t, rem(add(add(mul(var(i), int(5)), var(t)), int(11)), int(97)).at(4)).at(4)]).at(3),
            ret(var(t)).at(5),
        ];
        m.add(g);
        let mut h = Function::new("neg", &[("n", Ty::I64)], Some(Ty::I64));
        let n = h.param(0);
        let (t, i) = (h.local("t", Ty::I64), h.local("i", Ty::I64));
        h.body = vec![
            set(t, int(0)).at(2),
            for_range(i, int(0), var(n), vec![set(t, rem(add(var(t), sub(int(3), var(i))), int(13)).at(4)).at(4)]).at(3),
            ret(var(t)).at(5),
        ];
        m.add(h);
        let code = crate::Jit::new().compile(&m).unwrap();
        let same = |name: &str, args: &[i64]| {
            let vals: Vec<Value> = args.iter().map(|v| Value::I64(*v)).collect();
            let want = crate::refinterp::run(&m, name, &vals).0;
            let got = code.call(name, &vals);
            match (want, got) {
                (Ok(Value::I64(w)), Ok(Value::I64(g))) => assert_eq!(g, w, "{name}{args:?}"),
                (Err(w), Err(g)) => {
                    let g = g.runtime().expect("a runtime error").clone();
                    assert_eq!((g.kind, g.line), (w.kind, w.line), "{name}{args:?}");
                }
                (w, g) => panic!("{name}{args:?}: reference {w:?}, jit {g:?}"),
            }
        };
        for name in ["k1000003", "k7", "k1024", "k2", "kbig"] {
            for n in [0, 1, 2, 7, 1000, 20_000] {
                for x in [0, 1, 999_999, i64::MAX / 4] {
                    same(name, &[n, x]);
                }
            }
            // Overflow in the sum (i*i, or the sum itself) is still IntOverflow at line 4.
            same(name, &[3, i64::MAX - 2]);
            same(name, &[3, i64::MAX]);
            same(name, &[5, -1]);
        }
        for n in [0, 1, 50, 3000] {
            same("mid", &[n]);
            same("neg", &[n]);
        }
    }

    #[test]
    fn full_width_dividends_use_the_65_bit_multiplier() {
        // 7 is the classic divisor whose 64-bit magic needs the add step.
        let m = UMagic::new(7, 64);
        assert!(m.add, "{m:?}");
        assert_eq!(m.mul, 0x2492_4924_9249_2493);
        for d in 2..3000u64 {
            let m = UMagic::new(d, 64);
            for x in [0, 1, d - 1, d, d + 1, u64::MAX, u64::MAX - 1, u64::MAX / d * d, u64::MAX / d * d - 1, i64::MAX as u64] {
                assert_eq!(m.div(x), x / d, "x={x} d={d} {m:?}");
            }
        }
    }
}
