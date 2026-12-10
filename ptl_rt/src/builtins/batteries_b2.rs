//! B2 batteries: hashes, base64 text, UUIDs, logging and common filesystem helpers.
//! Because ptl has no bytes value, these APIs accept UTF-8 text only.
use super::{host::Host, text, Args, Runtime};
use crate::{fmt, Fault, RtResult, Value};
use std::io::Write;
use std::sync::{atomic::{AtomicU64, Ordering}, Mutex, OnceLock};

const PREFIXES: &[&str] = &["hashlib.", "base64.", "uuid.", "logging.", "shutil.", "tempfile."];

pub(crate) fn handles(name: &str) -> bool {
    PREFIXES.iter().any(|p| name.starts_with(p)) || name == "os.walk"
}

pub(crate) fn r218(e: Fault) -> Fault {
    if e.code == "R218" { e } else { Fault::new("R218", e.msg) }
}

fn io(e: impl std::fmt::Display) -> Fault { Fault::new("R218", e.to_string()) }
fn bad(msg: impl Into<String>) -> Fault { Fault::new("R218", msg) }
fn arg_text<'a>(a: &'a Args<'_>, i: usize, name: &str) -> RtResult<&'a str> {
    text(a.req(i, name)?).map_err(r218)
}

pub(crate) fn call<H: Host>(rt: &mut Runtime<H>, name: &str, a: &Args) -> RtResult<Value> {
    let result = match name {
        "hashlib.md5" => Value::str(&hex(&md5(arg_text(a, 0, "string")?.as_bytes()))),
        "hashlib.sha1" => Value::str(&hex(&sha1(arg_text(a, 0, "string")?.as_bytes()))),
        "hashlib.sha256" => Value::str(&hex(&sha256(arg_text(a, 0, "string")?.as_bytes()))),
        "hashlib.sha512" => Value::str(&hex(&sha512(arg_text(a, 0, "string")?.as_bytes()))),
        "base64.b64encode" | "base64.urlsafe_b64encode" => {
            let bytes = arg_text(a, 0, "string")?.as_bytes();
            crate::sandbox::reserve(bytes.len().div_ceil(3).saturating_mul(4))?;
            Value::str(&encode64(bytes, name == "base64.urlsafe_b64encode"))
        }
        "base64.b64decode" => Value::str(&decode64(arg_text(a, 0, "string")?, false)?),
        "base64.urlsafe_b64decode" => Value::str(&decode64(arg_text(a, 0, "string")?, true)?),
        "uuid.uuid4" => Value::str(&uuid4(rt)?),
        "logging.basicConfig" => {
            let level = a.opt(0, "level").or_else(|| a.kw("level"));
            let level = match level {
                None => 30,
                Some(Value::Int(n)) if (0..=100).contains(n) => *n as u8,
                Some(Value::Str(s)) => level_number(s.as_str()).ok_or_else(|| bad(format!("unknown logging level {:?}", s.as_str())))?,
                _ => return Err(bad("logging.basicConfig level must be an int or level name")),
            };
            if !crate::sandbox::set_log_level(level) {
                *LOG_LEVEL.get_or_init(|| Mutex::new(30)).lock().map_err(io)? = level;
            }
            Value::None
        }
        "logging.debug" | "logging.info" | "logging.warning" | "logging.error" => {
            let (label, level) = match name {
                "logging.debug" => ("DEBUG", 10),
                "logging.info" => ("INFO", 20),
                "logging.warning" => ("WARNING", 30),
                _ => ("ERROR", 40),
            };
            let threshold = match crate::sandbox::log_level() {
                Some(l) => l,
                None => *LOG_LEVEL.get_or_init(|| Mutex::new(30)).lock().map_err(io)?,
            };
            if level >= threshold {
                let line = format!("{label}:root:{}\n", fmt::str(a.req(0, "message").map_err(r218)?));
                // A sandbox has no stderr: log lines join the captured (and capped) output.
                if crate::sandbox::active() {
                    rt.host.write(&line)?;
                    return Ok(Value::None);
                }
                let mut stderr = std::io::stderr().lock();
                stderr.write_all(line.as_bytes()).and_then(|_| stderr.flush()).map_err(io)?;
            }
            Value::None
        }
        "shutil.copy" => {
            let src = arg_text(a, 0, "src")?;
            let dst = arg_text(a, 1, "dst")?;
            std::fs::copy(src, dst).map_err(io)?;
            Value::str(dst)
        }
        "shutil.rmtree" => {
            std::fs::remove_dir_all(arg_text(a, 0, "path")?).map_err(io)?;
            Value::None
        }
        "shutil.which" => {
            let command = arg_text(a, 0, "cmd")?;
            which(command).map_or(Value::None, |s| Value::str(&s))
        }
        "tempfile.mkdtemp" => {
            let prefix = a.opt(0, "prefix").map(text).transpose().map_err(r218)?.unwrap_or("tmp");
            let directory = a.opt(1, "dir").filter(|v| !v.is_none()).map(text).transpose().map_err(r218)?
                .map(str::to_owned)
                .or_else(|| std::env::var("TMPDIR").ok())
                .unwrap_or_else(|| std::env::temp_dir().to_string_lossy().into_owned());
            Value::str(&mkdtemp(prefix, &directory)?)
        }
        "os.walk" => {
            let root = a.opt(0, "path").map(text).transpose().map_err(r218)?.unwrap_or(".");
            let mut rows = Vec::new();
            walk(std::path::Path::new(root), &mut rows)?;
            Value::list(rows)
        }
        _ => return Err(bad(format!("{name} is not implemented"))),
    };
    Ok(result)
}

fn level_number(s: &str) -> Option<u8> {
    match s.to_ascii_uppercase().as_str() {
        "NOTSET" => Some(0), "DEBUG" => Some(10), "INFO" => Some(20),
        "WARNING" | "WARN" => Some(30), "ERROR" => Some(40), "CRITICAL" | "FATAL" => Some(50),
        _ => None,
    }
}
static LOG_LEVEL: OnceLock<Mutex<u8>> = OnceLock::new();
static TEMP_ID: AtomicU64 = AtomicU64::new(0);

fn uuid4<H: Host>(rt: &mut Runtime<H>) -> RtResult<String> {
    let mut bytes = [0u8; 16];
    // A sandbox never reads /dev/urandom: UUIDs come from the seeded generator.
    if crate::sandbox::active() {
        for chunk in bytes.chunks_exact_mut(4) {
            chunk.copy_from_slice(&rt.rng.next_word().map_err(r218)?.to_le_bytes());
        }
    } else {
    #[cfg(unix)]
    {
        let _ = rt;
        use std::io::Read;
        std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).map_err(io)?;
    }
    #[cfg(not(unix))]
    {
        for chunk in bytes.chunks_exact_mut(4) {
            chunk.copy_from_slice(&rt.rng.next_word().map_err(r218)?.to_le_bytes());
        }
    }
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(format!("{}-{}-{}-{}-{}", hex(&bytes[0..4]), hex(&bytes[4..6]), hex(&bytes[6..8]), hex(&bytes[8..10]), hex(&bytes[10..16])))
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes { out.push(DIGITS[(b >> 4) as usize] as char); out.push(DIGITS[(b & 15) as usize] as char); }
    out
}

fn encode64(bytes: &[u8], urlsafe: bool) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let a = chunk[0] as u32;
        let b = chunk.get(1).copied().unwrap_or(0) as u32;
        let c = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (a << 16) | (b << 8) | c;
        for i in 0..4 {
            let value = if i == 0 { ALPHABET[((n >> 18) & 63) as usize] }
                else if i == 1 { ALPHABET[((n >> 12) & 63) as usize] }
                else if i == 2 && chunk.len() > 1 { ALPHABET[((n >> 6) & 63) as usize] }
                else if i == 3 && chunk.len() > 2 { ALPHABET[(n & 63) as usize] }
                else { b'=' };
            out.push(if urlsafe { match value { b'+' => '-', b'/' => '_', _ => value as char } } else { value as char });
        }
    }
    out
}

fn decode64(s: &str, urlsafe: bool) -> RtResult<String> {
    let bytes = s.as_bytes();
    let pad = bytes.iter().rev().take_while(|&&b| b == b'=').count();
    if pad > 2 || bytes[..bytes.len().saturating_sub(pad)].contains(&b'=') || bytes.len() % 4 != 0 {
        return Err(bad("invalid base64 text"));
    }
    let core = &bytes[..bytes.len().saturating_sub(pad)];
    let rem = core.len() % 4;
    if (pad == 1 && rem != 3) || (pad == 2 && rem != 2) {
        return Err(bad("invalid base64 padding"));
    }
    crate::sandbox::reserve(core.len() * 3 / 4)?;
    let mut output = Vec::with_capacity(core.len() * 3 / 4);
    let (mut accumulator, mut bits) = (0u32, 0u32);
    for &b in core {
        let value = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' => 62, b'/' => 63,
            b'-' if urlsafe => 62, b'_' if urlsafe => 63,
            _ => return Err(bad("invalid base64 character")),
        };
        accumulator = (accumulator << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push(((accumulator >> bits) & 0xff) as u8);
        }
    }
    if bits > 0 && (accumulator & ((1 << bits) - 1)) != 0 { return Err(bad("invalid base64 trailing bits")); }
    String::from_utf8(output).map_err(|_| bad("decoded base64 is not UTF-8 text"))
}

fn md5(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [7,12,17,22,7,12,17,22,7,12,17,22,7,12,17,22,5,9,14,20,5,9,14,20,5,9,14,20,5,9,14,20,4,11,16,23,4,11,16,23,4,11,16,23,4,11,16,23,6,10,15,21,6,10,15,21,6,10,15,21,6,10,15,21];
    const K: [u32; 64] = [
        0xd76aa478,0xe8c7b756,0x242070db,0xc1bdceee,0xf57c0faf,0x4787c62a,0xa8304613,0xfd469501,
        0x698098d8,0x8b44f7af,0xffff5bb1,0x895cd7be,0x6b901122,0xfd987193,0xa679438e,0x49b40821,
        0xf61e2562,0xc040b340,0x265e5a51,0xe9b6c7aa,0xd62f105d,0x02441453,0xd8a1e681,0xe7d3fbc8,
        0x21e1cde6,0xc33707d6,0xf4d50d87,0x455a14ed,0xa9e3e905,0xfcefa3f8,0x676f02d9,0x8d2a4c8a,
        0xfffa3942,0x8771f681,0x6d9d6122,0xfde5380c,0xa4beea44,0x4bdecfa9,0xf6bb4b60,0xbebfbc70,
        0x289b7ec6,0xeaa127fa,0xd4ef3085,0x04881d05,0xd9d4d039,0xe6db99e5,0x1fa27cf8,0xc4ac5665,
        0xf4292244,0x432aff97,0xab9423a7,0xfc93a039,0x655b59c3,0x8f0ccc92,0xffeff47d,0x85845dd1,
        0x6fa87e4f,0xfe2ce6e0,0xa3014314,0x4e0811a1,0xf7537e82,0xbd3af235,0x2ad7d2bb,0xeb86d391,
    ];
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut data = input.to_vec();
    data.push(0x80);
    while data.len() % 64 != 56 { data.push(0); }
    data.extend_from_slice(&bit_len.to_le_bytes());
    let mut state = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476];
    for chunk in data.chunks_exact(64) {
        let mut words = [0u32; 16];
        for (i, word) in words.iter_mut().enumerate() { *word = u32::from_le_bytes(chunk[i*4..i*4+4].try_into().unwrap()); }
        let (mut a, mut b, mut c, mut d) = (state[0], state[1], state[2], state[3]);
        for i in 0..64 {
            let (f, g) = if i < 16 { ((b & c) | (!b & d), i) }
                else if i < 32 { ((d & b) | (!d & c), (5*i+1)%16) }
                else if i < 48 { (b ^ c ^ d, (3*i+5)%16) }
                else { (c ^ (b | !d), (7*i)%16) };
            let old_d = d;
            d = c;
            c = b;
            b = b.wrapping_add(a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(words[g]).rotate_left(S[i]));
            a = old_d;
        }
        state[0] = state[0].wrapping_add(a); state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c); state[3] = state[3].wrapping_add(d);
    }
    let mut out = [0u8; 16];
    for (i, word) in state.iter().enumerate() { out[i*4..i*4+4].copy_from_slice(&word.to_le_bytes()); }
    out
}

fn padded(input: &[u8], block: usize, length_bytes: usize) -> Vec<u8> {
    let mut data = input.to_vec();
    data.push(0x80);
    while data.len() % block != block - length_bytes { data.push(0); }
    let bits = (input.len() as u128).wrapping_mul(8);
    if length_bytes == 8 {
        data.extend_from_slice(&(bits as u64).to_be_bytes());
    } else {
        data.extend_from_slice(&bits.to_be_bytes());
    }
    data
}

fn sha1(input: &[u8]) -> [u8; 20] {
    let mut state = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0];
    for block in padded(input, 64, 8).chunks_exact(64) {
        let mut words = [0u32; 80];
        for (i, word) in words[..16].iter_mut().enumerate() {
            *word = u32::from_be_bytes(block[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..80 { words[i] = (words[i - 3] ^ words[i - 8] ^ words[i - 14] ^ words[i - 16]).rotate_left(1); }
        let (mut a, mut b, mut c, mut d, mut e) = (state[0], state[1], state[2], state[3], state[4]);
        for (i, &word) in words.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5a827999),
                20..=39 => (b ^ c ^ d, 0x6ed9eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1bbcdc),
                _ => (b ^ c ^ d, 0xca62c1d6),
            };
            let next = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(word);
            e = d; d = c; c = b.rotate_left(30); b = a; a = next;
        }
        state[0] = state[0].wrapping_add(a); state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c); state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, word) in state.iter().enumerate() { out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes()); }
    out
}

pub(crate) fn sha256_hex(input: &[u8]) -> String {
    hex(&sha256(input))
}

fn sha256(input: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,
        0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,
        0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,
        0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,
        0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,
        0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,
        0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,
        0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2,
    ];
    let mut state = [
        0x6a09e667u32,0xbb67ae85,0x3c6ef372,0xa54ff53a,
        0x510e527f,0x9b05688c,0x1f83d9ab,0x5be0cd19,
    ];
    for block in padded(input, 64, 8).chunks_exact(64) {
        let mut words = [0u32; 64];
        for (i, word) in words[..16].iter_mut().enumerate() {
            *word = u32::from_be_bytes(block[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..64 {
            let x = words[i - 15];
            let y = words[i - 2];
            let s0 = x.rotate_right(7) ^ x.rotate_right(18) ^ (x >> 3);
            let s1 = y.rotate_right(17) ^ y.rotate_right(19) ^ (y >> 10);
            words[i] = words[i - 16].wrapping_add(s0).wrapping_add(words[i - 7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h) =
            (state[0],state[1],state[2],state[3],state[4],state[5],state[6],state[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(words[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g; g = f; f = e; e = d.wrapping_add(t1);
            d = c; c = b; b = a; a = t1.wrapping_add(t2);
        }
        for (dst, add) in state.iter_mut().zip([a,b,c,d,e,f,g,h]) { *dst = dst.wrapping_add(add); }
    }
    let mut out = [0u8; 32];
    for (i, word) in state.iter().enumerate() { out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes()); }
    out
}

fn sha512(input: &[u8]) -> [u8; 64] {
    const K: [u64; 80] = [
        0x428a2f98d728ae22,0x7137449123ef65cd,0xb5c0fbcfec4d3b2f,0xe9b5dba58189dbbc,
        0x3956c25bf348b538,0x59f111f1b605d019,0x923f82a4af194f9b,0xab1c5ed5da6d8118,
        0xd807aa98a3030242,0x12835b0145706fbe,0x243185be4ee4b28c,0x550c7dc3d5ffb4e2,
        0x72be5d74f27b896f,0x80deb1fe3b1696b1,0x9bdc06a725c71235,0xc19bf174cf692694,
        0xe49b69c19ef14ad2,0xefbe4786384f25e3,0x0fc19dc68b8cd5b5,0x240ca1cc77ac9c65,
        0x2de92c6f592b0275,0x4a7484aa6ea6e483,0x5cb0a9dcbd41fbd4,0x76f988da831153b5,
        0x983e5152ee66dfab,0xa831c66d2db43210,0xb00327c898fb213f,0xbf597fc7beef0ee4,
        0xc6e00bf33da88fc2,0xd5a79147930aa725,0x06ca6351e003826f,0x142929670a0e6e70,
        0x27b70a8546d22ffc,0x2e1b21385c26c926,0x4d2c6dfc5ac42aed,0x53380d139d95b3df,
        0x650a73548baf63de,0x766a0abb3c77b2a8,0x81c2c92e47edaee6,0x92722c851482353b,
        0xa2bfe8a14cf10364,0xa81a664bbc423001,0xc24b8b70d0f89791,0xc76c51a30654be30,
        0xd192e819d6ef5218,0xd69906245565a910,0xf40e35855771202a,0x106aa07032bbd1b8,
        0x19a4c116b8d2d0c8,0x1e376c085141ab53,0x2748774cdf8eeb99,0x34b0bcb5e19b48a8,
        0x391c0cb3c5c95a63,0x4ed8aa4ae3418acb,0x5b9cca4f7763e373,0x682e6ff3d6b2b8a3,
        0x748f82ee5defb2fc,0x78a5636f43172f60,0x84c87814a1f0ab72,0x8cc702081a6439ec,
        0x90befffa23631e28,0xa4506cebde82bde9,0xbef9a3f7b2c67915,0xc67178f2e372532b,
        0xca273eceea26619c,0xd186b8c721c0c207,0xeada7dd6cde0eb1e,0xf57d4f7fee6ed178,
        0x06f067aa72176fba,0x0a637dc5a2c898a6,0x113f9804bef90dae,0x1b710b35131c471b,
        0x28db77f523047d84,0x32caab7b40c72493,0x3c9ebe0a15c9bebc,0x431d67c49c100d4c,
        0x4cc5d4becb3e42b6,0x597f299cfc657e2a,0x5fcb6fab3ad6faec,0x6c44198c4a475817,
    ];
    let mut state = [
        0x6a09e667f3bcc908u64,0xbb67ae8584caa73b,0x3c6ef372fe94f82b,0xa54ff53a5f1d36f1,
        0x510e527fade682d1,0x9b05688c2b3e6c1f,0x1f83d9abfb41bd6b,0x5be0cd19137e2179,
    ];
    for block in padded(input, 128, 16).chunks_exact(128) {
        let mut words = [0u64; 80];
        for (i, word) in words[..16].iter_mut().enumerate() {
            *word = u64::from_be_bytes(block[i * 8..i * 8 + 8].try_into().unwrap());
        }
        for i in 16..80 {
            let x = words[i - 15];
            let y = words[i - 2];
            let s0 = x.rotate_right(1) ^ x.rotate_right(8) ^ (x >> 7);
            let s1 = y.rotate_right(19) ^ y.rotate_right(61) ^ (y >> 6);
            words[i] = words[i - 16].wrapping_add(s0).wrapping_add(words[i - 7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h) =
            (state[0],state[1],state[2],state[3],state[4],state[5],state[6],state[7]);
        for i in 0..80 {
            let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
            let ch = (e & f) ^ (!e & g);
            let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(words[i]);
            let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g; g = f; f = e; e = d.wrapping_add(t1);
            d = c; c = b; b = a; a = t1.wrapping_add(t2);
        }
        for (dst, add) in state.iter_mut().zip([a,b,c,d,e,f,g,h]) { *dst = dst.wrapping_add(add); }
    }
    let mut out = [0u8; 64];
    for (i, word) in state.iter().enumerate() { out[i * 8..i * 8 + 8].copy_from_slice(&word.to_be_bytes()); }
    out
}

fn mkdtemp(prefix: &str, base: &str) -> RtResult<String> {
    let base = std::path::Path::new(base);
    for _ in 0..128 {
        let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path = base.join(format!("{prefix}{}-{id}", std::process::id()));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path.to_string_lossy().into_owned()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io(e)),
        }
    }
    Err(bad("could not create a unique temporary directory"))
}

fn walk(root: &std::path::Path, rows: &mut Vec<Value>) -> RtResult<()> {
    let entries = std::fs::read_dir(root).map_err(io)?;
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(io)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type().map_err(io)?.is_dir() { dirs.push(name); } else { files.push(name); }
    }
    dirs.sort();
    files.sort();
    rows.push(Value::list(vec![
        Value::str(&root.to_string_lossy()),
        Value::list(dirs.iter().map(|s| Value::str(s)).collect()),
        Value::list(files.iter().map(|s| Value::str(s)).collect()),
    ]));
    for dir in dirs { walk(&root.join(dir), rows)?; }
    Ok(())
}

fn which(command: &str) -> Option<String> {
    let path = std::path::Path::new(command);
    if path.components().count() > 1 { return executable(path).then(|| path.to_string_lossy().into_owned()); }
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths).map(|dir| dir.join(command)).find(|p| executable(p)).map(|p| p.to_string_lossy().into_owned())
}

#[cfg(unix)]
fn executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}
#[cfg(not(unix))]
fn executable(path: &std::path::Path) -> bool { path.is_file() }

