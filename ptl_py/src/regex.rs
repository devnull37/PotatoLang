//! Backtracking regular expressions with Python 3.13 `re` syntax and semantics (str patterns).
//!
//! Matching uses an explicit backtrack stack (no native recursion); the parser limits group nesting.
//! `ReError::pos == usize::MAX` marks errors CPython reports without a position (fixed-width look-behind,
//! `OverflowError` for huge repeat counts, `ValueError` for bad flag combinations).
//! Iteration (`finditer`, `sub`, `split`) must use [`Regex::exec_adv`]: after an empty match, search again
//! from its end with `must_advance = true`, as CPython does.
//! If the backtrack stack exceeds its limit, `budget(u64::MAX)` is called; if that returns `Ok`, the
//! result is "no match".

use std::collections::HashMap;

pub const I: u32 = 2;
pub const L: u32 = 4;
pub const M: u32 = 8;
pub const S: u32 = 16;
pub const U: u32 = 32;
pub const X: u32 = 64;
pub const A: u32 = 256;

/// Unbounded repeat count (CPython MAXREPEAT).
const INF: u32 = u32::MAX;
const UNSET: usize = usize::MAX;
const MAX_NEST: usize = 100;
const MAX_GROUPS: usize = 100_000;
const MAX_STACK: usize = 3_000_000;
const BUDGET_STEP: u64 = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReError {
    pub msg: String,
    /// Char index in the pattern, or `usize::MAX` when CPython gives none.
    pub pos: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Search,
    Match,
    Full,
}

pub struct Regex {
    pub flags: u32,
    /// Made from a `bytes` pattern: it matches bytes and gives bytes back.
    pub bytes: bool,
    pub groups: usize,
    pub names: Vec<(String, usize)>,
    prog: Program,
}

fn error(msg: impl Into<String>, pos: usize) -> ReError {
    ReError { msg: msg.into(), pos }
}

// ---------------------------------------------------------------- character data

/// Simple lowercase mapping as CPython 3.13 (Unicode 15.1) applies it.
fn lower(c: u32) -> u32 {
    if c < 128 {
        return (c as u8).to_ascii_lowercase() as u32;
    }
    // Case pairs added after Unicode 15.1.
    if matches!(c, 0x1c89 | 0xa7cb | 0xa7cc | 0xa7ce | 0xa7d2 | 0xa7d4 | 0xa7da | 0xa7dc | 0x10d50..=0x10d65 | 0x16ea0..=0x16eb8) {
        return c;
    }
    char::from_u32(c).and_then(|ch| ch.to_lowercase().next()).map_or(c, |x| x as u32)
}

fn upper(c: u32) -> u32 {
    if c < 128 {
        return (c as u8).to_ascii_uppercase() as u32;
    }
    if matches!(c, 0x19b | 0x264 | 0x1c8a | 0xa7cd | 0xa7cf | 0xa7d3 | 0xa7d5 | 0xa7db | 0x10d70..=0x10d85 | 0x16ebb..=0x16ed3) {
        return c;
    }
    char::from_u32(c).and_then(|ch| ch.to_uppercase().next()).map_or(c, |x| x as u32)
}

fn iscased(c: u32) -> bool {
    lower(c) != c || upper(c) != c
}

/// Extra case-insensitive equivalences between lowercase letters.
#[rustfmt::skip]
static EXTRA_CASES: [(u32, &[u32]); 50] = [
    (0x69, &[0x131]), (0x73, &[0x17f]), (0xb5, &[0x3bc]), (0x131, &[0x69]), (0x17f, &[0x73]),
    (0x345, &[0x3b9, 0x1fbe]), (0x390, &[0x1fd3]), (0x3b0, &[0x1fe3]), (0x3b2, &[0x3d0]), (0x3b5, &[0x3f5]),
    (0x3b8, &[0x3d1]), (0x3b9, &[0x345, 0x1fbe]), (0x3ba, &[0x3f0]), (0x3bc, &[0xb5]), (0x3c0, &[0x3d6]),
    (0x3c1, &[0x3f1]), (0x3c2, &[0x3c3]), (0x3c3, &[0x3c2]), (0x3c6, &[0x3d5]), (0x3d0, &[0x3b2]),
    (0x3d1, &[0x3b8]), (0x3d5, &[0x3c6]), (0x3d6, &[0x3c0]), (0x3f0, &[0x3ba]), (0x3f1, &[0x3c1]),
    (0x3f5, &[0x3b5]), (0x432, &[0x1c80]), (0x434, &[0x1c81]), (0x43e, &[0x1c82]), (0x441, &[0x1c83]),
    (0x442, &[0x1c84, 0x1c85]), (0x44a, &[0x1c86]), (0x463, &[0x1c87]), (0x1c80, &[0x432]), (0x1c81, &[0x434]),
    (0x1c82, &[0x43e]), (0x1c83, &[0x441]), (0x1c84, &[0x442, 0x1c85]), (0x1c85, &[0x442, 0x1c84]),
    (0x1c86, &[0x44a]), (0x1c87, &[0x463]), (0x1c88, &[0xa64b]), (0x1e61, &[0x1e9b]), (0x1e9b, &[0x1e61]),
    (0x1fbe, &[0x345, 0x3b9]), (0x1fd3, &[0x390]), (0x1fe3, &[0x3b0]), (0xa64b, &[0x1c88]),
    (0xfb05, &[0xfb06]), (0xfb06, &[0xfb05]),
];

fn extra_cases(c: u32) -> &'static [u32] {
    match EXTRA_CASES.binary_search_by_key(&c, |e| e.0) {
        Ok(i) => EXTRA_CASES.get(i).map_or(&[][..], |e| e.1),
        Err(_) => &[],
    }
}

/// (lowercase, other char with that lowercase) pairs not reachable through `upper`.
#[rustfmt::skip]
static LOWER_PREIMAGE: [(u32, u32); 37] = [
    (0x69, 0x130), (0x6b, 0x212a), (0xdf, 0x1e9e), (0xe5, 0x212b), (0x1c6, 0x1c5), (0x1c9, 0x1c8), (0x1cc, 0x1cb),
    (0x1f3, 0x1f2), (0x3b8, 0x3f4), (0x3c9, 0x2126), (0x1f80, 0x1f88), (0x1f81, 0x1f89), (0x1f82, 0x1f8a),
    (0x1f83, 0x1f8b), (0x1f84, 0x1f8c), (0x1f85, 0x1f8d), (0x1f86, 0x1f8e), (0x1f87, 0x1f8f), (0x1f90, 0x1f98),
    (0x1f91, 0x1f99), (0x1f92, 0x1f9a), (0x1f93, 0x1f9b), (0x1f94, 0x1f9c), (0x1f95, 0x1f9d), (0x1f96, 0x1f9e),
    (0x1f97, 0x1f9f), (0x1fa0, 0x1fa8), (0x1fa1, 0x1fa9), (0x1fa2, 0x1faa), (0x1fa3, 0x1fab), (0x1fa4, 0x1fac),
    (0x1fa5, 0x1fad), (0x1fa6, 0x1fae), (0x1fa7, 0x1faf), (0x1fb3, 0x1fbc), (0x1fc3, 0x1fcc), (0x1ff3, 0x1ffc),
];

fn is_space(c: u32, ascii: bool) -> bool {
    if ascii {
        matches!(c, 9..=13 | 32)
    } else {
        matches!(c, 9..=13 | 28..=32 | 0x85 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000)
    }
}

fn in_table(table: &[(u32, u32)], c: u32) -> bool {
    let i = table.partition_point(|r| r.1 < c);
    table.get(i).is_some_and(|r| r.0 <= c)
}

fn is_digit(c: u32, ascii: bool) -> bool {
    if c < 128 {
        (c as u8).is_ascii_digit()
    } else {
        !ascii && in_table(&DIGIT_RANGES, c)
    }
}

fn is_word(c: u32, ascii: bool) -> bool {
    if c < 128 {
        (c as u8).is_ascii_alphanumeric() || c == b'_' as u32
    } else {
        !ascii && in_table(&WORD_RANGES, c)
    }
}

#[rustfmt::skip]
static WORD_RANGES: [(u32, u32); 745] = [
    (0xaa,0xaa), (0xb2,0xb3), (0xb5,0xb5), (0xb9,0xba), (0xbc,0xbe), (0xc0,0xd6), (0xd8,0xf6), (0xf8,0x2c1),
    (0x2c6,0x2d1), (0x2e0,0x2e4), (0x2ec,0x2ec), (0x2ee,0x2ee), (0x370,0x374), (0x376,0x377), (0x37a,0x37d),
    (0x37f,0x37f), (0x386,0x386), (0x388,0x38a), (0x38c,0x38c), (0x38e,0x3a1), (0x3a3,0x3f5), (0x3f7,0x481),
    (0x48a,0x52f), (0x531,0x556), (0x559,0x559), (0x560,0x588), (0x5d0,0x5ea), (0x5ef,0x5f2), (0x620,0x64a),
    (0x660,0x669), (0x66e,0x66f), (0x671,0x6d3), (0x6d5,0x6d5), (0x6e5,0x6e6), (0x6ee,0x6fc), (0x6ff,0x6ff),
    (0x710,0x710), (0x712,0x72f), (0x74d,0x7a5), (0x7b1,0x7b1), (0x7c0,0x7ea), (0x7f4,0x7f5), (0x7fa,0x7fa),
    (0x800,0x815), (0x81a,0x81a), (0x824,0x824), (0x828,0x828), (0x840,0x858), (0x860,0x86a), (0x870,0x887),
    (0x889,0x88e), (0x8a0,0x8c9), (0x904,0x939), (0x93d,0x93d), (0x950,0x950), (0x958,0x961), (0x966,0x96f),
    (0x971,0x980), (0x985,0x98c), (0x98f,0x990), (0x993,0x9a8), (0x9aa,0x9b0), (0x9b2,0x9b2), (0x9b6,0x9b9),
    (0x9bd,0x9bd), (0x9ce,0x9ce), (0x9dc,0x9dd), (0x9df,0x9e1), (0x9e6,0x9f1), (0x9f4,0x9f9), (0x9fc,0x9fc),
    (0xa05,0xa0a), (0xa0f,0xa10), (0xa13,0xa28), (0xa2a,0xa30), (0xa32,0xa33), (0xa35,0xa36), (0xa38,0xa39),
    (0xa59,0xa5c), (0xa5e,0xa5e), (0xa66,0xa6f), (0xa72,0xa74), (0xa85,0xa8d), (0xa8f,0xa91), (0xa93,0xaa8),
    (0xaaa,0xab0), (0xab2,0xab3), (0xab5,0xab9), (0xabd,0xabd), (0xad0,0xad0), (0xae0,0xae1), (0xae6,0xaef),
    (0xaf9,0xaf9), (0xb05,0xb0c), (0xb0f,0xb10), (0xb13,0xb28), (0xb2a,0xb30), (0xb32,0xb33), (0xb35,0xb39),
    (0xb3d,0xb3d), (0xb5c,0xb5d), (0xb5f,0xb61), (0xb66,0xb6f), (0xb71,0xb77), (0xb83,0xb83), (0xb85,0xb8a),
    (0xb8e,0xb90), (0xb92,0xb95), (0xb99,0xb9a), (0xb9c,0xb9c), (0xb9e,0xb9f), (0xba3,0xba4), (0xba8,0xbaa),
    (0xbae,0xbb9), (0xbd0,0xbd0), (0xbe6,0xbf2), (0xc05,0xc0c), (0xc0e,0xc10), (0xc12,0xc28), (0xc2a,0xc39),
    (0xc3d,0xc3d), (0xc58,0xc5a), (0xc5d,0xc5d), (0xc60,0xc61), (0xc66,0xc6f), (0xc78,0xc7e), (0xc80,0xc80),
    (0xc85,0xc8c), (0xc8e,0xc90), (0xc92,0xca8), (0xcaa,0xcb3), (0xcb5,0xcb9), (0xcbd,0xcbd), (0xcdd,0xcde),
    (0xce0,0xce1), (0xce6,0xcef), (0xcf1,0xcf2), (0xd04,0xd0c), (0xd0e,0xd10), (0xd12,0xd3a), (0xd3d,0xd3d),
    (0xd4e,0xd4e), (0xd54,0xd56), (0xd58,0xd61), (0xd66,0xd78), (0xd7a,0xd7f), (0xd85,0xd96), (0xd9a,0xdb1),
    (0xdb3,0xdbb), (0xdbd,0xdbd), (0xdc0,0xdc6), (0xde6,0xdef), (0xe01,0xe30), (0xe32,0xe33), (0xe40,0xe46),
    (0xe50,0xe59), (0xe81,0xe82), (0xe84,0xe84), (0xe86,0xe8a), (0xe8c,0xea3), (0xea5,0xea5), (0xea7,0xeb0),
    (0xeb2,0xeb3), (0xebd,0xebd), (0xec0,0xec4), (0xec6,0xec6), (0xed0,0xed9), (0xedc,0xedf), (0xf00,0xf00),
    (0xf20,0xf33), (0xf40,0xf47), (0xf49,0xf6c), (0xf88,0xf8c), (0x1000,0x102a), (0x103f,0x1049), (0x1050,0x1055),
    (0x105a,0x105d), (0x1061,0x1061), (0x1065,0x1066), (0x106e,0x1070), (0x1075,0x1081), (0x108e,0x108e),
    (0x1090,0x1099), (0x10a0,0x10c5), (0x10c7,0x10c7), (0x10cd,0x10cd), (0x10d0,0x10fa), (0x10fc,0x1248),
    (0x124a,0x124d), (0x1250,0x1256), (0x1258,0x1258), (0x125a,0x125d), (0x1260,0x1288), (0x128a,0x128d),
    (0x1290,0x12b0), (0x12b2,0x12b5), (0x12b8,0x12be), (0x12c0,0x12c0), (0x12c2,0x12c5), (0x12c8,0x12d6),
    (0x12d8,0x1310), (0x1312,0x1315), (0x1318,0x135a), (0x1369,0x137c), (0x1380,0x138f), (0x13a0,0x13f5),
    (0x13f8,0x13fd), (0x1401,0x166c), (0x166f,0x167f), (0x1681,0x169a), (0x16a0,0x16ea), (0x16ee,0x16f8),
    (0x1700,0x1711), (0x171f,0x1731), (0x1740,0x1751), (0x1760,0x176c), (0x176e,0x1770), (0x1780,0x17b3),
    (0x17d7,0x17d7), (0x17dc,0x17dc), (0x17e0,0x17e9), (0x17f0,0x17f9), (0x1810,0x1819), (0x1820,0x1878),
    (0x1880,0x1884), (0x1887,0x18a8), (0x18aa,0x18aa), (0x18b0,0x18f5), (0x1900,0x191e), (0x1946,0x196d),
    (0x1970,0x1974), (0x1980,0x19ab), (0x19b0,0x19c9), (0x19d0,0x19da), (0x1a00,0x1a16), (0x1a20,0x1a54),
    (0x1a80,0x1a89), (0x1a90,0x1a99), (0x1aa7,0x1aa7), (0x1b05,0x1b33), (0x1b45,0x1b4c), (0x1b50,0x1b59),
    (0x1b83,0x1ba0), (0x1bae,0x1be5), (0x1c00,0x1c23), (0x1c40,0x1c49), (0x1c4d,0x1c7d), (0x1c80,0x1c88),
    (0x1c90,0x1cba), (0x1cbd,0x1cbf), (0x1ce9,0x1cec), (0x1cee,0x1cf3), (0x1cf5,0x1cf6), (0x1cfa,0x1cfa),
    (0x1d00,0x1dbf), (0x1e00,0x1f15), (0x1f18,0x1f1d), (0x1f20,0x1f45), (0x1f48,0x1f4d), (0x1f50,0x1f57),
    (0x1f59,0x1f59), (0x1f5b,0x1f5b), (0x1f5d,0x1f5d), (0x1f5f,0x1f7d), (0x1f80,0x1fb4), (0x1fb6,0x1fbc),
    (0x1fbe,0x1fbe), (0x1fc2,0x1fc4), (0x1fc6,0x1fcc), (0x1fd0,0x1fd3), (0x1fd6,0x1fdb), (0x1fe0,0x1fec),
    (0x1ff2,0x1ff4), (0x1ff6,0x1ffc), (0x2070,0x2071), (0x2074,0x2079), (0x207f,0x2089), (0x2090,0x209c),
    (0x2102,0x2102), (0x2107,0x2107), (0x210a,0x2113), (0x2115,0x2115), (0x2119,0x211d), (0x2124,0x2124),
    (0x2126,0x2126), (0x2128,0x2128), (0x212a,0x212d), (0x212f,0x2139), (0x213c,0x213f), (0x2145,0x2149),
    (0x214e,0x214e), (0x2150,0x2189), (0x2460,0x249b), (0x24ea,0x24ff), (0x2776,0x2793), (0x2c00,0x2ce4),
    (0x2ceb,0x2cee), (0x2cf2,0x2cf3), (0x2cfd,0x2cfd), (0x2d00,0x2d25), (0x2d27,0x2d27), (0x2d2d,0x2d2d),
    (0x2d30,0x2d67), (0x2d6f,0x2d6f), (0x2d80,0x2d96), (0x2da0,0x2da6), (0x2da8,0x2dae), (0x2db0,0x2db6),
    (0x2db8,0x2dbe), (0x2dc0,0x2dc6), (0x2dc8,0x2dce), (0x2dd0,0x2dd6), (0x2dd8,0x2dde), (0x2e2f,0x2e2f),
    (0x3005,0x3007), (0x3021,0x3029), (0x3031,0x3035), (0x3038,0x303c), (0x3041,0x3096), (0x309d,0x309f),
    (0x30a1,0x30fa), (0x30fc,0x30ff), (0x3105,0x312f), (0x3131,0x318e), (0x3192,0x3195), (0x31a0,0x31bf),
    (0x31f0,0x31ff), (0x3220,0x3229), (0x3248,0x324f), (0x3251,0x325f), (0x3280,0x3289), (0x32b1,0x32bf),
    (0x3400,0x4dbf), (0x4e00,0xa48c), (0xa4d0,0xa4fd), (0xa500,0xa60c), (0xa610,0xa62b), (0xa640,0xa66e),
    (0xa67f,0xa69d), (0xa6a0,0xa6ef), (0xa717,0xa71f), (0xa722,0xa788), (0xa78b,0xa7ca), (0xa7d0,0xa7d1),
    (0xa7d3,0xa7d3), (0xa7d5,0xa7d9), (0xa7f2,0xa801), (0xa803,0xa805), (0xa807,0xa80a), (0xa80c,0xa822),
    (0xa830,0xa835), (0xa840,0xa873), (0xa882,0xa8b3), (0xa8d0,0xa8d9), (0xa8f2,0xa8f7), (0xa8fb,0xa8fb),
    (0xa8fd,0xa8fe), (0xa900,0xa925), (0xa930,0xa946), (0xa960,0xa97c), (0xa984,0xa9b2), (0xa9cf,0xa9d9),
    (0xa9e0,0xa9e4), (0xa9e6,0xa9fe), (0xaa00,0xaa28), (0xaa40,0xaa42), (0xaa44,0xaa4b), (0xaa50,0xaa59),
    (0xaa60,0xaa76), (0xaa7a,0xaa7a), (0xaa7e,0xaaaf), (0xaab1,0xaab1), (0xaab5,0xaab6), (0xaab9,0xaabd),
    (0xaac0,0xaac0), (0xaac2,0xaac2), (0xaadb,0xaadd), (0xaae0,0xaaea), (0xaaf2,0xaaf4), (0xab01,0xab06),
    (0xab09,0xab0e), (0xab11,0xab16), (0xab20,0xab26), (0xab28,0xab2e), (0xab30,0xab5a), (0xab5c,0xab69),
    (0xab70,0xabe2), (0xabf0,0xabf9), (0xac00,0xd7a3), (0xd7b0,0xd7c6), (0xd7cb,0xd7fb), (0xf900,0xfa6d),
    (0xfa70,0xfad9), (0xfb00,0xfb06), (0xfb13,0xfb17), (0xfb1d,0xfb1d), (0xfb1f,0xfb28), (0xfb2a,0xfb36),
    (0xfb38,0xfb3c), (0xfb3e,0xfb3e), (0xfb40,0xfb41), (0xfb43,0xfb44), (0xfb46,0xfbb1), (0xfbd3,0xfd3d),
    (0xfd50,0xfd8f), (0xfd92,0xfdc7), (0xfdf0,0xfdfb), (0xfe70,0xfe74), (0xfe76,0xfefc), (0xff10,0xff19),
    (0xff21,0xff3a), (0xff41,0xff5a), (0xff66,0xffbe), (0xffc2,0xffc7), (0xffca,0xffcf), (0xffd2,0xffd7),
    (0xffda,0xffdc), (0x10000,0x1000b), (0x1000d,0x10026), (0x10028,0x1003a), (0x1003c,0x1003d), (0x1003f,0x1004d),
    (0x10050,0x1005d), (0x10080,0x100fa), (0x10107,0x10133), (0x10140,0x10178), (0x1018a,0x1018b), (0x10280,0x1029c),
    (0x102a0,0x102d0), (0x102e1,0x102fb), (0x10300,0x10323), (0x1032d,0x1034a), (0x10350,0x10375), (0x10380,0x1039d),
    (0x103a0,0x103c3), (0x103c8,0x103cf), (0x103d1,0x103d5), (0x10400,0x1049d), (0x104a0,0x104a9), (0x104b0,0x104d3),
    (0x104d8,0x104fb), (0x10500,0x10527), (0x10530,0x10563), (0x10570,0x1057a), (0x1057c,0x1058a), (0x1058c,0x10592),
    (0x10594,0x10595), (0x10597,0x105a1), (0x105a3,0x105b1), (0x105b3,0x105b9), (0x105bb,0x105bc), (0x10600,0x10736),
    (0x10740,0x10755), (0x10760,0x10767), (0x10780,0x10785), (0x10787,0x107b0), (0x107b2,0x107ba), (0x10800,0x10805),
    (0x10808,0x10808), (0x1080a,0x10835), (0x10837,0x10838), (0x1083c,0x1083c), (0x1083f,0x10855), (0x10858,0x10876),
    (0x10879,0x1089e), (0x108a7,0x108af), (0x108e0,0x108f2), (0x108f4,0x108f5), (0x108fb,0x1091b), (0x10920,0x10939),
    (0x10980,0x109b7), (0x109bc,0x109cf), (0x109d2,0x10a00), (0x10a10,0x10a13), (0x10a15,0x10a17), (0x10a19,0x10a35),
    (0x10a40,0x10a48), (0x10a60,0x10a7e), (0x10a80,0x10a9f), (0x10ac0,0x10ac7), (0x10ac9,0x10ae4), (0x10aeb,0x10aef),
    (0x10b00,0x10b35), (0x10b40,0x10b55), (0x10b58,0x10b72), (0x10b78,0x10b91), (0x10ba9,0x10baf), (0x10c00,0x10c48),
    (0x10c80,0x10cb2), (0x10cc0,0x10cf2), (0x10cfa,0x10d23), (0x10d30,0x10d39), (0x10e60,0x10e7e), (0x10e80,0x10ea9),
    (0x10eb0,0x10eb1), (0x10f00,0x10f27), (0x10f30,0x10f45), (0x10f51,0x10f54), (0x10f70,0x10f81), (0x10fb0,0x10fcb),
    (0x10fe0,0x10ff6), (0x11003,0x11037), (0x11052,0x1106f), (0x11071,0x11072), (0x11075,0x11075), (0x11083,0x110af),
    (0x110d0,0x110e8), (0x110f0,0x110f9), (0x11103,0x11126), (0x11136,0x1113f), (0x11144,0x11144), (0x11147,0x11147),
    (0x11150,0x11172), (0x11176,0x11176), (0x11183,0x111b2), (0x111c1,0x111c4), (0x111d0,0x111da), (0x111dc,0x111dc),
    (0x111e1,0x111f4), (0x11200,0x11211), (0x11213,0x1122b), (0x1123f,0x11240), (0x11280,0x11286), (0x11288,0x11288),
    (0x1128a,0x1128d), (0x1128f,0x1129d), (0x1129f,0x112a8), (0x112b0,0x112de), (0x112f0,0x112f9), (0x11305,0x1130c),
    (0x1130f,0x11310), (0x11313,0x11328), (0x1132a,0x11330), (0x11332,0x11333), (0x11335,0x11339), (0x1133d,0x1133d),
    (0x11350,0x11350), (0x1135d,0x11361), (0x11400,0x11434), (0x11447,0x1144a), (0x11450,0x11459), (0x1145f,0x11461),
    (0x11480,0x114af), (0x114c4,0x114c5), (0x114c7,0x114c7), (0x114d0,0x114d9), (0x11580,0x115ae), (0x115d8,0x115db),
    (0x11600,0x1162f), (0x11644,0x11644), (0x11650,0x11659), (0x11680,0x116aa), (0x116b8,0x116b8), (0x116c0,0x116c9),
    (0x11700,0x1171a), (0x11730,0x1173b), (0x11740,0x11746), (0x11800,0x1182b), (0x118a0,0x118f2), (0x118ff,0x11906),
    (0x11909,0x11909), (0x1190c,0x11913), (0x11915,0x11916), (0x11918,0x1192f), (0x1193f,0x1193f), (0x11941,0x11941),
    (0x11950,0x11959), (0x119a0,0x119a7), (0x119aa,0x119d0), (0x119e1,0x119e1), (0x119e3,0x119e3), (0x11a00,0x11a00),
    (0x11a0b,0x11a32), (0x11a3a,0x11a3a), (0x11a50,0x11a50), (0x11a5c,0x11a89), (0x11a9d,0x11a9d), (0x11ab0,0x11af8),
    (0x11c00,0x11c08), (0x11c0a,0x11c2e), (0x11c40,0x11c40), (0x11c50,0x11c6c), (0x11c72,0x11c8f), (0x11d00,0x11d06),
    (0x11d08,0x11d09), (0x11d0b,0x11d30), (0x11d46,0x11d46), (0x11d50,0x11d59), (0x11d60,0x11d65), (0x11d67,0x11d68),
    (0x11d6a,0x11d89), (0x11d98,0x11d98), (0x11da0,0x11da9), (0x11ee0,0x11ef2), (0x11f02,0x11f02), (0x11f04,0x11f10),
    (0x11f12,0x11f33), (0x11f50,0x11f59), (0x11fb0,0x11fb0), (0x11fc0,0x11fd4), (0x12000,0x12399), (0x12400,0x1246e),
    (0x12480,0x12543), (0x12f90,0x12ff0), (0x13000,0x1342f), (0x13441,0x13446), (0x14400,0x14646), (0x16800,0x16a38),
    (0x16a40,0x16a5e), (0x16a60,0x16a69), (0x16a70,0x16abe), (0x16ac0,0x16ac9), (0x16ad0,0x16aed), (0x16b00,0x16b2f),
    (0x16b40,0x16b43), (0x16b50,0x16b59), (0x16b5b,0x16b61), (0x16b63,0x16b77), (0x16b7d,0x16b8f), (0x16e40,0x16e96),
    (0x16f00,0x16f4a), (0x16f50,0x16f50), (0x16f93,0x16f9f), (0x16fe0,0x16fe1), (0x16fe3,0x16fe3), (0x17000,0x187f7),
    (0x18800,0x18cd5), (0x18d00,0x18d08), (0x1aff0,0x1aff3), (0x1aff5,0x1affb), (0x1affd,0x1affe), (0x1b000,0x1b122),
    (0x1b132,0x1b132), (0x1b150,0x1b152), (0x1b155,0x1b155), (0x1b164,0x1b167), (0x1b170,0x1b2fb), (0x1bc00,0x1bc6a),
    (0x1bc70,0x1bc7c), (0x1bc80,0x1bc88), (0x1bc90,0x1bc99), (0x1d2c0,0x1d2d3), (0x1d2e0,0x1d2f3), (0x1d360,0x1d378),
    (0x1d400,0x1d454), (0x1d456,0x1d49c), (0x1d49e,0x1d49f), (0x1d4a2,0x1d4a2), (0x1d4a5,0x1d4a6), (0x1d4a9,0x1d4ac),
    (0x1d4ae,0x1d4b9), (0x1d4bb,0x1d4bb), (0x1d4bd,0x1d4c3), (0x1d4c5,0x1d505), (0x1d507,0x1d50a), (0x1d50d,0x1d514),
    (0x1d516,0x1d51c), (0x1d51e,0x1d539), (0x1d53b,0x1d53e), (0x1d540,0x1d544), (0x1d546,0x1d546), (0x1d54a,0x1d550),
    (0x1d552,0x1d6a5), (0x1d6a8,0x1d6c0), (0x1d6c2,0x1d6da), (0x1d6dc,0x1d6fa), (0x1d6fc,0x1d714), (0x1d716,0x1d734),
    (0x1d736,0x1d74e), (0x1d750,0x1d76e), (0x1d770,0x1d788), (0x1d78a,0x1d7a8), (0x1d7aa,0x1d7c2), (0x1d7c4,0x1d7cb),
    (0x1d7ce,0x1d7ff), (0x1df00,0x1df1e), (0x1df25,0x1df2a), (0x1e030,0x1e06d), (0x1e100,0x1e12c), (0x1e137,0x1e13d),
    (0x1e140,0x1e149), (0x1e14e,0x1e14e), (0x1e290,0x1e2ad), (0x1e2c0,0x1e2eb), (0x1e2f0,0x1e2f9), (0x1e4d0,0x1e4eb),
    (0x1e4f0,0x1e4f9), (0x1e7e0,0x1e7e6), (0x1e7e8,0x1e7eb), (0x1e7ed,0x1e7ee), (0x1e7f0,0x1e7fe), (0x1e800,0x1e8c4),
    (0x1e8c7,0x1e8cf), (0x1e900,0x1e943), (0x1e94b,0x1e94b), (0x1e950,0x1e959), (0x1ec71,0x1ecab), (0x1ecad,0x1ecaf),
    (0x1ecb1,0x1ecb4), (0x1ed01,0x1ed2d), (0x1ed2f,0x1ed3d), (0x1ee00,0x1ee03), (0x1ee05,0x1ee1f), (0x1ee21,0x1ee22),
    (0x1ee24,0x1ee24), (0x1ee27,0x1ee27), (0x1ee29,0x1ee32), (0x1ee34,0x1ee37), (0x1ee39,0x1ee39), (0x1ee3b,0x1ee3b),
    (0x1ee42,0x1ee42), (0x1ee47,0x1ee47), (0x1ee49,0x1ee49), (0x1ee4b,0x1ee4b), (0x1ee4d,0x1ee4f), (0x1ee51,0x1ee52),
    (0x1ee54,0x1ee54), (0x1ee57,0x1ee57), (0x1ee59,0x1ee59), (0x1ee5b,0x1ee5b), (0x1ee5d,0x1ee5d), (0x1ee5f,0x1ee5f),
    (0x1ee61,0x1ee62), (0x1ee64,0x1ee64), (0x1ee67,0x1ee6a), (0x1ee6c,0x1ee72), (0x1ee74,0x1ee77), (0x1ee79,0x1ee7c),
    (0x1ee7e,0x1ee7e), (0x1ee80,0x1ee89), (0x1ee8b,0x1ee9b), (0x1eea1,0x1eea3), (0x1eea5,0x1eea9), (0x1eeab,0x1eebb),
    (0x1f100,0x1f10c), (0x1fbf0,0x1fbf9), (0x20000,0x2a6df), (0x2a700,0x2b739), (0x2b740,0x2b81d), (0x2b820,0x2cea1),
    (0x2ceb0,0x2ebe0), (0x2ebf0,0x2ee5d), (0x2f800,0x2fa1d), (0x30000,0x3134a), (0x31350,0x323af),
];

#[rustfmt::skip]
static DIGIT_RANGES: [(u32, u32); 63] = [
    (0x660,0x669), (0x6f0,0x6f9), (0x7c0,0x7c9), (0x966,0x96f), (0x9e6,0x9ef), (0xa66,0xa6f), (0xae6,0xaef),
    (0xb66,0xb6f), (0xbe6,0xbef), (0xc66,0xc6f), (0xce6,0xcef), (0xd66,0xd6f), (0xde6,0xdef), (0xe50,0xe59),
    (0xed0,0xed9), (0xf20,0xf29), (0x1040,0x1049), (0x1090,0x1099), (0x17e0,0x17e9), (0x1810,0x1819), (0x1946,0x194f),
    (0x19d0,0x19d9), (0x1a80,0x1a89), (0x1a90,0x1a99), (0x1b50,0x1b59), (0x1bb0,0x1bb9), (0x1c40,0x1c49),
    (0x1c50,0x1c59), (0xa620,0xa629), (0xa8d0,0xa8d9), (0xa900,0xa909), (0xa9d0,0xa9d9), (0xa9f0,0xa9f9),
    (0xaa50,0xaa59), (0xabf0,0xabf9), (0xff10,0xff19), (0x104a0,0x104a9), (0x10d30,0x10d39), (0x11066,0x1106f),
    (0x110f0,0x110f9), (0x11136,0x1113f), (0x111d0,0x111d9), (0x112f0,0x112f9), (0x11450,0x11459), (0x114d0,0x114d9),
    (0x11650,0x11659), (0x116c0,0x116c9), (0x11730,0x11739), (0x118e0,0x118e9), (0x11950,0x11959), (0x11c50,0x11c59),
    (0x11d50,0x11d59), (0x11da0,0x11da9), (0x11f50,0x11f59), (0x16a60,0x16a69), (0x16ac0,0x16ac9), (0x16b50,0x16b59),
    (0x1d7ce,0x1d7ff), (0x1e140,0x1e149), (0x1e2f0,0x1e2f9), (0x1e4f0,0x1e4f9), (0x1e950,0x1e959), (0x1fbf0,0x1fbf9),
];
// ---------------------------------------------------------------- syntax tree

const CAT_D: u8 = 1;
const CAT_NOT_D: u8 = 2;
const CAT_S: u8 = 4;
const CAT_NOT_S: u8 = 8;
const CAT_W: u8 = 16;
const CAT_NOT_W: u8 = 32;

#[derive(Clone, PartialEq, Eq, Default)]
struct SetAst {
    negate: bool,
    lits: Vec<u32>,
    ranges: Vec<(u32, u32)>,
    cats: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Anchor {
    Start,
    End,
    StrStart,
    StrEnd,
    Boundary,
    NotBoundary,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Greedy,
    Lazy,
    Possessive,
}

enum Node {
    Lit(u32),
    NotLit(u32),
    Any,
    Set(Box<SetAst>),
    At(Anchor),
    Branch(Vec<Vec<Node>>),
    Group { idx: Option<usize>, add: u32, del: u32, body: Vec<Node> },
    Atomic(Vec<Node>),
    Repeat { min: u32, max: u32, kind: Kind, body: Vec<Node> },
    Look { behind: bool, negate: bool, body: Vec<Node> },
    Fail,
    Ref(usize),
    Cond { group: usize, yes: Vec<Node>, no: Option<Vec<Node>> },
}

/// Equality for the single items that may be factored out of a branch.
fn same_item(a: &Node, b: &Node) -> bool {
    match (a, b) {
        (Node::Lit(x), Node::Lit(y)) | (Node::NotLit(x), Node::NotLit(y)) => x == y,
        (Node::Any, Node::Any) => true,
        (Node::Set(x), Node::Set(y)) => x == y,
        (Node::At(x), Node::At(y)) => x == y,
        (Node::Ref(x), Node::Ref(y)) => x == y,
        _ => false,
    }
}

fn dedup_keep_order(v: &mut Vec<u32>) {
    let mut seen = std::collections::HashSet::new();
    v.retain(|c| seen.insert(*c));
}

/// A set with exactly one literal becomes a plain literal.
fn set_node(mut set: SetAst) -> Node {
    dedup_keep_order(&mut set.lits);
    if set.ranges.is_empty() && set.cats == 0 && set.lits.len() == 1 {
        let c = set.lits.first().copied().unwrap_or(0);
        return if set.negate { Node::NotLit(c) } else { Node::Lit(c) };
    }
    Node::Set(Box::new(set))
}

fn width(nodes: &[Node], groups: &[Option<(u64, u64)>]) -> (u64, u64) {
    let (mut lo, mut hi) = (0u64, 0u64);
    for node in nodes {
        let (a, b) = match node {
            Node::Lit(_) | Node::NotLit(_) | Node::Any | Node::Set(_) => (1, 1),
            Node::At(_) | Node::Look { .. } | Node::Fail => (0, 0),
            Node::Branch(alts) => {
                let (mut a, mut b) = (u64::MAX, 0);
                for alt in alts {
                    let (x, y) = width(alt, groups);
                    a = a.min(x);
                    b = b.max(y);
                }
                (a, b)
            }
            Node::Group { body, .. } | Node::Atomic(body) => width(body, groups),
            Node::Repeat { min, max, body, .. } => {
                let (x, y) = width(body, groups);
                let top = if *max == INF && y != 0 { u64::MAX } else { y.saturating_mul(u64::from(*max)) };
                (x.saturating_mul(u64::from(*min)), top)
            }
            Node::Ref(g) => groups.get(*g).copied().flatten().unwrap_or((0, 0)),
            Node::Cond { yes, no, .. } => {
                let (mut a, mut b) = width(yes, groups);
                match no {
                    Some(no) => {
                        let (x, y) = width(no, groups);
                        a = a.min(x);
                        b = b.max(y);
                    }
                    None => a = 0,
                }
                (a, b)
            }
        };
        lo = lo.saturating_add(a);
        hi = hi.saturating_add(b);
    }
    (lo, hi)
}

// ---------------------------------------------------------------- tokenizer

/// One pattern token: a char, or a backslash with the char after it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tok {
    Ch(char),
    Esc(char),
}

impl Tok {
    fn len(self) -> usize {
        match self {
            Tok::Ch(_) => 1,
            Tok::Esc(_) => 2,
        }
    }
    fn text(self) -> String {
        match self {
            Tok::Ch(c) => c.to_string(),
            Tok::Esc(c) => format!("\\{c}"),
        }
    }
}

struct Source {
    chars: Vec<char>,
    index: usize,
    next: Option<Tok>,
}

impl Source {
    fn advance(&mut self) -> Result<(), ReError> {
        self.next = None;
        let Some(&c) = self.chars.get(self.index) else { return Ok(()) };
        if c == '\\' {
            let Some(&d) = self.chars.get(self.index + 1) else {
                return Err(error("bad escape (end of pattern)", self.chars.len() - 1));
            };
            self.next = Some(Tok::Esc(d));
            self.index += 2;
        } else {
            self.next = Some(Tok::Ch(c));
            self.index += 1;
        }
        Ok(())
    }
    fn get(&mut self) -> Result<Option<Tok>, ReError> {
        let t = self.next;
        self.advance()?;
        Ok(t)
    }
    fn eat(&mut self, c: char) -> Result<bool, ReError> {
        if self.next == Some(Tok::Ch(c)) {
            self.advance()?;
            return Ok(true);
        }
        Ok(false)
    }
    fn tell(&self) -> usize {
        self.index - self.next.map_or(0, Tok::len)
    }
    fn seek(&mut self, index: usize) -> Result<(), ReError> {
        self.index = index;
        self.advance()
    }
    /// Error located `back` chars before the current token.
    fn err(&self, msg: impl Into<String>, back: usize) -> ReError {
        error(msg, self.tell().saturating_sub(back))
    }
    fn get_while(&mut self, limit: usize, pred: fn(char) -> bool) -> Result<String, ReError> {
        let mut out = String::new();
        for _ in 0..limit {
            match self.next {
                Some(Tok::Ch(c)) if pred(c) => out.push(c),
                _ => break,
            }
            self.advance()?;
        }
        Ok(out)
    }
    fn get_until(&mut self, end: char, name: &str) -> Result<String, ReError> {
        let mut out = String::new();
        let mut count = 0;
        loop {
            let t = self.get()?;
            match t {
                None if count == 0 => return Err(self.err(format!("missing {name}"), 0)),
                None => return Err(self.err(format!("missing {end}, unterminated name"), count)),
                Some(Tok::Ch(c)) if c == end => {
                    if count == 0 {
                        return Err(self.err(format!("missing {name}"), 1));
                    }
                    return Ok(out);
                }
                Some(t) => {
                    out.push_str(&t.text());
                    count += t.len();
                }
            }
        }
    }
}

/// Python-like `repr` of a str, for error messages.
fn repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::new();
    out.push(quote);
    for c in s.chars() {
        let n = c as u32;
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ if c == quote => {
                out.push('\\');
                out.push(c);
            }
            _ if c == ' ' => out.push(c),
            _ if c.is_control() || c.is_whitespace() || matches!(n, 0xad | 0x200b..=0x200f | 0x2028..=0x202e | 0x2060..=0x2064 | 0xfeff | 0xe000..=0xf8ff) => {
                if n < 0x100 {
                    out.push_str(&format!("\\x{n:02x}"));
                } else if n < 0x10000 {
                    out.push_str(&format!("\\u{n:04x}"));
                } else {
                    out.push_str(&format!("\\U{n:08x}"));
                }
            }
            _ => out.push(c),
        }
    }
    out.push(quote);
    out
}

fn is_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else { return false };
    let start = |c: char| c == '_' || (c.is_alphabetic() && is_word(c as u32, false));
    let part = |c: char| start(c) || c.is_alphabetic() || is_digit(c as u32, false) || matches!(c as u32, 0x300..=0x36f);
    start(first) && chars.all(part)
}

// ---------------------------------------------------------------- parser

fn flag_bit(c: char) -> Option<u32> {
    Some(match c {
        'i' => I,
        'L' => L,
        'm' => M,
        's' => S,
        'x' => X,
        'a' => A,
        'u' => U,
        _ => return None,
    })
}

const TYPE_FLAGS: u32 = A | L | U;

enum ClassItem {
    Lit(u32),
    Cat(u8),
}

fn category(c: char) -> Option<u8> {
    Some(match c {
        'd' => CAT_D,
        'D' => CAT_NOT_D,
        's' => CAT_S,
        'S' => CAT_NOT_S,
        'w' => CAT_W,
        'W' => CAT_NOT_W,
        _ => return None,
    })
}

fn simple_escape(c: char) -> Option<u32> {
    Some(match c {
        'a' => 7,
        'f' => 12,
        'n' => 10,
        'r' => 13,
        't' => 9,
        'v' => 11,
        '\\' => 92,
        _ => return None,
    })
}

struct Parser {
    src: Source,
    flags: u32,
    /// Indexed by group number; `None` while the group is still open.
    widths: Vec<Option<(u64, u64)>>,
    names: Vec<(String, usize)>,
    by_name: HashMap<String, usize>,
    /// Group count when the outermost enclosing look-behind started.
    lookbehind: Option<usize>,
    cond_refs: Vec<(usize, usize)>,
}

impl Parser {
    fn alternation(&mut self, mut verbose: bool, depth: usize) -> Result<Vec<Node>, ReError> {
        let mut alts = Vec::new();
        loop {
            let first = depth == 0 && alts.is_empty();
            alts.push(self.sequence(verbose, depth, first)?);
            if !self.src.eat('|')? {
                break;
            }
            if depth == 0 {
                verbose = self.flags & X != 0;
            }
        }
        if alts.len() == 1 {
            return Ok(alts.pop().unwrap_or_default());
        }
        // Factor out a common prefix of single items.
        let mut shared = 0;
        loop {
            let Some(head) = alts.first().and_then(|a| a.get(shared)) else { break };
            if !alts.iter().all(|a| a.get(shared).is_some_and(|n| same_item(n, head))) {
                break;
            }
            shared += 1;
        }
        let mut out = Vec::new();
        if shared > 0 {
            for (i, alt) in alts.iter_mut().enumerate() {
                let head: Vec<Node> = alt.drain(..shared).collect();
                if i == 0 {
                    out = head;
                }
            }
        }
        // Alternatives that are all one char (or one non-negated set) form a set.
        let single = |a: &Vec<Node>| a.len() == 1 && matches!(a.first(), Some(Node::Lit(_))) || a.len() == 1 && matches!(a.first(), Some(Node::Set(s)) if !s.negate);
        if alts.iter().all(single) {
            let mut set = SetAst::default();
            for alt in &alts {
                match alt.first() {
                    Some(Node::Lit(c)) => set.lits.push(*c),
                    Some(Node::Set(s)) => {
                        set.lits.extend_from_slice(&s.lits);
                        set.ranges.extend_from_slice(&s.ranges);
                        set.cats |= s.cats;
                    }
                    _ => {}
                }
            }
            dedup_keep_order(&mut set.lits);
            out.push(Node::Set(Box::new(set)));
        } else {
            out.push(Node::Branch(alts));
        }
        Ok(out)
    }

    fn sequence(&mut self, mut verbose: bool, depth: usize, first: bool) -> Result<Vec<Node>, ReError> {
        let mut seq: Vec<Node> = Vec::new();
        loop {
            match self.src.next {
                None | Some(Tok::Ch('|')) | Some(Tok::Ch(')')) => break,
                _ => {}
            }
            let Some(tok) = self.src.get()? else { break };
            if verbose {
                match tok {
                    Tok::Ch(' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c') => continue,
                    Tok::Ch('#') => {
                        while !matches!(self.src.get()?, None | Some(Tok::Ch('\n'))) {}
                        continue;
                    }
                    _ => {}
                }
            }
            match tok {
                Tok::Esc(c) => {
                    let node = self.escape(c)?;
                    seq.push(node);
                }
                Tok::Ch('[') => {
                    let node = self.class()?;
                    seq.push(node);
                }
                Tok::Ch(q @ ('*' | '+' | '?' | '{')) => self.quantifier(q, &mut seq)?,
                Tok::Ch('.') => seq.push(Node::Any),
                Tok::Ch('^') => seq.push(Node::At(Anchor::Start)),
                Tok::Ch('$') => seq.push(Node::At(Anchor::End)),
                Tok::Ch('(') => self.group(&mut verbose, depth, first, &mut seq)?,
                Tok::Ch(c) => seq.push(Node::Lit(c as u32)),
            }
        }
        // Splice plain non-capturing groups into the sequence.
        if seq.iter().any(|n| matches!(n, Node::Group { idx: None, add: 0, del: 0, .. })) {
            let mut flat = Vec::with_capacity(seq.len());
            for node in seq {
                match node {
                    Node::Group { idx: None, add: 0, del: 0, body } => flat.extend(body),
                    other => flat.push(other),
                }
            }
            return Ok(flat);
        }
        Ok(seq)
    }

    fn quantifier(&mut self, q: char, seq: &mut Vec<Node>) -> Result<(), ReError> {
        let here = self.src.tell();
        let (mut min, mut max) = match q {
            '?' => (0, 1),
            '*' => (0, INF),
            '+' => (1, INF),
            _ => (0, INF),
        };
        if q == '{' {
            if self.src.next == Some(Tok::Ch('}')) {
                seq.push(Node::Lit(u32::from(b'{')));
                return Ok(());
            }
            let digit = |c: char| c.is_ascii_digit();
            let lo = self.src.get_while(usize::MAX, digit)?;
            let hi = if self.src.eat(',')? { self.src.get_while(usize::MAX, digit)? } else { lo.clone() };
            if !self.src.eat('}')? {
                seq.push(Node::Lit(u32::from(b'{')));
                return self.src.seek(here);
            }
            let number = |s: &str| -> Result<u32, ReError> {
                let mut v: u64 = 0;
                for b in s.bytes() {
                    v = v.saturating_mul(10).saturating_add(u64::from(b.wrapping_sub(b'0')));
                }
                if v >= u64::from(INF) {
                    return Err(error("the repetition number is too large", usize::MAX));
                }
                Ok(v as u32)
            };
            if !lo.is_empty() {
                min = number(&lo)?;
            }
            if !hi.is_empty() {
                max = number(&hi)?;
                if max < min {
                    return Err(self.src.err("min repeat greater than max repeat", self.src.tell() - here));
                }
            }
        }
        let back = self.src.tell() - here + 1;
        match seq.last() {
            None | Some(Node::At(_)) => return Err(self.src.err("nothing to repeat", back)),
            Some(Node::Repeat { .. }) => return Err(self.src.err("multiple repeat", back)),
            _ => {}
        }
        let Some(item) = seq.pop() else { return Ok(()) };
        let body = match item {
            Node::Group { idx: None, add: 0, del: 0, body } => body,
            other => vec![other],
        };
        let kind = if self.src.eat('?')? {
            Kind::Lazy
        } else if self.src.eat('+')? {
            Kind::Possessive
        } else {
            Kind::Greedy
        };
        seq.push(Node::Repeat { min, max, kind, body });
        Ok(())
    }

    fn closed(&self, group: usize) -> bool {
        self.widths.get(group).is_some_and(|w| w.is_some())
    }

    fn check_lookbehind_ref(&self, group: usize) -> Result<(), ReError> {
        if let Some(limit) = self.lookbehind {
            if !self.closed(group) {
                return Err(self.src.err("cannot refer to an open group", 0));
            }
            if group >= limit {
                return Err(self.src.err("cannot refer to group defined in the same lookbehind subpattern", 0));
            }
        }
        Ok(())
    }

    fn check_name(&self, name: &str) -> Result<(), ReError> {
        if !is_identifier(name) {
            return Err(self.src.err(format!("bad character in group name {}", repr(name)), name.chars().count() + 1));
        }
        Ok(())
    }

    fn close(&mut self, start: usize) -> Result<(), ReError> {
        if !self.src.eat(')')? {
            return Err(self.src.err("missing ), unterminated subpattern", self.src.tell().saturating_sub(start)));
        }
        Ok(())
    }

    fn nested(&self, depth: usize) -> Result<usize, ReError> {
        if depth >= MAX_NEST {
            return Err(self.src.err("pattern too deeply nested", 0));
        }
        Ok(depth + 1)
    }

    /// Parses what follows `(`.
    fn group(&mut self, verbose: &mut bool, depth: usize, first: bool, seq: &mut Vec<Node>) -> Result<(), ReError> {
        let start = self.src.tell() - 1;
        let mut capture = true;
        let mut atomic = false;
        let mut name: Option<String> = None;
        let (mut add, mut del) = (0, 0);
        if self.src.eat('?')? {
            let Some(tok) = self.src.get()? else { return Err(self.src.err("unexpected end of pattern", 0)) };
            match tok {
                Tok::Ch('P') => {
                    if self.src.eat('<')? {
                        let n = self.src.get_until('>', "group name")?;
                        self.check_name(&n)?;
                        name = Some(n);
                    } else if self.src.eat('=')? {
                        let n = self.src.get_until(')', "group name")?;
                        self.check_name(&n)?;
                        let back = n.chars().count() + 1;
                        let Some(&gid) = self.by_name.get(&n) else {
                            return Err(self.src.err(format!("unknown group name {}", repr(&n)), back));
                        };
                        if !self.closed(gid) {
                            return Err(self.src.err("cannot refer to an open group", back));
                        }
                        self.check_lookbehind_ref(gid)?;
                        seq.push(Node::Ref(gid));
                        return Ok(());
                    } else {
                        let Some(t) = self.src.get()? else { return Err(self.src.err("unexpected end of pattern", 0)) };
                        return Err(self.src.err(format!("unknown extension ?P{}", t.text()), t.len() + 2));
                    }
                }
                Tok::Ch(':') => capture = false,
                Tok::Ch('#') => loop {
                    if self.src.next.is_none() {
                        return Err(self.src.err("missing ), unterminated comment", self.src.tell().saturating_sub(start)));
                    }
                    if self.src.get()? == Some(Tok::Ch(')')) {
                        return Ok(());
                    }
                },
                Tok::Ch(c @ ('=' | '!' | '<')) => {
                    let mut kind = c;
                    let behind = c == '<';
                    let saved = self.lookbehind;
                    if behind {
                        let Some(t) = self.src.get()? else { return Err(self.src.err("unexpected end of pattern", 0)) };
                        match t {
                            Tok::Ch(k @ ('=' | '!')) => kind = k,
                            _ => return Err(self.src.err(format!("unknown extension ?<{}", t.text()), t.len() + 2)),
                        }
                        if self.lookbehind.is_none() {
                            self.lookbehind = Some(self.widths.len());
                        }
                    }
                    let inner = self.nested(depth)?;
                    let body = self.alternation(*verbose, inner)?;
                    if behind {
                        self.lookbehind = saved;
                    }
                    self.close(start)?;
                    let negate = kind == '!';
                    seq.push(if negate && body.is_empty() { Node::Fail } else { Node::Look { behind, negate, body } });
                    return Ok(());
                }
                Tok::Ch('(') => return self.conditional(*verbose, depth, start, seq),
                Tok::Ch('>') => {
                    capture = false;
                    atomic = true;
                }
                Tok::Ch(c) if c == '-' || flag_bit(c).is_some() => match self.inline_flags(c)? {
                    None => {
                        if !first || !seq.is_empty() {
                            return Err(self.src.err("global flags not at the start of the expression", self.src.tell().saturating_sub(start)));
                        }
                        *verbose = self.flags & X != 0;
                        return Ok(());
                    }
                    Some((a, d)) => {
                        add = a;
                        del = d;
                        capture = false;
                    }
                },
                t => return Err(self.src.err(format!("unknown extension ?{}", t.text()), t.len() + 1)),
            }
        }
        let mut group = None;
        if capture {
            let gid = self.widths.len();
            if gid > MAX_GROUPS {
                return Err(self.src.err("too many groups", 0));
            }
            self.widths.push(None);
            if let Some(n) = name {
                if let Some(&old) = self.by_name.get(&n) {
                    let msg = format!("redefinition of group name {} as group {gid}; was group {old}", repr(&n));
                    return Err(self.src.err(msg, n.chars().count() + 1));
                }
                self.by_name.insert(n.clone(), gid);
                self.names.push((n, gid));
            }
            group = Some(gid);
        }
        let sub_verbose = (*verbose || add & X != 0) && del & X == 0;
        let inner = self.nested(depth)?;
        let body = self.alternation(sub_verbose, inner)?;
        self.close(start)?;
        if let Some(gid) = group {
            let w = width(&body, &self.widths);
            if let Some(slot) = self.widths.get_mut(gid) {
                *slot = Some(w);
            }
        }
        seq.push(if atomic { Node::Atomic(body) } else { Node::Group { idx: group, add, del, body } });
        Ok(())
    }

    fn conditional(&mut self, verbose: bool, depth: usize, start: usize, seq: &mut Vec<Node>) -> Result<(), ReError> {
        let cond = self.src.get_until(')', "group name")?;
        let back = cond.chars().count() + 1;
        let group = if !cond.is_empty() && cond.bytes().all(|b| b.is_ascii_digit()) {
            let n = cond.parse::<usize>().unwrap_or(usize::MAX);
            if n == 0 {
                return Err(self.src.err("bad group number", back));
            }
            if n >= 0x4000_0000 {
                return Err(self.src.err(format!("invalid group reference {}", cond.trim_start_matches('0')), back));
            }
            self.cond_refs.push((n, self.src.tell().saturating_sub(back)));
            n
        } else {
            self.check_name(&cond)?;
            let Some(&gid) = self.by_name.get(&cond) else {
                return Err(self.src.err(format!("unknown group name {}", repr(&cond)), back));
            };
            gid
        };
        self.check_lookbehind_ref(group)?;
        let inner = self.nested(depth)?;
        let yes = self.sequence(verbose, inner, false)?;
        let mut no = None;
        if self.src.eat('|')? {
            no = Some(self.sequence(verbose, inner, false)?);
            if self.src.next == Some(Tok::Ch('|')) {
                return Err(self.src.err("conditional backref with more than two branches", 0));
            }
        }
        self.close(start)?;
        seq.push(Node::Cond { group, yes, no });
        Ok(())
    }

    /// Returns `None` for global flags `(?i)`, or the flags added and removed by a scoped group.
    fn inline_flags(&mut self, first: char) -> Result<Option<(u32, u32)>, ReError> {
        let (mut add, mut del) = (0u32, 0u32);
        let mut c = Tok::Ch(first);
        let alpha = |t: Tok| matches!(t, Tok::Ch(c) if c.is_alphabetic());
        let bit = |t: Tok| match t {
            Tok::Ch(c) => flag_bit(c),
            Tok::Esc(_) => None,
        };
        if c != Tok::Ch('-') {
            loop {
                let flag = bit(c).unwrap_or(0);
                if flag == L {
                    return Err(self.src.err("bad inline flags: cannot use 'L' flag with a str pattern", 0));
                }
                add |= flag;
                if flag & TYPE_FLAGS != 0 && add & TYPE_FLAGS != flag {
                    return Err(self.src.err("bad inline flags: flags 'a', 'u' and 'L' are incompatible", 0));
                }
                let Some(t) = self.src.get()? else { return Err(self.src.err("missing -, : or )", 0)) };
                c = t;
                if matches!(t, Tok::Ch(')' | '-' | ':')) {
                    break;
                }
                if bit(t).is_none() {
                    let msg = if alpha(t) { "unknown flag" } else { "missing -, : or )" };
                    return Err(self.src.err(msg, t.len()));
                }
            }
        }
        if c == Tok::Ch(')') {
            self.flags |= add;
            return Ok(None);
        }
        if c == Tok::Ch('-') {
            let Some(mut t) = self.src.get()? else { return Err(self.src.err("missing flag", 0)) };
            if bit(t).is_none() {
                let msg = if alpha(t) { "unknown flag" } else { "missing flag" };
                return Err(self.src.err(msg, t.len()));
            }
            loop {
                let flag = bit(t).unwrap_or(0);
                if flag & TYPE_FLAGS != 0 {
                    return Err(self.src.err("bad inline flags: cannot turn off flags 'a', 'u' and 'L'", 0));
                }
                del |= flag;
                let Some(next) = self.src.get()? else { return Err(self.src.err("missing :", 0)) };
                t = next;
                if t == Tok::Ch(':') {
                    break;
                }
                if bit(t).is_none() {
                    let msg = if alpha(t) { "unknown flag" } else { "missing :" };
                    return Err(self.src.err(msg, t.len()));
                }
            }
        }
        if add & del != 0 {
            return Err(self.src.err("bad inline flags: flag turned on and off", 1));
        }
        Ok(Some((add, del)))
    }

    /// `\x`, `\u`, `\U` and `\N`, shared by classes and plain escapes.
    fn code_escape(&mut self, c: char) -> Result<u32, ReError> {
        if c == 'N' {
            if !self.src.eat('{')? {
                return Err(self.src.err("missing {", 0));
            }
            let name = self.src.get_until('}', "character name")?;
            let msg = format!("undefined character name {}", repr(&name));
            return Err(self.src.err(msg, name.chars().count() + 4));
        }
        let want = match c {
            'x' => 2,
            'u' => 4,
            _ => 8,
        };
        let hex = self.src.get_while(want, |c| c.is_ascii_hexdigit())?;
        let len = hex.len() + 2;
        if hex.len() != want {
            return Err(self.src.err(format!("incomplete escape \\{c}{hex}"), len));
        }
        match u32::from_str_radix(&hex, 16) {
            Ok(v) if v <= 0x10ffff => Ok(v),
            _ => Err(self.src.err(format!("bad escape \\{c}{hex}"), len)),
        }
    }

    fn octal(&mut self, digits: String) -> Result<u32, ReError> {
        let v = u32::from_str_radix(&digits, 8).unwrap_or(0);
        if v > 0o377 {
            let msg = format!("octal escape value \\{digits} outside of range 0-0o377");
            return Err(self.src.err(msg, digits.len() + 1));
        }
        Ok(v)
    }

    fn escape(&mut self, c: char) -> Result<Node, ReError> {
        let at = match c {
            'A' => Some(Anchor::StrStart),
            'b' => Some(Anchor::Boundary),
            'B' => Some(Anchor::NotBoundary),
            'Z' => Some(Anchor::StrEnd),
            _ => None,
        };
        if let Some(at) = at {
            return Ok(Node::At(at));
        }
        if let Some(cat) = category(c) {
            return Ok(Node::Set(Box::new(SetAst { cats: cat, ..SetAst::default() })));
        }
        if let Some(v) = simple_escape(c) {
            return Ok(Node::Lit(v));
        }
        match c {
            'x' | 'u' | 'U' | 'N' => Ok(Node::Lit(self.code_escape(c)?)),
            '0' => {
                let mut digits = String::from("0");
                digits.push_str(&self.src.get_while(2, |c| ('0'..='7').contains(&c))?);
                Ok(Node::Lit(self.octal(digits)?))
            }
            '1'..='9' => {
                let mut digits = String::from(c);
                if let Some(Tok::Ch(d @ '0'..='9')) = self.src.next {
                    self.src.advance()?;
                    digits.push(d);
                    let oct = |c: char| ('0'..='7').contains(&c);
                    if oct(c) && oct(d) {
                        if let Some(Tok::Ch(e @ '0'..='7')) = self.src.next {
                            self.src.advance()?;
                            digits.push(e);
                            return Ok(Node::Lit(self.octal(digits)?));
                        }
                    }
                }
                let group: usize = digits.parse().unwrap_or(0);
                if group < self.widths.len() {
                    if !self.closed(group) {
                        return Err(self.src.err("cannot refer to an open group", digits.len() + 1));
                    }
                    self.check_lookbehind_ref(group)?;
                    return Ok(Node::Ref(group));
                }
                Err(self.src.err(format!("invalid group reference {group}"), digits.len()))
            }
            _ if c.is_ascii_alphabetic() => Err(self.src.err(format!("bad escape \\{c}"), 2)),
            _ => Ok(Node::Lit(c as u32)),
        }
    }

    fn class_escape(&mut self, c: char) -> Result<ClassItem, ReError> {
        if c == 'b' {
            return Ok(ClassItem::Lit(8));
        }
        if let Some(v) = simple_escape(c) {
            return Ok(ClassItem::Lit(v));
        }
        if let Some(cat) = category(c) {
            return Ok(ClassItem::Cat(cat));
        }
        match c {
            'x' | 'u' | 'U' | 'N' => Ok(ClassItem::Lit(self.code_escape(c)?)),
            '0'..='7' => {
                let mut digits = String::from(c);
                digits.push_str(&self.src.get_while(2, |c| ('0'..='7').contains(&c))?);
                Ok(ClassItem::Lit(self.octal(digits)?))
            }
            _ if c.is_ascii_alphanumeric() => Err(self.src.err(format!("bad escape \\{c}"), 2)),
            _ => Ok(ClassItem::Lit(c as u32)),
        }
    }

    fn class_item(&mut self, tok: Tok) -> Result<ClassItem, ReError> {
        match tok {
            Tok::Ch(c) => Ok(ClassItem::Lit(c as u32)),
            Tok::Esc(c) => self.class_escape(c),
        }
    }

    fn class(&mut self) -> Result<Node, ReError> {
        let here = self.src.tell() - 1;
        let mut set = SetAst { negate: self.src.eat('^')?, ..SetAst::default() };
        let mut empty = true;
        let unterminated = |src: &Source| src.err("unterminated character set", src.tell().saturating_sub(here));
        let add = |set: &mut SetAst, item: ClassItem| match item {
            ClassItem::Lit(c) => set.lits.push(c),
            ClassItem::Cat(c) => set.cats |= c,
        };
        loop {
            let Some(tok) = self.src.get()? else { return Err(unterminated(&self.src)) };
            if tok == Tok::Ch(']') && !empty {
                break;
            }
            empty = false;
            let first = self.class_item(tok)?;
            if self.src.eat('-')? {
                let Some(that) = self.src.get()? else { return Err(unterminated(&self.src)) };
                if that == Tok::Ch(']') {
                    add(&mut set, first);
                    set.lits.push(u32::from(b'-'));
                    break;
                }
                let second = self.class_item(that)?;
                let bad = || format!("bad character range {}-{}", tok.text(), that.text());
                let back = tok.len() + 1 + that.len();
                match (first, second) {
                    (ClassItem::Lit(a), ClassItem::Lit(b)) if a <= b => set.ranges.push((a, b)),
                    _ => return Err(self.src.err(bad(), back)),
                }
            } else {
                add(&mut set, first);
            }
        }
        Ok(set_node(set))
    }
}

fn parse(pattern: &str, flags: u32) -> Result<(Vec<Node>, Parser), ReError> {
    let src = Source { chars: pattern.chars().collect(), index: 0, next: None };
    let mut p = Parser {
        src,
        flags,
        widths: vec![None],
        names: Vec::new(),
        by_name: HashMap::new(),
        lookbehind: None,
        cond_refs: Vec::new(),
    };
    p.src.advance()?;
    let tree = p.alternation(flags & X != 0, 0)?;
    if p.flags & L != 0 {
        return Err(error("cannot use LOCALE flag with a str pattern", usize::MAX));
    }
    if p.flags & A == 0 {
        p.flags |= U;
    } else if p.flags & U != 0 {
        return Err(error("ASCII and UNICODE flags are incompatible", usize::MAX));
    }
    if p.src.next.is_some() {
        return Err(p.src.err("unbalanced parenthesis", 0));
    }
    if let Some(&(group, pos)) = p.cond_refs.iter().find(|r| r.0 >= p.widths.len()) {
        return Err(error(format!("invalid group reference {group}"), pos));
    }
    Ok((tree, p))
}

// ---------------------------------------------------------------- character sets

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fold {
    None,
    Ascii,
    Unicode,
}

fn fold_char(c: u32, fold: Fold) -> u32 {
    match fold {
        Fold::None => c,
        Fold::Ascii if c < 128 => lower(c),
        Fold::Ascii => c,
        Fold::Unicode => lower(c),
    }
}

fn merge(mut ranges: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    ranges.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
    for (a, b) in ranges {
        match out.last_mut() {
            Some(last) if a <= last.1.saturating_add(1) => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

struct CharSet {
    /// Final answer for each ASCII char.
    ascii: u128,
    /// Sorted; already case-folded.
    lits: Vec<u32>,
    /// Sorted and merged, as written.
    ranges: Vec<(u32, u32)>,
    /// The ranges that reach past the BMP (CPython treats their case differently).
    astral: Vec<(u32, u32)>,
    cats: u8,
    negate: bool,
    fold: Fold,
    ascii_cats: bool,
}

impl CharSet {
    fn finish(mut self) -> CharSet {
        self.lits.sort_unstable();
        self.lits.dedup();
        let mut bits = 0u128;
        for c in 0..128u32 {
            if self.general(c) {
                bits |= 1 << c;
            }
        }
        self.ascii = bits;
        self
    }

    fn literal(c: u32, negate: bool, fold: Fold) -> CharSet {
        let lo = fold_char(c, fold);
        let mut lits = vec![lo];
        if fold == Fold::Unicode {
            lits.extend_from_slice(extra_cases(lo));
        }
        CharSet { ascii: 0, lits, ranges: Vec::new(), astral: Vec::new(), cats: 0, negate, fold, ascii_cats: false }.finish()
    }

    fn new(ast: &SetAst, flags: u32) -> CharSet {
        let ascii_cats = flags & A != 0;
        let fold = match (flags & I != 0, ascii_cats) {
            (false, _) => Fold::None,
            (true, true) => Fold::Ascii,
            (true, false) => Fold::Unicode,
        };
        let mut lits = Vec::with_capacity(ast.lits.len());
        for &c in &ast.lits {
            let lo = fold_char(c, fold);
            lits.push(lo);
            if fold == Fold::Unicode {
                lits.extend_from_slice(extra_cases(lo));
            }
        }
        let ranges = merge(ast.ranges.clone());
        let astral = merge(ast.ranges.iter().copied().filter(|r| r.1 > 0xffff).collect());
        CharSet { ascii: 0, lits, ranges, astral, cats: ast.cats, negate: ast.negate, fold, ascii_cats }.finish()
    }

    #[inline]
    fn contains(&self, c: u32) -> bool {
        if c < 128 {
            (self.ascii >> c) & 1 != 0
        } else {
            self.general(c)
        }
    }

    fn general(&self, c: u32) -> bool {
        self.member(fold_char(c, self.fold)) != self.negate
    }

    fn member(&self, c: u32) -> bool {
        if self.lits.binary_search(&c).is_ok() {
            return true;
        }
        if !self.ranges.is_empty() {
            let has = |x: u32| in_table(&self.ranges, x);
            let found = match self.fold {
                Fold::None => has(c),
                Fold::Ascii => has(c) || (c < 128 && has(upper(c))),
                Fold::Unicode => c <= 0xffff && std::iter::once(c).chain(extra_cases(c).iter().copied()).any(|m| self.range_has_case_of(m)),
            };
            if found || (self.fold == Fold::Unicode && !self.astral.is_empty() && (in_table(&self.astral, c) || in_table(&self.astral, upper(c)))) {
                return true;
            }
        }
        if self.cats == 0 {
            return false;
        }
        let a = self.ascii_cats;
        let is = |bit: u8| self.cats & bit != 0;
        (is(CAT_D) && is_digit(c, a))
            || (is(CAT_NOT_D) && !is_digit(c, a))
            || (is(CAT_S) && is_space(c, a))
            || (is(CAT_NOT_S) && !is_space(c, a))
            || (is(CAT_W) && is_word(c, a))
            || (is(CAT_NOT_W) && !is_word(c, a))
    }

    /// Does any range hold a char whose lowercase is `m`?
    fn range_has_case_of(&self, m: u32) -> bool {
        let has = |x: u32| in_table(&self.ranges, x);
        if lower(m) == m && has(m) {
            return true;
        }
        let u = upper(m);
        if u != m && lower(u) == m && has(u) {
            return true;
        }
        let i = LOWER_PREIMAGE.partition_point(|p| p.0 < m);
        LOWER_PREIMAGE.iter().skip(i).take_while(|p| p.0 == m).any(|p| has(p.1))
    }
}

// ---------------------------------------------------------------- program

#[derive(Clone, Copy)]
enum Unit {
    Lit(u32),
    NotLit(u32),
    Any,
    AnyAll,
    Set(u32),
}

const NO_FOLLOW: u32 = u32::MAX;

#[derive(Clone, Copy)]
enum Inst {
    Lit(u32),
    Str(u32),
    One(Unit),
    Bol,
    BolM,
    Eol,
    EolM,
    Eos,
    Boundary { ascii: bool, negate: bool },
    Jmp(usize),
    /// Continue; on failure resume at the target.
    Split(usize),
    Save(usize),
    Ref { group: usize, fold: Fold },
    Cond { group: usize, no: usize },
    /// Single-char loop. `follow` is the literal char that must come next, if known.
    Repeat1 { unit: Unit, min: u32, max: u32, kind: Kind, follow: u32 },
    RepeatEnter { rep: usize, until: usize },
    Until { rep: usize, min: u32, max: u32, body: usize, lazy: bool },
    PossEnter { rep: usize },
    PossLoop { rep: usize, min: u32, max: u32, next: usize },
    Atomic { next: usize },
    Look { behind: Option<u32>, negate: bool, next: usize },
    SubEnd,
    Fail,
    Match,
}

struct Program {
    insts: Vec<Inst>,
    sets: Vec<CharSet>,
    lits: Vec<String>,
    reps: usize,
    anchored: bool,
    /// No match is shorter than this many chars.
    min_width: u64,
    /// Literal every match starts with.
    prefix: String,
    /// Bytes a match can start with.
    first: Option<Box<[bool; 256]>>,
    /// Literal every match contains.
    required: String,
    /// Leading unbounded single-char loop: lets a search skip start positions.
    lead: Option<Unit>,
}

const SCOPED_TYPE: u32 = A | L | U;

fn combine(mut flags: u32, add: u32, del: u32) -> u32 {
    if add & SCOPED_TYPE != 0 {
        flags &= !SCOPED_TYPE;
    }
    (flags | add) & !del
}

/// Is the literal matched exactly, ignoring case flags?
fn exact(c: u32, flags: u32) -> bool {
    if flags & I == 0 {
        true
    } else if flags & A != 0 {
        !(c < 128 && (c as u8).is_ascii_alphabetic())
    } else {
        !iscased(c)
    }
}

fn is_single(node: &Node) -> bool {
    match node {
        Node::Lit(_) | Node::NotLit(_) | Node::Any | Node::Set(_) => true,
        Node::Group { idx: None, body, .. } => body.len() == 1 && body.first().is_some_and(is_single),
        _ => false,
    }
}

struct Compiler<'a> {
    insts: Vec<Inst>,
    sets: Vec<CharSet>,
    lits: Vec<String>,
    reps: usize,
    widths: &'a [Option<(u64, u64)>],
}

impl Compiler<'_> {
    fn emit(&mut self, inst: Inst) -> usize {
        self.insts.push(inst);
        self.insts.len() - 1
    }

    fn here(&self) -> usize {
        self.insts.len()
    }

    fn patch(&mut self, at: usize, to: usize) {
        match self.insts.get_mut(at) {
            Some(Inst::Jmp(t) | Inst::Split(t)) => *t = to,
            Some(Inst::Cond { no, .. }) => *no = to,
            Some(Inst::RepeatEnter { until, .. }) => *until = to,
            Some(Inst::PossLoop { next, .. } | Inst::Atomic { next } | Inst::Look { next, .. }) => *next = to,
            _ => {}
        }
    }

    fn set(&mut self, set: CharSet) -> Unit {
        self.sets.push(set);
        Unit::Set((self.sets.len() - 1) as u32)
    }

    fn literal(&mut self, c: u32, negate: bool, flags: u32) -> Unit {
        if exact(c, flags) {
            return if negate { Unit::NotLit(c) } else { Unit::Lit(c) };
        }
        let fold = if flags & A != 0 { Fold::Ascii } else { Fold::Unicode };
        self.set(CharSet::literal(c, negate, fold))
    }

    fn unit(&mut self, node: &Node, flags: u32) -> Unit {
        match node {
            Node::Lit(c) => self.literal(*c, false, flags),
            Node::NotLit(c) => self.literal(*c, true, flags),
            Node::Any if flags & S != 0 => Unit::AnyAll,
            Node::Set(ast) => {
                let set = CharSet::new(ast, flags);
                self.set(set)
            }
            Node::Group { add, del, body, .. } => match body.first() {
                Some(inner) => self.unit(inner, combine(flags, *add, *del)),
                None => Unit::Any,
            },
            _ => Unit::Any,
        }
    }

    fn flush(&mut self, run: &mut String) {
        let mut chars = run.chars();
        match (chars.next(), chars.next()) {
            (None, _) => {}
            (Some(c), None) => {
                self.emit(Inst::Lit(c as u32));
            }
            _ => {
                self.lits.push(run.clone());
                self.emit(Inst::Str((self.lits.len() - 1) as u32));
            }
        }
        run.clear();
    }

    fn seq(&mut self, nodes: &[Node], flags: u32) -> Result<(), ReError> {
        let mut run = String::new();
        for node in nodes {
            if let Node::Lit(c) = node {
                if let (true, Some(ch)) = (exact(*c, flags), char::from_u32(*c)) {
                    run.push(ch);
                    continue;
                }
            }
            self.flush(&mut run);
            self.node(node, flags)?;
        }
        self.flush(&mut run);
        Ok(())
    }

    fn node(&mut self, node: &Node, flags: u32) -> Result<(), ReError> {
        match node {
            Node::Lit(_) | Node::NotLit(_) | Node::Any | Node::Set(_) => {
                let unit = self.unit(node, flags);
                self.emit(Inst::One(unit));
            }
            Node::At(at) => {
                let multi = flags & M != 0;
                let ascii = flags & A != 0;
                self.emit(match at {
                    Anchor::Start if multi => Inst::BolM,
                    Anchor::Start | Anchor::StrStart => Inst::Bol,
                    Anchor::End if multi => Inst::EolM,
                    Anchor::End => Inst::Eol,
                    Anchor::StrEnd => Inst::Eos,
                    Anchor::Boundary => Inst::Boundary { ascii, negate: false },
                    Anchor::NotBoundary => Inst::Boundary { ascii, negate: true },
                });
            }
            Node::Branch(alts) => {
                let mut jumps = Vec::new();
                for (i, alt) in alts.iter().enumerate() {
                    if i + 1 < alts.len() {
                        let split = self.emit(Inst::Split(0));
                        self.seq(alt, flags)?;
                        jumps.push(self.emit(Inst::Jmp(0)));
                        let next = self.here();
                        self.patch(split, next);
                    } else {
                        self.seq(alt, flags)?;
                    }
                }
                let end = self.here();
                for j in jumps {
                    self.patch(j, end);
                }
            }
            Node::Group { idx, add, del, body } => {
                let inner = combine(flags, *add, *del);
                if let Some(g) = idx {
                    self.emit(Inst::Save(2 * g));
                    self.seq(body, inner)?;
                    self.emit(Inst::Save(2 * g + 1));
                } else {
                    self.seq(body, inner)?;
                }
            }
            Node::Atomic(body) => {
                let at = self.emit(Inst::Atomic { next: 0 });
                self.seq(body, flags)?;
                self.emit(Inst::SubEnd);
                let next = self.here();
                self.patch(at, next);
            }
            Node::Repeat { min, max, kind, body } => {
                let (min, max, kind) = (*min, *max, *kind);
                match body.first() {
                    Some(item) if body.len() == 1 && is_single(item) => {
                        let unit = self.unit(item, flags);
                        self.emit(Inst::Repeat1 { unit, min, max, kind, follow: NO_FOLLOW });
                    }
                    _ => {
                        let rep = self.reps;
                        self.reps += 1;
                        if kind == Kind::Possessive {
                            self.emit(Inst::PossEnter { rep });
                            let top = self.emit(Inst::PossLoop { rep, min, max, next: 0 });
                            self.seq(body, flags)?;
                            self.emit(Inst::SubEnd);
                            let next = self.here();
                            self.patch(top, next);
                        } else {
                            let enter = self.emit(Inst::RepeatEnter { rep, until: 0 });
                            let start = self.here();
                            self.seq(body, flags)?;
                            let until = self.emit(Inst::Until { rep, min, max, body: start, lazy: kind == Kind::Lazy });
                            self.patch(enter, until);
                        }
                    }
                }
            }
            Node::Look { behind, negate, body } => {
                let mut back = None;
                if *behind {
                    let (lo, hi) = width(body, self.widths);
                    if lo > u64::from(u32::MAX) {
                        return Err(error("looks too much behind", usize::MAX));
                    }
                    if lo != hi {
                        return Err(error("look-behind requires fixed-width pattern", usize::MAX));
                    }
                    back = Some(lo as u32);
                }
                let at = self.emit(Inst::Look { behind: back, negate: *negate, next: 0 });
                self.seq(body, flags)?;
                self.emit(Inst::SubEnd);
                let next = self.here();
                self.patch(at, next);
            }
            Node::Fail => {
                self.emit(Inst::Fail);
            }
            Node::Ref(group) => {
                let fold = match (flags & I != 0, flags & A != 0) {
                    (false, _) => Fold::None,
                    (true, true) => Fold::Ascii,
                    (true, false) => Fold::Unicode,
                };
                self.emit(Inst::Ref { group: *group, fold });
            }
            Node::Cond { group, yes, no } => {
                let cond = self.emit(Inst::Cond { group: *group, no: 0 });
                self.seq(yes, flags)?;
                if let Some(no) = no {
                    let jump = self.emit(Inst::Jmp(0));
                    let at = self.here();
                    self.patch(cond, at);
                    self.seq(no, flags)?;
                    let end = self.here();
                    self.patch(jump, end);
                } else {
                    let end = self.here();
                    self.patch(cond, end);
                }
            }
        }
        Ok(())
    }

    /// Records the literal that follows each single-char loop.
    fn link_follow(&mut self) {
        for i in 0..self.insts.len() {
            if !matches!(self.insts.get(i), Some(Inst::Repeat1 { .. })) {
                continue;
            }
            let mut j = i + 1;
            while matches!(self.insts.get(j), Some(Inst::Save(_))) {
                j += 1;
            }
            let found = match self.insts.get(j) {
                Some(Inst::Lit(c)) => *c,
                Some(Inst::Str(s)) => self.lits.get(*s as usize).and_then(|s| s.chars().next()).map_or(NO_FOLLOW, |c| c as u32),
                _ => NO_FOLLOW,
            };
            if let Some(Inst::Repeat1 { follow, .. }) = self.insts.get_mut(i) {
                *follow = found;
            }
        }
    }

    // ------------------------------------------------------------ search hints

    fn add_first(&mut self, node: &Node, flags: u32, table: &mut [bool; 256]) {
        let unit = self.unit(node, flags);
        let mut ascii = |test: &dyn Fn(u32) -> bool| {
            for c in 0..128u32 {
                if test(c) {
                    if let Some(slot) = table.get_mut(c as usize) {
                        *slot = true;
                    }
                }
            }
        };
        let leads = match unit {
            Unit::Lit(c) => {
                if let Some(ch) = char::from_u32(c) {
                    let mut buf = [0; 4];
                    let b = ch.encode_utf8(&mut buf).as_bytes().first().copied().unwrap_or(0);
                    if let Some(slot) = table.get_mut(usize::from(b)) {
                        *slot = true;
                    }
                }
                false
            }
            Unit::NotLit(x) => {
                ascii(&|c| c != x);
                true
            }
            Unit::Any => {
                ascii(&|c| c != 10);
                true
            }
            Unit::AnyAll => {
                ascii(&|_| true);
                true
            }
            Unit::Set(i) => match self.sets.get(i as usize) {
                Some(set) => {
                    ascii(&|c| set.contains(c));
                    set.negate
                        || set.cats != 0
                        || set.fold == Fold::Unicode
                        || set.lits.iter().any(|&c| c >= 128)
                        || set.ranges.iter().any(|r| r.1 >= 128)
                }
                None => true,
            },
        };
        if leads {
            for slot in table.iter_mut().skip(0xc0) {
                *slot = true;
            }
        }
        // The set built here is only needed for this analysis.
        if matches!(unit, Unit::Set(_)) {
            self.sets.pop();
        }
    }

    /// Collects the possible first bytes. `Some(nullable)`, or `None` when unknown.
    fn first_bytes(&mut self, nodes: &[Node], flags: u32, table: &mut [bool; 256]) -> Option<bool> {
        for node in nodes {
            let nullable = match node {
                Node::Lit(_) | Node::NotLit(_) | Node::Any | Node::Set(_) => {
                    self.add_first(node, flags, table);
                    false
                }
                Node::At(_) | Node::Look { .. } => true,
                Node::Fail => false,
                Node::Group { add, del, body, .. } => self.first_bytes(body, combine(flags, *add, *del), table)?,
                Node::Atomic(body) => self.first_bytes(body, flags, table)?,
                Node::Branch(alts) => {
                    let mut any = false;
                    for alt in alts {
                        any |= self.first_bytes(alt, flags, table)?;
                    }
                    any
                }
                Node::Repeat { min, max, body, .. } => *max == 0 || self.first_bytes(body, flags, table)? || *min == 0,
                Node::Cond { yes, no, .. } => {
                    let a = self.first_bytes(yes, flags, table)?;
                    let b = match no {
                        Some(no) => self.first_bytes(no, flags, table)?,
                        None => true,
                    };
                    a || b
                }
                Node::Ref(_) => return None,
            };
            if !nullable {
                return Some(false);
            }
        }
        Some(true)
    }
}

/// Appends the literal all matches start with; true if `nodes` was wholly literal.
fn literal_prefix(nodes: &[Node], flags: u32, out: &mut String) -> bool {
    for node in nodes {
        match node {
            Node::Lit(c) => match char::from_u32(*c) {
                Some(ch) if exact(*c, flags) => out.push(ch),
                _ => return false,
            },
            Node::At(_) | Node::Look { .. } => {}
            Node::Group { add, del, body, .. } => {
                if !literal_prefix(body, combine(flags, *add, *del), out) {
                    return false;
                }
            }
            Node::Atomic(body) => {
                if !literal_prefix(body, flags, out) {
                    return false;
                }
            }
            Node::Repeat { min, body, .. } => {
                if *min > 0 {
                    literal_prefix(body, flags, out);
                }
                return false;
            }
            _ => return false,
        }
    }
    true
}

/// Collects the longest run of literal chars every match consumes into `best`; `run` is still open.
fn required_literal(nodes: &[Node], flags: u32, run: &mut String, best: &mut String) {
    let keep = |run: &mut String, best: &mut String| {
        if run.len() > best.len() {
            best.clone_from(run);
        }
        run.clear();
    };
    for node in nodes {
        match node {
            Node::Lit(c) => match char::from_u32(*c) {
                Some(ch) if exact(*c, flags) => run.push(ch),
                _ => keep(run, best),
            },
            Node::At(_) | Node::Look { .. } => {}
            Node::Group { add, del, body, .. } => required_literal(body, combine(flags, *add, *del), run, best),
            Node::Atomic(body) => required_literal(body, flags, run, best),
            Node::Repeat { min, body, .. } => {
                keep(run, best);
                if *min > 0 {
                    required_literal(body, flags, run, best);
                    keep(run, best);
                }
            }
            _ => keep(run, best),
        }
    }
}

fn starts_anchored(nodes: &[Node], flags: u32) -> bool {
    match nodes.first() {
        Some(Node::At(Anchor::Start)) => flags & M == 0,
        Some(Node::At(Anchor::StrStart)) => true,
        Some(Node::Group { add, del, body, .. }) => starts_anchored(body, combine(flags, *add, *del)),
        Some(Node::Atomic(body)) => starts_anchored(body, flags),
        _ => false,
    }
}

impl Regex {
    pub fn new(pattern: &str, flags: u32) -> Result<Regex, ReError> {
        let (tree, parser) = parse(pattern, flags)?;
        let flags = parser.flags;
        let mut c = Compiler { insts: Vec::new(), sets: Vec::new(), lits: Vec::new(), reps: 0, widths: &parser.widths };
        c.seq(&tree, flags)?;
        c.emit(Inst::Match);
        c.link_follow();

        let anchored = starts_anchored(&tree, flags);
        let mut prefix = String::new();
        literal_prefix(&tree, flags, &mut prefix);
        let mut required = String::new();
        let mut run = String::new();
        required_literal(&tree, flags, &mut run, &mut required);
        if run.len() > required.len() {
            required = run;
        }
        if prefix.contains(required.as_str()) {
            required.clear();
        }
        let mut table = Box::new([false; 256]);
        let first = match c.first_bytes(&tree, flags, &mut table) {
            Some(false) => Some(table),
            _ => None,
        };
        let head = c.insts.iter().find(|i| !matches!(i, Inst::Save(_)));
        let lead = match head {
            Some(&Inst::Repeat1 { unit, max: INF, .. }) if !c.insts.iter().any(|i| matches!(i, Inst::Ref { .. })) => Some(unit),
            _ => None,
        };
        let min_width = width(&tree, &parser.widths).0;
        let prog = Program { insts: c.insts, sets: c.sets, lits: c.lits, reps: c.reps, anchored, min_width, prefix, first, required, lead };
        Ok(Regex { flags, bytes: false, groups: parser.widths.len() - 1, names: parser.names, prog })
    }
}

// ---------------------------------------------------------------- matcher

#[derive(Clone, Copy)]
enum Frame {
    /// Resume here.
    Alt { pc: u32, pos: usize },
    /// Undo a capture mark and `lastindex`.
    Slot { slot: u32, last_index: u32, old: usize },
    Rep { rep: u32, count: u32, last: usize },
    /// Greedy single-char loop now at `pos`; give back one char, not below `min`.
    Greedy1 { pc: u32, min: usize, pos: usize },
    /// Lazy single-char loop: take one more char.
    Lazy1 { pc: u32, count: u32, pos: usize },
    /// The extra greedy iteration failed: restore the loop state, continue after the loop.
    MaxUntil { pc: u32, count: u32, pos: usize, last: usize },
    /// The tail after a lazy loop failed: try one more iteration.
    MinUntil { pc: u32, pos: usize },
    /// Start of an atomic group, look-around or possessive iteration.
    Barrier { pc: u32, pos: usize },
}

impl Frame {
    fn is_undo(&self) -> bool {
        matches!(self, Frame::Slot { .. } | Frame::Rep { .. })
    }
}

struct Vm<'a, E> {
    prog: &'a Program,
    hay: &'a str,
    stack: Vec<Frame>,
    slots: Vec<usize>,
    reps: Vec<(u32, usize)>,
    last_index: usize,
    steps: u64,
    overflow: bool,
    budget: &'a mut dyn FnMut(u64) -> Result<(), E>,
}

impl<E> Vm<'_, E> {
    #[inline]
    fn char_at(&self, pos: usize) -> Option<(u32, usize)> {
        let b = *self.hay.as_bytes().get(pos)?;
        if b < 128 {
            return Some((u32::from(b), 1));
        }
        self.hay.get(pos..).and_then(|s| s.chars().next()).map(|c| (c as u32, c.len_utf8()))
    }

    fn prev(&self, pos: usize) -> usize {
        let b = self.hay.as_bytes();
        let mut i = pos.saturating_sub(1);
        while i > 0 && b.get(i).is_some_and(|&x| x & 0xc0 == 0x80) {
            i -= 1;
        }
        i
    }

    /// Length of the char at `pos` if the unit matches it.
    #[inline]
    fn unit_len(&self, unit: Unit, pos: usize) -> Option<usize> {
        let (c, len) = self.char_at(pos)?;
        let hit = match unit {
            Unit::Lit(x) => c == x,
            Unit::NotLit(x) => c != x,
            Unit::Any => c != 10,
            Unit::AnyAll => true,
            Unit::Set(i) => self.prog.sets.get(i as usize).is_some_and(|s| s.contains(c)),
        };
        hit.then_some(len)
    }

    /// End of the run of at most `max` chars matching `unit` from `pos`.
    fn scan(&self, unit: Unit, pos: usize, max: u32) -> usize {
        let bytes = self.hay.as_bytes();
        let rest = bytes.get(pos..).unwrap_or(&[]);
        if max == INF {
            let stop = |byte: u8| rest.iter().position(|&b| b == byte).map_or(bytes.len(), |i| pos + i);
            match unit {
                Unit::AnyAll => return bytes.len(),
                Unit::Any => return stop(b'\n'),
                Unit::NotLit(c) if c < 128 => return stop(c as u8),
                Unit::Set(i) => {
                    let Some(set) = self.prog.sets.get(i as usize) else { return pos };
                    let mut p = pos;
                    while let Some(&b) = bytes.get(p) {
                        if b < 128 {
                            if (set.ascii >> b) & 1 == 0 {
                                break;
                            }
                            p += 1;
                        } else {
                            match self.char_at(p) {
                                Some((c, len)) if set.contains(c) => p += len,
                                _ => break,
                            }
                        }
                    }
                    return p;
                }
                _ => {}
            }
        }
        let mut p = pos;
        for _ in 0..max {
            match self.unit_len(unit, p) {
                Some(len) => p += len,
                None => break,
            }
        }
        p
    }

    fn tick(&mut self) -> Result<(), E> {
        let n = std::mem::take(&mut self.steps);
        (self.budget)(n)?;
        if self.stack.len() > MAX_STACK {
            self.overflow = true;
            (self.budget)(u64::MAX)?;
        }
        Ok(())
    }

    fn word_boundary(&self, pos: usize, ascii: bool) -> bool {
        let before = pos > 0 && self.char_at(self.prev(pos)).is_some_and(|(c, _)| is_word(c, ascii));
        let after = self.char_at(pos).is_some_and(|(c, _)| is_word(c, ascii));
        before != after
    }

    fn group_span(&self, group: usize) -> Option<(usize, usize)> {
        let s = *self.slots.get(2 * group)?;
        let e = *self.slots.get(2 * group + 1)?;
        (s != UNSET && e != UNSET && e >= s).then_some((s, e))
    }

    fn backref(&mut self, group: usize, fold: Fold, pos: usize) -> Option<usize> {
        let (s, e) = self.group_span(group)?;
        let bytes = self.hay.as_bytes();
        self.steps += (e - s) as u64 / 8;
        if fold == Fold::None {
            let end = pos.checked_add(e - s)?;
            return (bytes.get(pos..end)? == bytes.get(s..e)?).then_some(end);
        }
        let mut p = pos;
        for want in self.hay.get(s..e)?.chars() {
            let (c, len) = self.char_at(p)?;
            if fold_char(c, fold) != fold_char(want as u32, fold) {
                return None;
            }
            p += len;
        }
        Some(p)
    }

    fn set_slot(&mut self, slot: usize, pos: usize) {
        let undo = !self.stack.is_empty();
        if let Some(value) = self.slots.get_mut(slot) {
            if undo {
                self.stack.push(Frame::Slot { slot: slot as u32, last_index: self.last_index as u32, old: *value });
            }
            *value = pos;
        }
        if slot & 1 == 1 {
            self.last_index = slot / 2;
        }
    }

    fn set_rep(&mut self, rep: usize, count: u32, last: usize) {
        if let Some(state) = self.reps.get_mut(rep) {
            self.stack.push(Frame::Rep { rep: rep as u32, count: state.0, last: state.1 });
            *state = (count, last);
        }
    }

    fn rep(&self, rep: usize) -> (u32, usize) {
        self.reps.get(rep).copied().unwrap_or((0, UNSET))
    }

    fn undo(&mut self, frame: Frame) {
        match frame {
            Frame::Slot { slot, last_index, old } => {
                if let Some(v) = self.slots.get_mut(slot as usize) {
                    *v = old;
                }
                self.last_index = last_index as usize;
            }
            Frame::Rep { rep, count, last } => {
                if let Some(v) = self.reps.get_mut(rep as usize) {
                    *v = (count, last);
                }
            }
            _ => {}
        }
    }

    /// Drops the choice points above the barrier at `at`, keeping the undo records.
    /// (Loop state held by dropped `MaxUntil` frames belongs to loops wholly inside, so it is dead.)
    fn cut(&mut self, at: usize) {
        let mut w = at;
        for r in at + 1..self.stack.len() {
            if let Some(&frame) = self.stack.get(r) {
                if frame.is_undo() {
                    if let Some(slot) = self.stack.get_mut(w) {
                        *slot = frame;
                    }
                    w += 1;
                }
            }
        }
        self.stack.truncate(w);
    }

    /// Undoes everything down to and including the barrier at `at`.
    fn unwind(&mut self, at: usize) {
        while self.stack.len() > at {
            if let Some(frame) = self.stack.pop() {
                self.undo(frame);
            }
        }
    }

    /// Position of the last (`pos` excluded) occurrence of the follow char at or above `min`.
    fn last_follow(&self, follow: u32, min: usize, pos: usize) -> Option<usize> {
        if follow < 128 {
            let hay = self.hay.as_bytes().get(min..pos)?;
            return hay.iter().rposition(|&b| u32::from(b) == follow).map(|i| min + i);
        }
        let c = char::from_u32(follow)?;
        self.hay.get(min..pos)?.rfind(c).map(|i| min + i)
    }

    /// Pops until a choice point can resume.
    fn backtrack(&mut self) -> Option<(usize, usize)> {
        let prog = self.prog;
        while let Some(frame) = self.stack.pop() {
            match frame {
                Frame::Alt { pc, pos } => return Some((pc as usize, pos)),
                Frame::Slot { .. } | Frame::Rep { .. } => self.undo(frame),
                Frame::Greedy1 { pc, min, pos } => {
                    let follow = match (pc as usize).checked_sub(1).and_then(|i| prog.insts.get(i)) {
                        Some(Inst::Repeat1 { follow, .. }) => *follow,
                        _ => NO_FOLLOW,
                    };
                    let next = if follow == NO_FOLLOW {
                        self.prev(pos)
                    } else {
                        match self.last_follow(follow, min, pos) {
                            Some(p) => p,
                            None => continue,
                        }
                    };
                    self.steps += 1 + (pos - next) as u64 / 16;
                    if next > min {
                        self.stack.push(Frame::Greedy1 { pc, min, pos: next });
                    }
                    return Some((pc as usize, next));
                }
                Frame::Lazy1 { pc, count, pos } => {
                    let Some(&Inst::Repeat1 { unit, max, follow, .. }) = prog.insts.get(pc as usize) else { continue };
                    let Some(len) = self.unit_len(unit, pos) else { continue };
                    let (mut p, mut n) = (pos + len, count.saturating_add(1));
                    if follow != NO_FOLLOW {
                        // Skip positions where the next literal cannot match.
                        while n < max && self.char_at(p).is_some_and(|(c, _)| c != follow) {
                            match self.unit_len(unit, p) {
                                Some(len) => p += len,
                                None => break,
                            }
                            n = n.saturating_add(1);
                        }
                    }
                    self.steps += 1 + (p - pos) as u64 / 4;
                    if n < max {
                        self.stack.push(Frame::Lazy1 { pc, count: n, pos: p });
                    }
                    return Some((pc as usize + 1, p));
                }
                Frame::MaxUntil { pc, count, pos, last } => {
                    if let Some(&Inst::Until { rep, .. }) = prog.insts.get(pc as usize) {
                        self.undo(Frame::Rep { rep: rep as u32, count, last });
                    }
                    return Some((pc as usize + 1, pos));
                }
                Frame::MinUntil { pc, pos } => {
                    let Some(&Inst::Until { rep, max, body, .. }) = prog.insts.get(pc as usize) else { continue };
                    let (count, last) = self.rep(rep);
                    if (max != INF && count >= max) || pos == last {
                        continue;
                    }
                    self.set_rep(rep, count.saturating_add(1), pos);
                    return Some((body, pos));
                }
                Frame::Barrier { pc, pos } => match prog.insts.get(pc as usize) {
                    Some(&Inst::Look { negate: true, next, .. }) => return Some((next, pos)),
                    Some(&Inst::PossLoop { rep, min, next, .. }) if self.rep(rep).0 >= min => return Some((next, pos)),
                    _ => {}
                },
            }
        }
        None
    }

    /// Tries to match at `start`; returns the end of the match.
    fn run(&mut self, start: usize, full: bool, must_advance: bool) -> Result<Option<usize>, E> {
        let prog = self.prog;
        self.slots.fill(UNSET);
        self.steps += self.slots.len() as u64 / 16;
        self.stack.clear();
        self.last_index = 0;
        let len = self.hay.len();
        let (mut pc, mut pos) = (0, start);
        'run: loop {
            self.steps += 1;
            if self.steps >= BUDGET_STEP {
                self.tick()?;
            }
            if self.overflow {
                return Ok(None);
            }
            let Some(&inst) = prog.insts.get(pc) else { return Ok(None) };
            // `break 'step` means the instruction failed.
            'step: {
                match inst {
                    Inst::Lit(c) => match self.char_at(pos) {
                        Some((d, n)) if d == c => pos += n,
                        _ => break 'step,
                    },
                    Inst::Str(i) => {
                        let Some(s) = prog.lits.get(i as usize) else { break 'step };
                        if !self.hay.as_bytes().get(pos..).is_some_and(|h| h.starts_with(s.as_bytes())) {
                            break 'step;
                        }
                        pos += s.len();
                        self.steps += s.len() as u64 / 16;
                    }
                    Inst::One(unit) => match self.unit_len(unit, pos) {
                        Some(n) => pos += n,
                        None => break 'step,
                    },
                    Inst::Bol => {
                        if pos != 0 {
                            break 'step;
                        }
                    }
                    Inst::BolM => {
                        if pos != 0 && self.hay.as_bytes().get(pos - 1) != Some(&b'\n') {
                            break 'step;
                        }
                    }
                    Inst::Eol => {
                        if pos != len && !(pos + 1 == len && self.hay.as_bytes().get(pos) == Some(&b'\n')) {
                            break 'step;
                        }
                    }
                    Inst::EolM => {
                        if pos != len && self.hay.as_bytes().get(pos) != Some(&b'\n') {
                            break 'step;
                        }
                    }
                    Inst::Eos => {
                        if pos != len {
                            break 'step;
                        }
                    }
                    Inst::Boundary { ascii, negate } => {
                        // Neither \b nor \B matches in an empty string.
                        if len == 0 || self.word_boundary(pos, ascii) == negate {
                            break 'step;
                        }
                    }
                    Inst::Jmp(to) => {
                        pc = to;
                        continue 'run;
                    }
                    Inst::Split(alt) => self.stack.push(Frame::Alt { pc: alt as u32, pos }),
                    Inst::Save(slot) => self.set_slot(slot, pos),
                    Inst::Ref { group, fold } => match self.backref(group, fold, pos) {
                        Some(p) => pos = p,
                        None => break 'step,
                    },
                    Inst::Cond { group, no } => {
                        if self.group_span(group).is_none() {
                            pc = no;
                            continue 'run;
                        }
                    }
                    Inst::Repeat1 { unit, min, max, kind, follow } => {
                        let from = pos;
                        let mut p = pos;
                        for _ in 0..min {
                            match self.unit_len(unit, p) {
                                Some(n) => p += n,
                                None => {
                                    self.steps += (p - from) as u64 / 4;
                                    break 'step;
                                }
                            }
                        }
                        let extra = if max == INF { INF } else { max - min };
                        match kind {
                            Kind::Possessive => pos = self.scan(unit, p, extra),
                            Kind::Greedy => {
                                let mut q = self.scan(unit, p, extra);
                                self.steps += (q - from) as u64 / 4;
                                if follow != NO_FOLLOW && self.char_at(q).is_none_or(|(c, _)| c != follow) {
                                    match self.last_follow(follow, p, q) {
                                        Some(found) => q = found,
                                        None => break 'step,
                                    }
                                }
                                if q > p {
                                    self.stack.push(Frame::Greedy1 { pc: pc as u32 + 1, min: p, pos: q });
                                }
                                pos = q;
                            }
                            Kind::Lazy => {
                                pos = p;
                                self.steps += (p - from) as u64 / 4;
                                if max > min {
                                    self.stack.push(Frame::Lazy1 { pc: pc as u32, count: min, pos: p });
                                }
                                if follow != NO_FOLLOW && self.char_at(p).is_none_or(|(c, _)| c != follow) {
                                    break 'step;
                                }
                            }
                        }
                        if kind == Kind::Possessive {
                            self.steps += (pos - from) as u64 / 4;
                        }
                    }
                    Inst::RepeatEnter { rep, until } => {
                        self.set_rep(rep, 0, UNSET);
                        pc = until;
                        continue 'run;
                    }
                    Inst::Until { rep, min, max, body, lazy } => {
                        let (count, last) = self.rep(rep);
                        if count < min {
                            self.set_rep(rep, count.saturating_add(1), last);
                            pc = body;
                            continue 'run;
                        }
                        if lazy {
                            self.stack.push(Frame::MinUntil { pc: pc as u32, pos });
                        } else if (max == INF || count < max) && pos != last {
                            self.stack.push(Frame::MaxUntil { pc: pc as u32, count, pos, last });
                            if let Some(state) = self.reps.get_mut(rep) {
                                *state = (count.saturating_add(1), pos);
                            }
                            pc = body;
                            continue 'run;
                        }
                    }
                    Inst::PossEnter { rep } => self.set_rep(rep, 0, UNSET),
                    Inst::PossLoop { rep, min, max, next } => {
                        let (count, last) = self.rep(rep);
                        // Stop at the maximum, or after an extra iteration that consumed nothing.
                        if (max != INF && count >= max) || (count > min && pos == last) {
                            pc = next;
                            continue 'run;
                        }
                        self.stack.push(Frame::Barrier { pc: pc as u32, pos });
                        self.set_rep(rep, count, pos);
                    }
                    Inst::Atomic { .. } => self.stack.push(Frame::Barrier { pc: pc as u32, pos }),
                    Inst::Look { behind, negate, next } => {
                        let mut p = pos;
                        let mut short = behind.unwrap_or(0) as usize > pos;
                        for _ in 0..if short { 0 } else { behind.unwrap_or(0) } {
                            if p == 0 {
                                short = true;
                                break;
                            }
                            p = self.prev(p);
                        }
                        self.steps += (pos - p) as u64 / 16;
                        if short {
                            if negate {
                                pc = next;
                                continue 'run;
                            }
                            break 'step;
                        }
                        self.stack.push(Frame::Barrier { pc: pc as u32, pos });
                        pos = p;
                    }
                    Inst::SubEnd => {
                        let Some(at) = self.stack.iter().rposition(|f| matches!(f, Frame::Barrier { .. })) else { break 'step };
                        let Some(&Frame::Barrier { pc: open, pos: from }) = self.stack.get(at) else { break 'step };
                        let open = open as usize;
                        self.steps += (self.stack.len() - at) as u64 / 4;
                        match prog.insts.get(open) {
                            Some(&Inst::Atomic { next }) => {
                                self.cut(at);
                                pc = next;
                            }
                            Some(&Inst::Look { negate: false, next, .. }) => {
                                self.cut(at);
                                pos = from;
                                pc = next;
                            }
                            Some(&Inst::PossLoop { rep, .. }) => {
                                self.cut(at);
                                let (count, last) = self.rep(rep);
                                self.set_rep(rep, count.saturating_add(1), last);
                                pc = open;
                            }
                            _ => {
                                self.unwind(at);
                                break 'step;
                            }
                        }
                        continue 'run;
                    }
                    Inst::Fail => break 'step,
                    Inst::Match => {
                        if (full && pos != len) || (must_advance && pos == start) {
                            break 'step;
                        }
                        if let Some(s) = self.slots.get_mut(0) {
                            *s = start;
                        }
                        if let Some(s) = self.slots.get_mut(1) {
                            *s = pos;
                        }
                        return Ok(Some(pos));
                    }
                }
                pc += 1;
                continue 'run;
            }
            match self.backtrack() {
                Some((a, b)) => (pc, pos) = (a, b),
                None => return Ok(None),
            }
        }
    }
}

impl Regex {
    /// Matches in `text[..end]` from byte offset `start`. Returns `caps` (two byte offsets per group,
    /// group 0 first, `usize::MAX` when unset) and CPython's `lastindex` (0 for none).
    pub fn exec<E>(
        &self,
        text: &str,
        start: usize,
        end: usize,
        mode: Mode,
        budget: &mut dyn FnMut(u64) -> Result<(), E>,
    ) -> Result<Option<(Vec<usize>, usize)>, E> {
        self.exec_adv(text, start, end, mode, false, budget)
    }

    /// Like [`Regex::exec`]; with `must_advance`, an empty match at `start` is not accepted.
    pub fn exec_adv<E>(
        &self,
        text: &str,
        start: usize,
        end: usize,
        mode: Mode,
        must_advance: bool,
        budget: &mut dyn FnMut(u64) -> Result<(), E>,
    ) -> Result<Option<(Vec<usize>, usize)>, E> {
        let mut end = end.min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let mut start = start.min(text.len());
        while !text.is_char_boundary(start) {
            start += 1;
        }
        // A char is at least one byte, so too few bytes means too few chars.
        if start > end || ((end - start) as u64) < self.prog.min_width {
            return Ok(None);
        }
        let prog = &self.prog;
        let mut vm = Vm {
            prog,
            hay: text.get(..end).unwrap_or(text),
            stack: Vec::new(),
            slots: vec![UNSET; 2 * (self.groups + 1)],
            reps: vec![(0, UNSET); prog.reps],
            last_index: 0,
            steps: 0,
            overflow: false,
            budget,
        };
        let found = match mode {
            Mode::Match => vm.run(start, false, must_advance)?.is_some(),
            Mode::Full => vm.run(start, true, must_advance)?.is_some(),
            Mode::Search => vm.search(start, must_advance)?,
        };
        if vm.steps > 0 {
            vm.tick()?;
        }
        if !found {
            return Ok(None);
        }
        let mut slots = vm.slots;
        for pair in slots.chunks_mut(2) {
            if pair.contains(&UNSET) {
                pair.fill(UNSET);
            }
        }
        Ok(Some((slots, vm.last_index)))
    }
}

impl<E> Vm<'_, E> {
    fn search(&mut self, start: usize, must_advance: bool) -> Result<bool, E> {
        let prog = self.prog;
        let hay = self.hay;
        let len = hay.len();
        if !prog.required.is_empty() {
            let rest = hay.get(start..).unwrap_or("");
            let found = crate::fast::find(rest.as_bytes(), prog.required.as_bytes());
            self.steps += found.unwrap_or(rest.len()) as u64 / 32;
            if found.is_none() {
                return Ok(false);
            }
        }
        let mut pos = start;
        loop {
            if prog.anchored {
                if pos > start {
                    return Ok(false);
                }
            } else if !prog.prefix.is_empty() {
                let rest = hay.get(pos..).unwrap_or("");
                // (a match of whole UTF-8 text starts where a char does)
                let found = crate::fast::find(rest.as_bytes(), prog.prefix.as_bytes());
                self.steps += found.unwrap_or(rest.len()) as u64 / 32;
                let Some(i) = found else { return Ok(false) };
                pos += i;
            } else if let Some(first) = &prog.first {
                let rest = hay.as_bytes().get(pos..).unwrap_or(&[]);
                let found = rest.iter().position(|&b| first.get(usize::from(b)) == Some(&true));
                self.steps += found.unwrap_or(rest.len()) as u64 / 8;
                let Some(i) = found else { return Ok(false) };
                pos += i;
            }
            if ((len - pos) as u64) < prog.min_width {
                return Ok(false);
            }
            let advance = must_advance && pos == start;
            if self.run(pos, false, advance)?.is_some() {
                return Ok(true);
            }
            if pos >= len || self.overflow {
                return Ok(false);
            }
            let step = |vm: &Self, p: usize| vm.char_at(p).map_or(p + 1, |(_, n)| p + n);
            let next = match prog.lead {
                // A leading unbounded `x{m,}` failing here also fails from every later start inside the same run.
                Some(unit) if !advance => {
                    let stop = self.scan(unit, pos, INF);
                    self.steps += (stop - pos) as u64 / 4;
                    step(self, stop)
                }
                _ => step(self, pos),
            };
            if next > len {
                return Ok(false);
            }
            pos = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(_: u64) -> Result<(), ()> {
        Ok(())
    }

    fn re(p: &str, flags: u32) -> Regex {
        match Regex::new(p, flags) {
            Ok(r) => r,
            Err(e) => panic!("{p}: {e:?}"),
        }
    }

    fn run(p: &str, flags: u32, text: &str, mode: Mode) -> Option<Vec<String>> {
        let r = re(p, flags);
        let (caps, _) = r.exec(text, 0, text.len(), mode, &mut ok).ok()??;
        Some(caps.chunks(2).map(|c| if c[0] == UNSET { "-".into() } else { text[c[0]..c[1]].to_string() }).collect())
    }

    fn all(p: &str, flags: u32, text: &str) -> Vec<String> {
        let r = re(p, flags);
        let (mut pos, mut adv, mut out) = (0, false, Vec::new());
        while let Ok(Some((c, _))) = r.exec_adv(text, pos, text.len(), Mode::Search, adv, &mut ok) {
            out.push(text[c[0]..c[1]].to_string());
            (pos, adv) = (c[1], c[0] == c[1]);
        }
        out
    }

    fn found(p: &str, text: &str) -> Vec<String> {
        run(p, 0, text, Mode::Search).unwrap_or_default()
    }

    fn fail(p: &str) -> (String, usize) {
        match Regex::new(p, 0) {
            Ok(_) => panic!("{p} compiled"),
            Err(e) => (e.msg, e.pos),
        }
    }

    #[test]
    fn basics() {
        assert_eq!(found(r"(\d+)-(\d+)", "ab 12-34 cd"), ["12-34", "12", "34"]);
        assert_eq!(found(r"(?P<a>a)|(?P<b>b)", "b"), ["b", "-", "b"]);
        assert_eq!(found(r"<.*?>", "<a><b>"), ["<a>"]);
        assert_eq!(found(r"<.*>", "<a><b>"), ["<a><b>"]);
        assert_eq!(found(r"[^,]*,x", "aa,b,x"), ["b,x"]);
        assert_eq!(found(r"(?i)straße", "STRAẞE"), ["STRAẞE"]);
        assert_eq!(found(r"(?i)[a-z]+", "Kſ"), ["Kſ"]);
        assert_eq!(found(r"(a)(?(1)b|c)\1", "aba"), ["aba", "a"]);
        assert_eq!(found(r"(?<=a|b)c(?!d)", "cd acd bc"), ["c"]);
        assert_eq!(found("(?x) a \\d # tail\n +", "a12"), ["a12"]);
        assert!(run(r"a++a", 0, "aaaa", Mode::Search).is_none());
        assert!(run(r"(?>a|ab)c", 0, "abc", Mode::Match).is_none());
        assert!(run(r"(?:a|ab){2}+c", 0, "abac", Mode::Match).is_none());
        assert_eq!(run(r"a|ab", 0, "ab", Mode::Full).map(|v| v[0].clone()).as_deref(), Some("ab"));
        assert!(run(r"$", 0, "a\n", Mode::Match).is_none());
        assert!(run(r"\B", 0, "", Mode::Search).is_none());
    }

    #[test]
    fn empty_matches() {
        assert_eq!(all("x*?", 0, "xx"), ["", "x", "", "x", ""]);
        assert_eq!(all("a|", 0, "aab"), ["a", "a", "", ""]);
        assert_eq!(all("", 0, "é"), ["", ""]);
        assert_eq!(found(r"(a|)*", "aa"), ["aa", ""]);
    }

    #[test]
    fn captures_and_lastindex() {
        let r = re(r"((a)(b))(?=(c))?", 0);
        let (_, last) = r.exec("ab", 0, 2, Mode::Search, &mut ok).ok().flatten().unwrap_or_default();
        assert_eq!(last, 1);
        assert_eq!(found(r"(?:(a)|b)*", "ab"), ["ab", "a"]);
        assert_eq!(found(r"(?!(a))a|a", "a"), ["a", "-"]);
        assert_eq!(r.groups, 4);
    }

    #[test]
    fn errors() {
        assert_eq!(fail("a(b"), ("missing ), unterminated subpattern".into(), 1));
        assert_eq!(fail("ab)"), ("unbalanced parenthesis".into(), 2));
        assert_eq!(fail("*a"), ("nothing to repeat".into(), 0));
        assert_eq!(fail("a**"), ("multiple repeat".into(), 2));
        assert_eq!(fail("x[a"), ("unterminated character set".into(), 1));
        assert_eq!(fail("[b-a]"), ("bad character range b-a".into(), 1));
        assert_eq!(fail(r"\q"), (r"bad escape \q".into(), 0));
        assert_eq!(fail(r"(a)\3"), ("invalid group reference 3".into(), 4));
        assert_eq!(fail("(?<=a+)"), ("look-behind requires fixed-width pattern".into(), usize::MAX));
        assert_eq!(fail("a{99999999999}").0, "the repetition number is too large");
        assert_eq!(fail(&"(".repeat(5000)).0, "pattern too deeply nested");
        assert_eq!(fail(&"(?=".repeat(5000)).0, "pattern too deeply nested");
        assert!(Regex::new(&format!("{}a{}", "(".repeat(100), ")".repeat(100)), 0).is_ok());
    }

    #[test]
    fn flags_and_names() {
        let r = re("(?i)(?P<x>a)", 0);
        assert_eq!((r.flags, r.groups, r.names.clone()), (I | U, 1, vec![("x".to_string(), 1)]));
        assert_eq!(re("a", A).flags, A);
        fn send_sync<T: Send + Sync>() {}
        send_sync::<Regex>();
        assert!(std::mem::size_of::<Frame>() <= 32);
    }

    #[test]
    fn slicing_and_offsets() {
        let r = re("^b", 0);
        assert!(r.exec("ab", 1, 2, Mode::Search, &mut ok).ok().flatten().is_none());
        let r = re("a$", 0);
        assert!(r.exec("aab", 0, 2, Mode::Search, &mut ok).ok().flatten().is_some());
        assert!(r.exec("aab", 3, 1, Mode::Search, &mut ok).ok().flatten().is_none());
        // Offsets off a char boundary or past the end must not panic.
        assert!(r.exec("éa", 1, 99, Mode::Search, &mut ok).ok().flatten().is_some());
    }

    #[test]
    fn budget_stops_backtracking() {
        let r = re("(a+)+b", 0);
        let text = "a".repeat(64);
        let mut used = 0;
        let res = r.exec(&text, 0, text.len(), Mode::Search, &mut |n| {
            used += n;
            if used > 100_000 {
                Err("stop")
            } else {
                Ok(())
            }
        });
        assert_eq!(res, Err("stop"));
    }

    #[test]
    fn deep_backtracking_is_capped_not_recursive() {
        let r = re("(a|b)*c", 0);
        let text = "ab".repeat(100_000) + "c";
        assert!(r.exec(&text, 0, text.len(), Mode::Match, &mut ok).ok().flatten().is_some());
        let text = "a".repeat(3_000_000);
        let mut capped = false;
        let res = r.exec(&text, 0, text.len(), Mode::Match, &mut |n| {
            capped |= n == u64::MAX;
            Ok::<(), ()>(())
        });
        assert!(res == Ok(None) && capped);
    }

    #[test]
    fn speed() {
        let text = "hello world foo bar ".repeat(5_000) + "me@example";
        let cases: [(&str, &str, bool); 6] = [
            (r"[a-z]+@[a-z]+", &text, true),
            (r"\w+@\w+", &text, true),
            (r"(\w+)@(\w+)", &text, true),
            (r"[a-z]+@[0-9]+", &text, false),
            (r".*zzz", &text, false),
            (r"(?i)EXAMPLE", &text, true),
        ];
        let long = "a".repeat(100_000) + "!@";
        for (p, t, want) in cases.into_iter().chain([(r"[a-z]+@[a-z]+", long.as_str(), false), (r"\w*@x", long.as_str(), false)]) {
            let r = re(p, 0);
            let start = std::time::Instant::now();
            let got = r.exec(t, 0, t.len(), Mode::Search, &mut ok).ok().flatten().is_some();
            let took = start.elapsed();
            assert_eq!(got, want, "{p}");
            assert!(took.as_millis() < 200, "{p}: {took:?}");
            eprintln!("{p}: {took:?}");
        }
    }

    #[test]
    fn never_panics_on_junk() {
        let atoms = ["(", ")", "[", "]", "{", "}", "*", "+", "?", "|", "\\", "^", "$", ".", "-", ":", "=", "!", "<", ">", "P", "#", "1", "0", "a", "é", ",", "i", "x", " "];
        let mut seed = 12345u64;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        for _ in 0..20_000 {
            let len = next(12);
            let p: String = (0..len).map(|_| atoms[next(atoms.len())]).collect();
            let flags = [0, I, M, S, X, A, I | A][next(7)];
            if let Ok(r) = Regex::new(&p, flags) {
                let mut used = 0u64;
                let _ = r.exec("aé1 \n)(a", 0, 100, Mode::Search, &mut |n| {
                    used = used.saturating_add(n);
                    if used > 100_000 {
                        Err(())
                    } else {
                        Ok(())
                    }
                });
            }
        }
    }
}
