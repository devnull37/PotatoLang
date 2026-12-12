//! Hashing.
//!
//! Numbers, `None`, `bool`, tuples, records and ranges hash exactly like CPython 3.13, so the
//! iteration order of a `set` (which follows the hash table, see `set.rs`) is the same as in
//! Python. CPython randomizes `str` hashes per process, so no program can depend on them; here
//! `str` uses a fixed, deterministic hash (same output on every run).
//!
//! A hash is never -1 (CPython reserves it), so -1 can mark "not computed yet".

/// 2**61 - 1, the modulus of CPython's numeric hash.
pub const MODULUS: u64 = (1 << 61) - 1;
const BITS: u32 = 61;
/// `hash(float('inf'))`.
pub const INF: i64 = 314159;
/// `hash(None)` since CPython 3.12.
pub const NONE: i64 = 0xFCA86420;

/// `hash(n)` for an int.
#[inline]
pub fn int(n: i64) -> i64 {
    // Fast path: 99.999999% of ints satisfy |n| < 2^61 - 1, needing no Mersenne reduction.
    const LIMIT: i64 = MODULUS as i64;
    if n > -LIMIT && n < LIMIT {
        return if n == -1 { -2 } else { n };
    }
    let u = n.unsigned_abs();
    // Since u <= 2^63, (u & MODULUS) + (u >> 61) <= MODULUS + 4 < 2 * MODULUS.
    let mut a = (u & MODULUS) + (u >> BITS);
    if a >= MODULUS {
        a -= MODULUS;
    }
    let h = if n < 0 { -(a as i64) } else { a as i64 };
    if h == -1 { -2 } else { h }
}

/// `hash(b)` for a bool.
pub fn bool(b: bool) -> i64 {
    b as i64
}

/// `math.frexp`: `v == m * 2**e` with `0.5 <= |m| < 1` (for finite, nonzero `v`).
fn frexp(v: f64) -> (f64, i32) {
    if v == 0.0 || !v.is_finite() {
        return (v, 0);
    }
    let bits = v.to_bits();
    let exp = ((bits >> 52) & 0x7ff) as i32;
    if exp == 0 {
        // Subnormal: scale into the normal range first.
        let (m, e) = frexp(v * f64::from_bits(0x4350_0000_0000_0000)); // 2**54
        return (m, e - 54);
    }
    let m = f64::from_bits((bits & !(0x7ff << 52)) | (1022 << 52));
    (m, exp - 1022)
}

/// `hash(x)` for a float (CPython `_Py_HashDouble`). An integral float hashes like the int.
pub fn float(v: f64) -> i64 {
    if v.is_infinite() {
        return if v > 0.0 { INF } else { -INF };
    }
    if v.is_nan() {
        // NaN is never a scalar value in Yukon; keep a fixed answer anyway.
        return 0;
    }
    let (mut m, mut e) = frexp(v);
    let mut sign: i64 = 1;
    if m < 0.0 {
        sign = -1;
        m = -m;
    }
    let mut x: u64 = 0;
    while m != 0.0 {
        x = ((x << 28) & MODULUS) | (x >> (BITS - 28));
        m *= 268435456.0; // 2**28
        e -= 28;
        let y = m as u64;
        m -= y as f64;
        x += y;
        if x >= MODULUS {
            x -= MODULUS;
        }
    }
    let b = BITS as i32;
    let e = if e >= 0 { e % b } else { b - 1 - ((-1 - e) % b) } as u32;
    x = ((x << e) & MODULUS) | (x >> (BITS - e));
    let x = (x as i64).wrapping_mul(sign);
    if x == -1 { -2 } else { x }
}

const XXPRIME_1: u64 = 11400714785074694791;
const XXPRIME_2: u64 = 14029467366897019727;
const XXPRIME_5: u64 = 2870177450012600261;

/// `hash(t)` for a tuple whose items hash to `items` (CPython's xxHash-based tuple hash).
pub fn tuple(items: impl ExactSizeIterator<Item = i64>) -> i64 {
    let len = items.len() as u64;
    let mut acc = XXPRIME_5;
    for lane in items {
        acc = acc.wrapping_add((lane as u64).wrapping_mul(XXPRIME_2));
        acc = acc.rotate_left(31);
        acc = acc.wrapping_mul(XXPRIME_1);
    }
    acc = acc.wrapping_add(len ^ (XXPRIME_5 ^ 3527539));
    if acc == u64::MAX { 1546275796 } else { acc as i64 }
}

/// `hash(range(...))`: CPython hashes `(len, start, step)` with `None` for the parts that do
/// not matter (`start` when empty, `step` when the length is 0 or 1).
pub fn range(len: u64, start: i64, step: i64) -> i64 {
    let l = int(len as i64);
    match len {
        0 => tuple([l, NONE, NONE].into_iter()),
        1 => tuple([l, int(start), NONE].into_iter()),
        _ => tuple([l, int(start), int(step)].into_iter()),
    }
}

/// A fixed hash for UTF-8 text (not CPython's: CPython randomizes it per process).
#[inline]
pub fn str(bytes: &[u8]) -> i64 {
    const K: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ (bytes.len() as u64).wrapping_mul(K);
    let mut chunks = bytes.chunks_exact(8);
    for c in &mut chunks {
        let w = u64::from_le_bytes(c.try_into().unwrap());
        h = (h ^ w).wrapping_mul(K);
        h ^= h >> 32;
    }
    let rest = chunks.remainder();
    if !rest.is_empty() {
        let mut buf = [0u8; 8];
        buf[..rest.len()].copy_from_slice(rest);
        h = (h ^ u64::from_le_bytes(buf)).wrapping_mul(K);
        h ^= h >> 32;
    }
    h ^= h >> 29;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 32;
    let h = h as i64;
    if h == -1 { -2 } else { h }
}

/// Spread a Python hash over all 64 bits, for tables that index with the high bits.
/// (Python hashes of small ints are the ints themselves, so raw low bits cluster.)
#[inline]
pub fn spread(h: i64) -> u64 {
    (h as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_cpython_values() {
        // Values printed by CPython 3.13.
        assert_eq!(int(-1), -2);
        assert_eq!(int((1 << 61) - 1), 0);
        assert_eq!(float(1.5), 1152921504606846977);
        assert_eq!(float(-0.0), 0);
        assert_eq!(float(f64::INFINITY), 314159);
        assert_eq!(float(3.0), 3);
        assert_eq!(tuple([int(1), int(2)].into_iter()), -3550055125485641917);
        assert_eq!(tuple(std::iter::empty()), 5740354900026072187);
        assert_eq!(range(0, 0, 1), 2676694398852732306);
        assert_eq!(range(1, 1, 1), -1269592299258668772);
        assert_eq!(range(5, 1, 2), -8580228179051518038);
    }

    #[test]
    fn int_hash_mersenne_boundaries_match_reference() {
        let reference = |n: i64| -> i64 {
            let a = (n.unsigned_abs() % MODULUS) as i64;
            let h = if n < 0 { -a } else { a };
            if h == -1 { -2 } else { h }
        };
        let m = MODULUS as i64;
        for n in [
            0, 1, -1, 2, -2, 42, -42,
            m - 2, m - 1, m, m + 1, m + 2,
            -(m - 2), -(m - 1), -m, -(m + 1), -(m + 2),
            i64::MAX - 1, i64::MAX, i64::MIN + 1, i64::MIN,
        ] {
            assert_eq!(int(n), reference(n), "mismatch for {n}");
        }
    }
}
