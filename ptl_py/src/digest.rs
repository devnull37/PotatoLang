//! Hash functions and special functions (no user data flows back into the VM from here).

pub fn digest(alg: &str, d: &[u8]) -> Vec<u8> {
    match alg {
        "md5" => md5(d).to_vec(), "sha1" => sha1(d).to_vec(),
        "sha224" => sha256(d, [0xc1059ed8, 0x367cd507, 0x3070dd17, 0xf70e5939, 0xffc00b31, 0x68581511, 0x64f98fa7, 0xbefa4fa4])[..28].to_vec(),
        "sha256" => sha256(d, [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]).to_vec(),
        "sha384" => sha512(d, [0xcbbb9d5dc1059ed8, 0x629a292a367cd507, 0x9159015a3070dd17, 0x152fecd8f70e5939, 0x67332667ffc00b31, 0x8eb44a8768581511, 0xdb0c2e0d64f98fa7, 0x47b5481dbefa4fa4])[..48].to_vec(),
        _ => crate::mt::sha512(d).to_vec(),
    }
}
fn padded(d: &[u8], block: usize, big: bool) -> Vec<u8> {
    let mut v = d.to_vec();
    v.push(0x80);
    let tail = if block == 128 { 16 } else { 8 };
    while v.len() % block != block - tail { v.push(0) }
    let bits = (d.len() as u64).wrapping_mul(8);
    if block == 128 { v.extend([0; 8]) }
    v.extend(if big { bits.to_be_bytes() } else { bits.to_le_bytes() });
    v
}
fn md5(d: &[u8]) -> [u8; 16] {
    const S: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
    let k: Vec<u32> = (1..=64).map(|i| ((i as f64).sin().abs() * 4294967296.0) as u32).collect();
    let mut h = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476];
    for c in padded(d, 64, false).chunks_exact(64) {
        let w: Vec<u32> = c.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        let [mut a, mut b, mut c, mut e] = h;
        for i in 0..64 {
            let (f, g) = match i / 16 { 0 => (b & c | !b & e, i), 1 => (e & b | !e & c, (5 * i + 1) % 16), 2 => (b ^ c ^ e, (3 * i + 5) % 16), _ => (c ^ (b | !e), 7 * i % 16) };
            let t = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(w[g]);
            a = e;
            e = c;
            c = b;
            b = b.wrapping_add(t.rotate_left(S[i / 16][i % 4]));
        }
        for (x, y) in h.iter_mut().zip([a, b, c, e]) { *x = x.wrapping_add(y) }
    }
    let mut o = [0; 16];
    for (i, x) in h.iter().enumerate() { o[i * 4..i * 4 + 4].copy_from_slice(&x.to_le_bytes()) }
    o
}
fn sha1(d: &[u8]) -> [u8; 20] {
    let mut h = [0x67452301u32, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    for c in padded(d, 64, true).chunks_exact(64) {
        let mut w = [0u32; 80];
        for (i, b) in c.chunks_exact(4).enumerate() { w[i] = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) }
        for i in 16..80 { w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1) }
        let [mut a, mut b, mut c, mut e, mut f] = h;
        for (i, x) in w.iter().enumerate() {
            let (g, k) = match i / 20 { 0 => (b & c | !b & e, 0x5A827999u32), 1 => (b ^ c ^ e, 0x6ED9EBA1), 2 => (b & c | b & e | c & e, 0x8F1BBCDC), _ => (b ^ c ^ e, 0xCA62C1D6) };
            let t = a.rotate_left(5).wrapping_add(g).wrapping_add(f).wrapping_add(k).wrapping_add(*x);
            f = e;
            e = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, c, e, f]) { *x = x.wrapping_add(y) }
    }
    let mut o = [0; 20];
    for (i, x) in h.iter().enumerate() { o[i * 4..i * 4 + 4].copy_from_slice(&x.to_be_bytes()) }
    o
}
/// The first `n` primes, whose roots give the SHA-2 constants.
fn primes(n: usize) -> Vec<u64> { let mut v: Vec<u64> = vec![]; let mut k = 2; while v.len() < n { if v.iter().all(|p| k % p != 0) { v.push(k) } k += 1 } v }
/// Fractional bits of the cube root of `p`: `floor(cbrt(p) * 2^64) mod 2^64`, by bisection.
fn cube_frac(p: u64) -> u64 {
    let (mut lo, mut hi) = (0u128, 8u128 << 64);
    let big = |x: u128| crate::bigint::BigInt::from_i128(x as i128);
    let want = crate::bigint::BigInt::from_u64(p).shl(192);
    while hi - lo > 1 { let m = (lo + hi) / 2; let b = big(m); if b.mul(&b).mul(&b).cmp(&want).is_le() { lo = m } else { hi = m } }
    lo as u64
}
fn round_keys() -> &'static [u64] { static K: std::sync::OnceLock<Vec<u64>> = std::sync::OnceLock::new(); K.get_or_init(|| ptl_rt::sandbox::outside(|| primes(80).into_iter().map(cube_frac).collect())) }
fn sha256(d: &[u8], mut h: [u32; 8]) -> [u8; 32] {
    let k = round_keys();
    for c in padded(d, 64, true).chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, b) in c.chunks_exact(4).enumerate() { w[i] = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) }
        for i in 16..64 {
            let a = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ w[i - 15] >> 3;
            let b = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ w[i - 2] >> 10;
            w[i] = w[i - 16].wrapping_add(a).wrapping_add(w[i - 7]).wrapping_add(b);
        }
        let mut v = h;
        for i in 0..64 {
            let a = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let t = v[7].wrapping_add(a).wrapping_add(v[4] & v[5] ^ !v[4] & v[6]).wrapping_add((k[i] >> 32) as u32).wrapping_add(w[i]);
            let b = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let u = b.wrapping_add(v[0] & v[1] ^ v[0] & v[2] ^ v[1] & v[2]);
            v = [t.wrapping_add(u), v[0], v[1], v[2], v[3].wrapping_add(t), v[4], v[5], v[6]];
        }
        for (x, y) in h.iter_mut().zip(v) { *x = x.wrapping_add(y) }
    }
    let mut o = [0; 32];
    for (i, x) in h.iter().enumerate() { o[i * 4..i * 4 + 4].copy_from_slice(&x.to_be_bytes()) }
    o
}
fn sha512(d: &[u8], mut h: [u64; 8]) -> [u8; 64] {
    let k = round_keys();
    for c in padded(d, 128, true).chunks_exact(128) {
        let mut w = [0u64; 80];
        for (i, b) in c.chunks_exact(8).enumerate() { w[i] = u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) }
        for i in 16..80 {
            let a = w[i - 15].rotate_right(1) ^ w[i - 15].rotate_right(8) ^ w[i - 15] >> 7;
            let b = w[i - 2].rotate_right(19) ^ w[i - 2].rotate_right(61) ^ w[i - 2] >> 6;
            w[i] = w[i - 16].wrapping_add(a).wrapping_add(w[i - 7]).wrapping_add(b);
        }
        let mut v = h;
        for i in 0..80 {
            let a = v[4].rotate_right(14) ^ v[4].rotate_right(18) ^ v[4].rotate_right(41);
            let t = v[7].wrapping_add(a).wrapping_add(v[4] & v[5] ^ !v[4] & v[6]).wrapping_add(k[i]).wrapping_add(w[i]);
            let b = v[0].rotate_right(28) ^ v[0].rotate_right(34) ^ v[0].rotate_right(39);
            let u = b.wrapping_add(v[0] & v[1] ^ v[0] & v[2] ^ v[1] & v[2]);
            v = [t.wrapping_add(u), v[0], v[1], v[2], v[3].wrapping_add(t), v[4], v[5], v[6]];
        }
        for (x, y) in h.iter_mut().zip(v) { *x = x.wrapping_add(y) }
    }
    let mut o = [0; 64];
    for (i, x) in h.iter().enumerate() { o[i * 8..i * 8 + 8].copy_from_slice(&x.to_be_bytes()) }
    o
}
pub fn crc32(start: u32, d: &[u8]) -> u32 {
    static T: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
    let t = T.get_or_init(|| ptl_rt::sandbox::outside(|| (0..256u32).map(|n| (0..8).fold(n, |c, _| if c & 1 == 1 { c >> 1 ^ 0xEDB88320 } else { c >> 1 })).collect()));
    !d.iter().fold(!start, |c, b| t[(c ^ *b as u32) as usize & 255] ^ c >> 8)
}

// ----------------------------------------------------------------------------- special functions

const G: f64 = 6.024680040776729583740234375;
const NUM: [f64; 13] = [23531376880.41075968857200767445163675473076, 42919803642.64909876895789904700198885093263, 35711959237.35566804944018545154716670596104, 17921034426.03720969991975575445893111267403, 6039542586.352028005064291644307297921069938, 1439720407.311721673663223072794912393972485, 248874557.8620541565114603864132294232163077, 31426415.58540019438061423162831820536287787, 2876370.628935372441225409051620849613599112, 186056.2653952234950402949897160456992822505, 8071.672002365816210638002902272250613821894, 210.8242777515793458725097339207133627117265, 2.506628274631000270164908177133837338626431];
const DEN: [f64; 13] = [0.0, 39916800.0, 120543840.0, 150917976.0, 105258076.0, 45995730.0, 13339535.0, 2637558.0, 357423.0, 32670.0, 1925.0, 66.0, 1.0];
fn lanczos(x: f64) -> f64 {
    let (mut n, mut d) = (0.0, 0.0);
    if x < 5.0 { for i in (0..13).rev() { n = n * x + NUM[i]; d = d * x + DEN[i] } } else { for i in 0..13 { n = n / x + NUM[i]; d = d / x + DEN[i] } }
    n / d
}
fn sin_pi(x: f64) -> f64 {
    let y = x.abs() % 2.0;
    let p = std::f64::consts::PI;
    let r = match (2.0 * y).round() as i32 { 0 => (p * y).sin(), 1 => (p * (y - 0.5)).cos(), 2 => (p * (1.0 - y)).sin(), 3 => -(p * (y - 1.5)).cos(), _ => (p * (y - 2.0)).sin() };
    1f64.copysign(x) * r
}
pub fn gamma(x: f64) -> f64 {
    if x.is_nan() || x == f64::INFINITY { return x }
    if x.fract() == 0.0 && (1.0..=23.0).contains(&x) { return (1..x as u64).map(|n| n as f64).product() }
    let a = x.abs();
    if a < 1e-20 { return 1.0 / x }
    if a > 200.0 { return if x < 0.0 { 0.0 / sin_pi(x) } else { f64::INFINITY } }
    let y = a + (G - 0.5);
    let z = if a > G - 0.5 { let q = y - a; q - (G - 0.5) } else { let q = y - (G - 0.5); q - a } * G / y;
    let mut r;
    if x < 0.0 {
        r = -std::f64::consts::PI / sin_pi(a) / a * y.exp() / lanczos(a);
        r -= z * r;
        if a < 140.0 { r /= y.powf(a - 0.5) } else { let s = y.powf(a / 2.0 - 0.25); r /= s; r /= s }
    } else {
        r = lanczos(a) / y.exp();
        r += z * r;
        if a < 140.0 { r *= y.powf(a - 0.5) } else { let s = y.powf(a / 2.0 - 0.25); r *= s; r *= s }
    }
    r
}
pub fn lgamma(x: f64) -> f64 {
    if x.is_nan() { return x }
    if x.is_infinite() { return f64::INFINITY }
    if x == 1.0 || x == 2.0 { return 0.0 }
    let a = x.abs();
    if a < 1e-20 { return -a.ln() }
    let l = |x: f64| if x < 5.0 { let (mut n, mut d) = (0.0, 0.0); for i in (0..13).rev() { n = n * x + NUM[i] / G.exp(); d = d * x + DEN[i] } n / d } else { lanczos(x) / G.exp() };
    let mut r = l(a).ln();
    r += (a - 0.5) * ((a + G - 0.5).ln() - 1.0);
    if x < 0.0 { r = std::f64::consts::PI.ln() - sin_pi(a).abs().ln() - a.ln() - r }
    r
}
