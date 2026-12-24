//! B1 batteries: csv, files and paths, regex, env/args, subprocess, an HTTP client.
//! Names and meaning follow Python (`re.sub`, `os.path.join`, `requests.get`); results are plain
//! values (str, list, dict), because ptl has no classes. All failures abort with R218.
use super::{host::Host, json, number, text, Args, Runtime};
use crate::{fmt, Dict, Fault, RtResult, Value};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const PREFIXES: &[&str] = &[
    "csv.", "re.", "os.", "glob.", "sys.", "requests.", "subprocess.", "datetime.", "plot.",
];
pub fn handles(name: &str) -> bool {
    PREFIXES.iter().any(|p| name.starts_with(p))
        || matches!(
            name,
            "append_file" | "json.load" | "json.dump" | "time.strftime"
        )
}
fn io(e: impl std::fmt::Display) -> Fault {
    Fault::new("R218", e.to_string())
}
static ARGS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
/// The CLI sets `sys.argv` (script path first, as in Python).
pub fn set_program_args(args: Vec<String>) {
    *ARGS.get_or_init(Default::default).lock().unwrap() = args;
}
pub fn constant(name: &str) -> Option<Value> {
    match name {
        "sys.argv" => {
            let args = ARGS.get_or_init(Default::default).lock().unwrap();
            Some(Value::list(args.iter().map(|s| Value::str(s)).collect()))
        }
        // Defense in depth: the sandbox front end rejects `os.environ` statically (R222).
        "os.environ" if crate::sandbox::active() && crate::sandbox::require(crate::sandbox::Capability::Env, "os.environ").is_err() => {
            Some(Value::Dict(Dict::default()))
        }
        "os.environ" => {
            let mut vars: Vec<_> = std::env::vars_os()
                .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
                .collect();
            vars.sort();
            Dict::from_pairs(vars.iter().map(|(k, v)| (Value::str(k), Value::str(v)))).ok().map(Value::Dict)
        }
        _ => None,
    }
}
fn strs(v: &Value) -> RtResult<Vec<String>> {
    v.iter()?.map(|x| text(&x).map(str::to_owned)).collect()
}
fn opt_text<'a>(a: &'a Args, i: usize, k: &str) -> RtResult<Option<&'a str>> {
    a.opt(i, k).filter(|v| !v.is_none()).map(text).transpose()
}
fn some_str(s: Option<String>) -> Value {
    s.map_or(Value::None, |s| Value::str(&s))
}

pub(crate) fn call<H: Host>(rt: &mut Runtime<H>, name: &str, a: &Args) -> RtResult<Value> {
    Ok(match name {
        "append_file" => {
            rt.host.append_file(text(a.req(0, "path")?)?, text(a.req(1, "s")?)?)?;
            Value::None
        }
        "json.load" => rt.host.with_file_str(text(a.req(0, "path")?)?, json::loads)?,
        "json.dump" => {
            let mut s = json::dumps(a.req(0, "x")?, a)?;
            s.push('\n');
            rt.host.write_file(text(a.req(1, "path")?)?, &s)?;
            Value::None
        }
        "csv.loads" => parse_csv_rows(text(a.req(0, "s")?)?, delimiter(a)?)?,
        "csv.read" => {
            let d = delimiter(a)?;
            rt.host.with_file_str(text(a.req(0, "path")?)?, |s| parse_csv_rows(s, d))?
        }
        "csv.loads_dicts" => parse_csv_dicts(text(a.req(0, "s")?)?, delimiter(a)?)?,
        "csv.read_dicts" => {
            let d = delimiter(a)?;
            rt.host.with_file_str(text(a.req(0, "path")?)?, |s| parse_csv_dicts(s, d))?
        }
        "csv.dumps" => Value::str(&write_csv(&table(a.req(0, "rows")?)?, delimiter(a)?)),
        "csv.write" => {
            rt.host.write_file(text(a.req(0, "path")?)?, &write_csv(&table(a.req(1, "rows")?)?, delimiter(a)?))?;
            Value::None
        }
        "csv.write_dicts" => {
            let rows = a.req(1, "rows")?;
            let mut fields = match a.kw("fieldnames").filter(|v| !v.is_none()) {
                Some(f) => strs(f)?,
                None => Vec::new(),
            };
            let given = !fields.is_empty();
            let records = rows.iter()?.collect::<Vec<_>>();
            for r in &records {
                let Value::Dict(d) = r else { return Err(Fault::wrong_type("csv.write_dicts needs a list of dicts")) };
                if !given {
                    for k in d.keys() {
                        let k = fmt::str(k);
                        if !fields.contains(&k) {
                            fields.push(k);
                        }
                    }
                }
            }
            let mut out = vec![fields.clone()];
            for r in &records {
                let Value::Dict(d) = r else { unreachable!() };
                out.push(fields.iter().map(|f| match d.get(&Value::str(f)) {
                    Ok(Some(v)) => cell(v),
                    _ => String::new(),
                }).collect());
            }
            rt.host.write_file(text(a.req(0, "path")?)?, &write_csv(&out, delimiter(a)?))?;
            Value::None
        }
        "os.getenv" => match std::env::var(text(a.req(0, "key")?)?) {
            Ok(v) => Value::str(&v),
            Err(_) => a.opt(1, "default").cloned().unwrap_or(Value::None),
        },
        "os.getcwd" => Value::str(&std::env::current_dir().map_err(io)?.to_string_lossy()),
        "os.listdir" => {
            let mut names = std::fs::read_dir(opt_text(a, 0, "path")?.unwrap_or("."))
                .map_err(io)?
                .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
                .collect::<Result<Vec<_>, _>>()
                .map_err(io)?;
            names.sort();
            Value::list(names.iter().map(|s| Value::str(s)).collect())
        }
        "os.makedirs" => {
            std::fs::create_dir_all(text(a.req(0, "path")?)?).map_err(io)?;
            Value::None
        }
        "os.remove" => {
            let p = std::path::Path::new(text(a.req(0, "path")?)?);
            if p.is_dir() { std::fs::remove_dir(p) } else { std::fs::remove_file(p) }.map_err(io)?;
            Value::None
        }
        "os.rename" => {
            std::fs::rename(text(a.req(0, "src")?)?, text(a.req(1, "dst")?)?).map_err(io)?;
            Value::None
        }
        "os.path.exists" => Value::Bool(std::path::Path::new(text(a.req(0, "path")?)?).exists()),
        "os.path.isfile" => Value::Bool(std::path::Path::new(text(a.req(0, "path")?)?).is_file()),
        "os.path.isdir" => Value::Bool(std::path::Path::new(text(a.req(0, "path")?)?).is_dir()),
        "os.path.getsize" => Value::Int(std::fs::metadata(text(a.req(0, "path")?)?).map_err(io)?.len() as i64),
        "os.path.join" => {
            let mut out = String::new();
            for p in a.args {
                let p = text(p)?;
                if p.starts_with('/') || out.is_empty() {
                    out = p.to_owned();
                } else {
                    if !out.ends_with('/') {
                        out.push('/');
                    }
                    out.push_str(p);
                }
            }
            Value::str(&out)
        }
        "os.path.basename" => Value::str(split_path(text(a.req(0, "path")?)?).1),
        "os.path.dirname" => Value::str(split_path(text(a.req(0, "path")?)?).0),
        "os.path.splitext" => {
            let p = text(a.req(0, "path")?)?;
            let (dir, base) = split_path(p);
            let stem_end = match base.rfind('.') {
                Some(i) if i > 0 && base[..i].chars().any(|c| c != '.') => i,
                _ => base.len(),
            };
            let cut = p.len() - base.len() + stem_end;
            let _ = dir;
            Value::tuple(vec![Value::str(&p[..cut]), Value::str(&p[cut..])])
        }
        "glob.glob" => {
            let recursive = a.bool_kw("recursive", false)?;
            Value::list(glob(text(a.req(0, "pattern")?)?, recursive)?.iter().map(|s| Value::str(s)).collect())
        }
        "re.match" | "re.search" | "re.fullmatch" => {
            let pat = text(a.req(0, "pattern")?)?;
            let s = text(a.req(1, "string")?)?;
            let re = regex_for(if name == "re.fullmatch" { format!("\\A(?:{pat})\\z") } else { pat.to_owned() })?;
            let m = re.find(s).filter(|m| name != "re.match" || m.start() == 0);
            some_str(m.map(|m| m.as_str().to_owned()))
        }
        "re.groups" | "re.groupdict" => {
            let re = regex_for(text(a.req(0, "pattern")?)?.to_owned())?;
            match re.captures(text(a.req(1, "string")?)?) {
                None => Value::None,
                Some(c) if name == "re.groups" => Value::list(
                    (1..c.len()).map(|i| some_str(c.get(i).map(|m| m.as_str().to_owned()))).collect(),
                ),
                Some(c) => Value::Dict(Dict::from_pairs(re.capture_names().flatten().map(|n| {
                    (Value::str(n), some_str(c.name(n).map(|m| m.as_str().to_owned())))
                }))?),
            }
        }
        "re.findall" => {
            let re = regex_for(text(a.req(0, "pattern")?)?.to_owned())?;
            let groups = re.captures_len() - 1;
            let mut out = Vec::new();
            for c in re.captures_iter(text(a.req(1, "string")?)?) {
                let g = |i: usize| Value::str(c.get(i).map_or("", |m| m.as_str()));
                out.push(match groups {
                    0 => g(0),
                    1 => g(1),
                    n => Value::tuple((1..=n).map(g).collect()),
                });
            }
            Value::list(out)
        }
        "re.sub" => {
            let re = regex_for(text(a.req(0, "pattern")?)?.to_owned())?;
            let repl = translate_replacement(text(a.req(1, "repl")?)?);
            let n = a.int_opt(3, "count", 0)?;
            Value::str(&re.replacen(text(a.req(2, "string")?)?, n.max(0) as usize, repl.as_str()))
        }
        "re.split" => {
            let re = regex_for(text(a.req(0, "pattern")?)?.to_owned())?;
            let s = text(a.req(1, "string")?)?;
            let max = a.int_opt(2, "maxsplit", 0)?;
            let (mut out, mut last, mut n) = (Vec::new(), 0, 0);
            for c in re.captures_iter(s) {
                let m = c.get(0).unwrap();
                if m.range().is_empty() && (m.start() == 0 || m.start() == s.len()) {
                    continue;
                }
                if max > 0 && n >= max {
                    break;
                }
                out.push(Value::str(&s[last..m.start()]));
                for i in 1..c.len() {
                    out.push(c.get(i).map_or(Value::None, |g| Value::str(g.as_str())));
                }
                last = m.end();
                n += 1;
            }
            out.push(Value::str(&s[last..]));
            Value::list(out)
        }
        "re.escape" => Value::str(&regex::escape(text(a.req(0, "pattern")?)?)),
        "subprocess.run" => run_process(a)?,
        n if n.starts_with("requests.") => request(&n["requests.".len()..].to_uppercase(), a)?,
        n if n.starts_with("datetime.") || n == "time.strftime" => super::batteries_time::call(rt, n, a)?,
        n if n.starts_with("plot.") => return super::plot::call(rt, n, a),
        _ => return Err(Fault::wrong_type(format!("{name} is not implemented"))),
    })
}

// ---- csv ----
fn delimiter(a: &Args) -> RtResult<char> {
    let d = a.text_kw("delimiter", ",")?;
    let mut it = d.chars();
    match (it.next(), it.next()) {
        (Some(c), None) => Ok(c),
        _ => Err(Fault::wrong_type("delimiter must be one character")),
    }
}
#[inline(always)]
fn has_zero_byte(x: u64) -> u64 {
    x.wrapping_sub(0x0101_0101_0101_0101) & !x & 0x8080_8080_8080_8080
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn scan_csv_avx2(b: &[u8], mut i: usize, d: u8) -> usize {
    use std::arch::x86_64::*;
    let n = b.len();
    let vd = _mm256_set1_epi8(d as i8);
    let vnl = _mm256_set1_epi8(b'\n' as i8);
    let vcr = _mm256_set1_epi8(b'\r' as i8);
    let vq = _mm256_set1_epi8(b'"' as i8);
    while i + 32 <= n {
        let chunk = unsafe { _mm256_loadu_si256(b.as_ptr().add(i) as *const __m256i) };
        let m = _mm256_or_si256(
            _mm256_or_si256(_mm256_cmpeq_epi8(chunk, vd), _mm256_cmpeq_epi8(chunk, vnl)),
            _mm256_or_si256(_mm256_cmpeq_epi8(chunk, vcr), _mm256_cmpeq_epi8(chunk, vq)),
        );
        let mask = _mm256_movemask_epi8(m) as u32;
        if mask != 0 {
            return i + mask.trailing_zeros() as usize;
        }
        i += 32;
    }
    while i < n {
        let c = b[i];
        if c == d || c == b'\n' || c == b'\r' || c == b'"' {
            break;
        }
        i += 1;
    }
    i
}

#[inline]
fn scan_csv_swar(b: &[u8], mut i: usize, d: u8) -> usize {
    let n = b.len();
    let dd = 0x0101_0101_0101_0101u64 * (d as u64);
    let nl = 0x0101_0101_0101_0101u64 * (b'\n' as u64);
    let cr = 0x0101_0101_0101_0101u64 * (b'\r' as u64);
    let q = 0x0101_0101_0101_0101u64 * (b'"' as u64);
    while i + 8 <= n {
        let w = u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
        let m = has_zero_byte(w ^ dd)
            | has_zero_byte(w ^ nl)
            | has_zero_byte(w ^ cr)
            | has_zero_byte(w ^ q);
        if m != 0 {
            return i + (m.trailing_zeros() as usize >> 3);
        }
        i += 8;
    }
    while i < n {
        let c = b[i];
        if c == d || c == b'\n' || c == b'\r' || c == b'"' {
            break;
        }
        i += 1;
    }
    i
}

#[inline]
fn scan_csv_end(b: &[u8], start: usize, d: u8, avx2: bool) -> usize {
    let n = b.len();
    // Fast inline 16-byte (2 x u64) SWAR probe first: covers all <= 15-byte CSV cells
    // (e.g. "refunded", "order_id", dates) without out-of-line AVX2 + vzeroupper.
    if start + 8 <= n {
        let dd = 0x0101_0101_0101_0101u64 * (d as u64);
        let nl = 0x0101_0101_0101_0101u64 * (b'\n' as u64);
        let cr = 0x0101_0101_0101_0101u64 * (b'\r' as u64);
        let q = 0x0101_0101_0101_0101u64 * (b'"' as u64);
        let mut i = start;
        for _ in 0..2 {
            if i + 8 > n {
                return scan_csv_swar(b, i, d);
            }
            let w = u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
            let m = has_zero_byte(w ^ dd)
                | has_zero_byte(w ^ nl)
                | has_zero_byte(w ^ cr)
                | has_zero_byte(w ^ q);
            if m != 0 {
                return i + ((m.trailing_zeros() as usize) >> 3);
            }
            i += 8;
        }
        #[cfg(target_arch = "x86_64")]
        {
            if avx2 && n - i >= 32 {
                return unsafe { scan_csv_avx2(b, i, d) };
            }
        }
        let _ = avx2;
        return scan_csv_swar(b, i, d);
    }
    let _ = avx2;
    scan_csv_swar(b, start, d)
}

#[inline]
fn has_avx2() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

/// Scan one CSV field starting at `*pos` in `s` (ASCII delimiter `d`).
/// Updates `*pos` to point at the delimiter, newline, or EOF right after the field.
#[inline]
fn next_csv_field<'a>(
    s: &'a str,
    b: &'a [u8],
    pos: &mut usize,
    delim: char,
    d: u8,
    started: &mut bool,
    avx2: bool,
) -> RtResult<Cow<'a, str>> {
    let n = b.len();
    let start = *pos;
    let i = scan_csv_end(b, start, d, avx2);
    if i < n && b[i] == b'"' {
        let mut f = String::from(&s[start..i]);
        let mut quoted = false;
        let mut end = n;
        let mut it = s[i..].char_indices().peekable();
        while let Some((off, c)) = it.next() {
            if quoted {
                if c == '"' {
                    if it.peek().map(|p| p.1) == Some('"') {
                        it.next();
                        f.push('"');
                    } else {
                        quoted = false;
                    }
                } else {
                    f.push(c);
                }
            } else if c == '"' && f.is_empty() {
                quoted = true;
            } else if c == delim || c == '\n' || c == '\r' {
                end = i + off;
                break;
            } else {
                f.push(c);
            }
        }
        if quoted {
            return Err(io("csv: unterminated quoted field"));
        }
        *pos = end;
        *started = true;
        Ok(Cow::Owned(f))
    } else {
        if i > start {
            *started = true;
        }
        *pos = i;
        Ok(Cow::Borrowed(&s[start..i]))
    }
}

/// Convert a parsed CSV field to a `Value`: inline SSO-7 strings bypass the interner completely.
#[inline]
fn csv_cell<'a>(field: Cow<'a, str>, interner: &mut super::Interner<'a>) -> Value {
    match field {
        Cow::Borrowed(b) => {
            if b.len() <= 7 {
                Value::Str(crate::Str::new(b))
            } else {
                interner.get(b)
            }
        }
        Cow::Owned(o) => Value::Str(crate::Str::from(o)),
    }
}

/// Stream CSV directly into `list[list[str]]` without an intermediate `Vec<Vec<Cow>>`.
fn parse_csv_rows(s: &str, delim: char) -> RtResult<Value> {
    if !delim.is_ascii() || matches!(delim, '"' | '\n' | '\r') {
        let rows = parse_csv_chars(s, delim)?;
        let mut strings = super::Interner::new();
        return Ok(Value::list(
            rows.iter()
                .map(|r| Value::list(r.iter().map(|c| strings.get(c)).collect()))
                .collect(),
        ));
    }
    let d = delim as u8;
    let b = s.as_bytes();
    let n = b.len();
    let avx2 = has_avx2();
    let mut strings = super::Interner::new();
    let mut out = Vec::new();
    let mut row: Vec<Value> = Vec::new();
    let mut started = false;
    let mut pos = 0;
    loop {
        let field = next_csv_field(s, b, &mut pos, delim, d, &mut started, avx2)?;
        if pos >= n {
            if started || !field.is_empty() {
                row.push(csv_cell(field, &mut strings));
                out.push(Value::list(row));
            }
            return Ok(Value::list(out));
        }
        if b[pos] == d {
            row.push(csv_cell(field, &mut strings));
            started = true;
            pos += 1;
        } else {
            if b[pos] == b'\r' && b.get(pos + 1) == Some(&b'\n') {
                pos += 1;
            }
            pos += 1;
            if started || !field.is_empty() {
                row.push(csv_cell(field, &mut strings));
            }
            let width = row.len();
            let done = std::mem::replace(&mut row, Vec::with_capacity(width));
            out.push(Value::list(done));
            started = false;
        }
    }
}

/// Stream CSV directly into `list[dict[str, str | None]]` using a shared `DictShape` across all
/// rows (zero per-row key allocations/refcounting, zero `Vec<Vec<Cow>>` intermediate).
fn parse_csv_dicts(s: &str, delim: char) -> RtResult<Value> {
    if !delim.is_ascii() || matches!(delim, '"' | '\n' | '\r') {
        let rows = parse_csv_chars(s, delim)?;
        return dicts_value_owned(rows);
    }
    let d = delim as u8;
    let b = s.as_bytes();
    let n = b.len();
    if n == 0 {
        return Ok(Value::list(Vec::new()));
    }
    let avx2 = has_avx2();
    // Parse header row.
    let mut header: Vec<crate::Str> = Vec::new();
    let mut started = false;
    let mut pos = 0;
    loop {
        let field = next_csv_field(s, b, &mut pos, delim, d, &mut started, avx2)?;
        if pos >= n {
            if started || !field.is_empty() {
                header.push(crate::Str::new(&field));
            }
            return Ok(Value::list(Vec::new()));
        }
        if b[pos] == d {
            header.push(crate::Str::new(&field));
            started = true;
            pos += 1;
        } else {
            if b[pos] == b'\r' && b.get(pos + 1) == Some(&b'\n') {
                pos += 1;
            }
            pos += 1;
            if started || !field.is_empty() {
                header.push(crate::Str::new(&field));
            }
            break;
        }
    }
    if header.is_empty() {
        return Ok(Value::list(Vec::new()));
    }
    let ncols = header.len();
    let distinct = header
        .iter()
        .enumerate()
        .all(|(i, a)| header[..i].iter().all(|b| a != b));
    let est_rows = ((n.saturating_sub(pos)) / pos.max(8) + 8).min(65536);
    let mut out = Vec::with_capacity(est_rows);
    let mut interners: Vec<super::Interner<'_>> = (0..ncols).map(|_| super::Interner::new()).collect();

    if distinct {
        let shape = crate::dict::DictShape::from_distinct_strs(header);
        let mut vals = Vec::with_capacity(ncols);
        let dd = 0x0101_0101_0101_0101u64 * (d as u64);
        let nl = 0x0101_0101_0101_0101u64 * (b'\n' as u64);
        let cr = 0x0101_0101_0101_0101u64 * (b'\r' as u64);
        let qq = 0x0101_0101_0101_0101u64 * (b'"' as u64);
        while pos < n {
            let mut row_started = false;
            let mut col = 0usize;
            loop {
                // Fast SSO-7 SWAR path: scans unquoted fields of 0..=7 bytes in one 64-bit load
                // and builds the inline Str directly from the register without Cow/copy/interning.
                if pos + 8 <= n {
                    let w = u64::from_le_bytes(b[pos..pos + 8].try_into().unwrap());
                    let m = has_zero_byte(w ^ dd)
                        | has_zero_byte(w ^ nl)
                        | has_zero_byte(w ^ cr)
                        | has_zero_byte(w ^ qq);
                    if m != 0 {
                        let off = (m.trailing_zeros() as usize) >> 3;
                        let term = b[pos + off];
                        if term != b'"' {
                            pos += off;
                            if term == d {
                                if col < ncols {
                                    vals.push(Value::Str(crate::Str::from_inline_u64(w, off)));
                                }
                                col += 1;
                                row_started = true;
                                pos += 1;
                                continue;
                            } else {
                                if term == b'\r' && b.get(pos + 1) == Some(&b'\n') {
                                    pos += 1;
                                }
                                pos += 1;
                                if row_started || off > 0 {
                                    if col < ncols {
                                        vals.push(Value::Str(crate::Str::from_inline_u64(w, off)));
                                    }
                                    col += 1;
                                }
                                break;
                            }
                        }
                    }
                }
                let field = next_csv_field(s, b, &mut pos, delim, d, &mut row_started, avx2)?;
                if pos >= n {
                    if row_started || !field.is_empty() {
                        if col < ncols {
                            vals.push(csv_cell(field, &mut interners[col]));
                        }
                        col += 1;
                    }
                    break;
                }
                if b[pos] == d {
                    if col < ncols {
                        vals.push(csv_cell(field, &mut interners[col]));
                    }
                    col += 1;
                    row_started = true;
                    pos += 1;
                } else {
                    if b[pos] == b'\r' && b.get(pos + 1) == Some(&b'\n') {
                        pos += 1;
                    }
                    pos += 1;
                    if row_started || !field.is_empty() {
                        if col < ncols {
                            vals.push(csv_cell(field, &mut interners[col]));
                        }
                        col += 1;
                    }
                    break;
                }
            }
            if col > 0 {
                while vals.len() < ncols {
                    vals.push(Value::None);
                }
                out.push(Value::Dict(Dict::from_shape_drain(shape.clone(), &mut vals)));
            }
        }
        return Ok(Value::list(out));
    }

    // Duplicate column names: keep first position and last value (Python csv.DictReader).
    let keys: Vec<(i64, Value)> = header
        .into_iter()
        .map(|k| {
            let h = k.py_hash();
            (h, Value::Str(k))
        })
        .collect();
    let mut row_cells: Vec<Value> = Vec::with_capacity(ncols);
    while pos < n {
        let mut row_started = false;
        row_cells.clear();
        loop {
            let field = next_csv_field(s, b, &mut pos, delim, d, &mut row_started, avx2)?;
            if pos >= n {
                if row_started || !field.is_empty() {
                    let col = row_cells.len();
                    if col < ncols {
                        row_cells.push(csv_cell(field, &mut interners[col]));
                    } else {
                        row_cells.push(Value::None);
                    }
                }
                break;
            }
            if b[pos] == d {
                let col = row_cells.len();
                if col < ncols {
                    row_cells.push(csv_cell(field, &mut interners[col]));
                } else {
                    row_cells.push(Value::None);
                }
                row_started = true;
                pos += 1;
            } else {
                if b[pos] == b'\r' && b.get(pos + 1) == Some(&b'\n') {
                    pos += 1;
                }
                pos += 1;
                if row_started || !field.is_empty() {
                    let col = row_cells.len();
                    if col < ncols {
                        row_cells.push(csv_cell(field, &mut interners[col]));
                    } else {
                        row_cells.push(Value::None);
                    }
                }
                break;
            }
        }
        if !row_cells.is_empty() {
            let mut dict = Dict::with_capacity(ncols);
            for (i, (hash, k)) in keys.iter().enumerate() {
                let v = if i < row_cells.len() {
                    std::mem::replace(&mut row_cells[i], Value::None)
                } else {
                    Value::None
                };
                dict.insert_hashed(*hash, k.clone(), v);
            }
            out.push(Value::Dict(dict));
        }
    }
    Ok(Value::list(out))
}

/// The reference CSV machine (any delimiter), one character at a time.
fn parse_csv_chars(s: &str, delim: char) -> RtResult<Vec<Vec<String>>> {
    let (mut rows, mut row, mut field) = (Vec::new(), Vec::new(), String::new());
    let (mut quoted, mut started) = (false, false);
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if quoted {
            if c == '"' {
                if it.peek() == Some(&'"') {
                    it.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
        } else if c == '"' && field.is_empty() {
            quoted = true;
            started = true;
        } else if c == delim {
            row.push(std::mem::take(&mut field));
            started = true;
        } else if c == '\n' || c == '\r' {
            if c == '\r' && it.peek() == Some(&'\n') {
                it.next();
            }
            if started || !field.is_empty() {
                row.push(std::mem::take(&mut field));
            }
            rows.push(std::mem::take(&mut row));
            started = false;
        } else {
            field.push(c);
            started = true;
        }
    }
    if quoted {
        return Err(io("csv: unterminated quoted field"));
    }
    if started || !field.is_empty() {
        row.push(field);
        rows.push(row);
    }
    Ok(rows)
}

fn dicts_value_owned(rows: Vec<Vec<String>>) -> RtResult<Value> {
    let mut it = rows.into_iter();
    let header = it.next().unwrap_or_default();
    let keys: Vec<(i64, Value)> = header
        .iter()
        .map(|h| {
            let k = Value::str(h);
            let hash = k.py_hash()?;
            Ok((hash, k))
        })
        .collect::<RtResult<Vec<_>>>()?;
    let rest: Vec<_> = it.collect();
    let mut strings: Vec<super::Interner<'_>> = keys.iter().map(|_| super::Interner::new()).collect();
    let mut out = Vec::with_capacity(rest.len());
    let distinct = keys
        .iter()
        .enumerate()
        .all(|(i, (_, a))| keys[..i].iter().all(|(_, b)| !a.py_eq(b)));
    if distinct && !keys.is_empty() {
        let shape = crate::dict::DictShape::from_distinct_strs(
            header.iter().map(|h| crate::Str::new(h)).collect(),
        );
        let ncols = shape.len();
        for r in rest.iter().filter(|r| !r.is_empty()) {
            let mut vals = Vec::with_capacity(ncols);
            for i in 0..ncols {
                vals.push(r.get(i).map_or(Value::None, |v| strings[i].get(v)));
            }
            out.push(Value::Dict(Dict::from_shape_vec(shape.clone(), vals)));
        }
        return Ok(Value::list(out));
    }
    for r in rest.iter().filter(|r| !r.is_empty()) {
        let mut d = Dict::with_capacity(keys.len());
        for (i, (hash, k)) in keys.iter().enumerate() {
            d.insert_hashed(*hash, k.clone(), r.get(i).map_or(Value::None, |v| strings[i].get(v)));
        }
        out.push(Value::Dict(d));
    }
    Ok(Value::list(out))
}
fn cell(v: &Value) -> String {
    if v.is_none() { String::new() } else { fmt::str(v) }
}
fn table(v: &Value) -> RtResult<Vec<Vec<String>>> {
    v.iter()?.map(|r| Ok(r.iter()?.map(|c| cell(&c)).collect())).collect()
}
fn write_csv(rows: &[Vec<String>], delim: char) -> String {
    let mut out = String::new();
    for r in rows {
        for (i, c) in r.iter().enumerate() {
            if i > 0 {
                out.push(delim);
            }
            if c.contains([delim, '"', '\n', '\r']) {
                out.push('"');
                out.push_str(&c.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(c);
            }
        }
        out.push('\n');
    }
    out
}

// ---- paths and glob ----
fn split_path(p: &str) -> (&str, &str) {
    match p.rfind('/') {
        Some(i) => {
            let dir = p[..=i].trim_end_matches('/');
            (if dir.is_empty() { &p[..=i] } else { dir }, &p[i + 1..])
        }
        None => ("", p),
    }
}
fn glob_segment(seg: &str) -> RtResult<regex::Regex> {
    let mut re = String::from("\\A");
    let mut it = seg.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '*' => re.push_str("[^/]*"),
            '?' => re.push_str("[^/]"),
            '[' => {
                let mut class = String::new();
                let mut closed = false;
                for c in it.by_ref() {
                    if c == ']' && !class.is_empty() {
                        closed = true;
                        break;
                    }
                    class.push(c);
                }
                if closed {
                    re.push('[');
                    re.push_str(&class.replacen('!', "^", (class.starts_with('!')) as usize).replace('\\', "\\\\"));
                    re.push(']');
                } else {
                    re.push_str("\\[");
                    re.push_str(&regex::escape(&class));
                }
            }
            c => re.push_str(&regex::escape(&c.to_string())),
        }
    }
    re.push_str("\\z");
    regex::Regex::new(&re).map_err(io)
}
fn glob(pattern: &str, recursive: bool) -> RtResult<Vec<String>> {
    let absolute = pattern.starts_with('/');
    let segs: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let mut out = Vec::new();
    let base = if absolute { "/".to_owned() } else { String::new() };
    glob_walk(&base, &segs, recursive, &mut out)?;
    out.sort();
    out.dedup();
    Ok(out)
}
fn glob_walk(base: &str, segs: &[&str], recursive: bool, out: &mut Vec<String>) -> RtResult<()> {
    let Some((seg, rest)) = segs.split_first() else {
        out.push(base.to_owned());
        return Ok(());
    };
    let join = |name: &str| if base.is_empty() || base.ends_with('/') { format!("{base}{name}") } else { format!("{base}/{name}") };
    let dir = if base.is_empty() { "." } else { base };
    if recursive && *seg == "**" {
        glob_walk(base, rest, recursive, out)?;
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if !name.starts_with('.') && e.path().is_dir() {
                    glob_walk(&join(&name), segs, recursive, out)?;
                }
            }
        }
        return Ok(());
    }
    if !seg.contains(['*', '?', '[']) {
        let p = join(seg);
        if std::path::Path::new(&p).exists() {
            glob_walk(&p, rest, recursive, out)?;
        }
        return Ok(());
    }
    let re = glob_segment(seg)?;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if re.is_match(&name) && (!name.starts_with('.') || seg.starts_with('.')) && (rest.is_empty() || e.path().is_dir()) {
                glob_walk(&join(&name), rest, recursive, out)?;
            }
        }
    }
    Ok(())
}

// ---- regex ----
fn regex_for(pattern: String) -> RtResult<regex::Regex> {
    static CACHE: OnceLock<Mutex<HashMap<String, regex::Regex>>> = OnceLock::new();
    // The regex crate reads the number of processors with the first pattern of the process:
    // host work, which must not count in the memory of the program that happens to be first.
    static WARM: std::sync::Once = std::sync::Once::new();
    WARM.call_once(|| crate::sandbox::outside(|| drop(regex::Regex::new(""))));
    if crate::sandbox::active() {
        return crate::sandbox::with_patterns(|c| cached_regex(c, &pattern)).expect("an active sandbox");
    }
    cached_regex(CACHE.get_or_init(Default::default), &pattern)
}
fn cached_regex(cache: &Mutex<HashMap<String, regex::Regex>>, pattern: &str) -> RtResult<regex::Regex> {
    let mut cache = cache.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(r) = cache.get(pattern) {
        return Ok(r.clone());
    }
    let r = regex::Regex::new(pattern).map_err(|e| io(format!("bad regex: {e}")))?;
    if cache.len() > 256 {
        cache.clear();
    }
    cache.insert(pattern.to_owned(), r.clone());
    Ok(r)
}
/// Python replacement syntax (`\1`, `\g<name>`, `\n`) to the regex crate's (`${1}`, `${name}`).
fn translate_replacement(r: &str) -> String {
    let mut out = String::new();
    let mut it = r.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '$' => out.push_str("$$"),
            '\\' => match it.next() {
                Some(d) if d.is_ascii_digit() => out.push_str(&format!("${{{d}}}")),
                Some('g') if it.peek() == Some(&'<') => {
                    it.next();
                    let name: String = it.by_ref().take_while(|&c| c != '>').collect();
                    out.push_str(&format!("${{{name}}}"));
                }
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some(o) => {
                    out.push('\\');
                    out.push(o);
                }
                None => out.push('\\'),
            },
            c => out.push(c),
        }
    }
    out
}

// ---- subprocess ----
fn run_process(a: &Args) -> RtResult<Value> {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    let cmd = a.req(0, "args")?;
    let shell = a.bool_kw("shell", false)?;
    let mut c = match cmd {
        Value::Str(s) if shell => {
            let mut c = Command::new("sh");
            c.arg("-c").arg(s.as_str());
            c
        }
        Value::Str(s) => Command::new(s.as_str()),
        _ => {
            let argv = strs(cmd)?;
            let (first, rest) = argv.split_first().ok_or_else(|| Fault::wrong_type("subprocess.run needs a command"))?;
            if shell {
                let mut c = Command::new("sh");
                c.arg("-c").arg(argv.join(" "));
                c
            } else {
                let mut c = Command::new(first);
                c.args(rest);
                c
            }
        }
    };
    if let Some(d) = opt_text(a, usize::MAX, "cwd")? {
        c.current_dir(d);
    }
    if let Some(Value::Dict(env)) = a.kw("env") {
        for (k, v) in env.iter() {
            c.env(fmt::str(k), fmt::str(v));
        }
    }
    let input = opt_text(a, usize::MAX, "input")?.map(str::to_owned);
    let timeout = a.kw("timeout").filter(|v| !v.is_none()).map(|v| number(v).map(|n| n.as_float())).transpose()?;
    c.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(io)?;
    let feeder = input.map(|s| {
        let mut stdin = child.stdin.take().unwrap();
        std::thread::spawn(move || {
            let _ = stdin.write_all(s.as_bytes());
        })
    });
    let drain = |mut r: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = r.read_to_end(&mut b);
            b
        })
    };
    let (out, err) = (drain(Box::new(child.stdout.take().unwrap())), drain(Box::new(child.stderr.take().unwrap())));
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().map_err(io)? {
            break s;
        }
        if timeout.is_some_and(|t| start.elapsed().as_secs_f64() > t) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io("subprocess.run timed out"));
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    if let Some(f) = feeder {
        let _ = f.join();
    }
    let lossy = |h: std::thread::JoinHandle<Vec<u8>>| Value::str(&String::from_utf8_lossy(&h.join().unwrap_or_default()));
    Ok(Value::Dict(Dict::from_pairs([
        (Value::str("returncode"), Value::Int(status.code().unwrap_or(-1) as i64)),
        (Value::str("stdout"), lossy(out)),
        (Value::str("stderr"), lossy(err)),
    ])?))
}

// ---- requests ----
#[cfg(not(target_arch = "wasm32"))]
fn pct(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
#[cfg(not(target_arch = "wasm32"))]
fn form(d: &Dict) -> String {
    d.iter().map(|(k, v)| format!("{}={}", pct(&fmt::str(k)), pct(&fmt::str(v)))).collect::<Vec<_>>().join("&")
}
#[cfg(target_arch = "wasm32")]
fn request(_method: &str, _a: &Args) -> RtResult<Value> {
    Err(io("requests needs a native build, not wasm"))
}
#[cfg(not(target_arch = "wasm32"))]
fn request(method: &str, a: &Args) -> RtResult<Value> {
    use std::io::Read;
    let mut url = text(a.req(0, "url")?)?.to_owned();
    if let Some(Value::Dict(p)) = a.kw("params") {
        url.push(if url.contains('?') { '&' } else { '?' });
        url.push_str(&form(p));
    }
    let timeout = a.float_opt(usize::MAX, "timeout", 30.0)?;
    let mut agent = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::try_from_secs_f64(timeout).map_err(|_| Fault::out_of_range("bad timeout"))?);
    // A sandbox that allow-lists hosts must not follow a redirect to a host it did not allow.
    if crate::sandbox::policy().is_some_and(|p| !p.network) {
        agent = agent.redirects(0);
    }
    let agent = agent.build();
    let mut req = agent.request(method, &url);
    let mut has_type = false;
    if let Some(Value::Dict(h)) = a.kw("headers") {
        for (k, v) in h.iter() {
            has_type |= fmt::str(k).eq_ignore_ascii_case("content-type");
            req = req.set(&fmt::str(k), &fmt::str(v));
        }
    }
    let body: Option<(Vec<u8>, &str)> = if let Some(j) = a.kw("json").filter(|v| !v.is_none()) {
        Some((json::dumps_default(j)?.into_bytes(), "application/json"))
    } else {
        match a.kw("data").filter(|v| !v.is_none()) {
            Some(Value::Dict(d)) => Some((form(d).into_bytes(), "application/x-www-form-urlencoded")),
            Some(v) => Some((text(v)?.as_bytes().to_vec(), "text/plain; charset=utf-8")),
            None => None,
        }
    };
    let result = match body {
        Some((bytes, kind)) => {
            if !has_type {
                req = req.set("Content-Type", kind);
            }
            req.send_bytes(&bytes)
        }
        None if matches!(method, "POST" | "PUT") => req.send_bytes(&[]),
        None => req.call(),
    };
    let res = match result {
        Ok(r) | Err(ureq::Error::Status(_, r)) => r,
        Err(e) => return Err(io(format!("{method} {url}: {e}"))),
    };
    let status = res.status() as i64;
    let mut names = res.headers_names();
    names.sort();
    let headers = Dict::from_pairs(names.iter().map(|n| (Value::str(&n.to_lowercase()), Value::str(res.header(n).unwrap_or("")))))?;
    let mut bytes = Vec::new();
    res.into_reader().take(64 << 20).read_to_end(&mut bytes).map_err(io)?;
    Ok(Value::Dict(Dict::from_pairs([
        (Value::str("status_code"), Value::Int(status)),
        (Value::str("ok"), Value::Bool(status < 400)),
        (Value::str("text"), Value::str(&String::from_utf8_lossy(&bytes))),
        (Value::str("headers"), Value::Dict(headers)),
        (Value::str("url"), Value::str(&url)),
    ])?))
}

/// Host-side HTTP GET for embedder tools (`potato code-mode` manifest tools). It does not
/// consult the sandbox: the caller allow-lists `url` first. Redirects are never followed and
/// the body is capped at `max_bytes`. Returns `(status, body)`.
#[cfg(not(target_arch = "wasm32"))]
pub fn http_get(url: &str, timeout: std::time::Duration, max_bytes: u64) -> RtResult<(i64, String)> {
    use std::io::Read;
    let agent = ureq::AgentBuilder::new().timeout(timeout).redirects(0).build();
    let res = match agent.get(url).call() {
        Ok(r) | Err(ureq::Error::Status(_, r)) => r,
        Err(e) => return Err(io(e)), // ureq names the URL
    };
    let status = res.status() as i64;
    let mut bytes = Vec::new();
    res.into_reader().take(max_bytes).read_to_end(&mut bytes).map_err(io)?;
    Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
}
#[cfg(target_arch = "wasm32")]
pub fn http_get(_url: &str, _timeout: std::time::Duration, _max_bytes: u64) -> RtResult<(i64, String)> {
    Err(io("HTTP needs a native build, not wasm"))
}

#[cfg(test)]
mod csv_tests {
    use super::*;

    /// Rows under distinct and repeated header names: as `insert` one key at a time gives.
    #[test]
    fn dict_rows_match_one_insert_at_a_time() {
        for text in ["a,b,c\n1,2,3\n4,5\n\n6,7,8,9\n", "a,b,a\nx,y,z\n1,2\n", "k\nv\n", "a,b\n", "", "a,b\n1,"] {
            let Value::List(rows) = parse_csv_dicts(text, ',').unwrap() else { panic!() };
            let parsed = parse_csv_chars(text, ',').unwrap();
            let header = parsed.first().cloned().unwrap_or_default();
            let want: Vec<Dict> = parsed[1.min(parsed.len())..]
                .iter()
                .filter(|r| !r.is_empty())
                .map(|r| {
                    let mut d = Dict::new();
                    for (i, h) in header.iter().enumerate() {
                        d.insert(Value::str(h), r.get(i).map_or(Value::None, |v| Value::str(v))).unwrap();
                    }
                    d
                })
                .collect();
            assert_eq!(rows.len(), want.len(), "{text:?}");
            for (got, want) in rows.as_slice().iter().zip(&want) {
                let Value::Dict(got) = got else { panic!() };
                assert!(got == want, "{text:?}: {got:?} != {want:?}");
                let order = |d: &Dict| d.iter().map(|(k, v)| format!("{k:?}={v:?}")).collect::<Vec<_>>();
                assert_eq!(order(got), order(want), "{text:?}");
            }
        }
    }

    #[test]
    fn csv_dicts_share_single_shape_and_sso7_fast_path() {
        let text = "order_id,region,status,qty,price\n\
                    0,north,paid,5,24.50\n\
                    1,central,refunded,2,99.99\r\n\
                    2,east,\"pending\",9,1.00\n\
                    3,west,paid,3,12.34\n";
        let Value::List(rows) = parse_csv_dicts(text, ',').unwrap() else { panic!() };
        assert_eq!(rows.len(), 4);
        let Value::Dict(first) = &rows.as_slice()[0] else { panic!() };
        let (shape0, _) = first.split_parts().expect("expected split dict");
        for row in rows.as_slice() {
            let Value::Dict(d) = row else { panic!() };
            let (sh, _) = d.split_parts().expect("expected split dict");
            assert!(std::rc::Rc::ptr_eq(shape0, sh), "all CSV rows must share ONE Rc<DictShape>");
        }
        // SSO-7 cells are inline; >7-byte cell "refunded" is heap & matches exact value.
        let Value::Str(r0_region) = first.get_str(&crate::Str::new("region")).unwrap() else { panic!() };
        assert!(r0_region.is_inline());
        assert_eq!(r0_region.as_str(), "north");
        let Value::Dict(row1) = &rows.as_slice()[1] else { panic!() };
        let Value::Str(r1_status) = row1.get_str(&crate::Str::new("status")).unwrap() else { panic!() };
        assert!(!r1_status.is_inline());
        assert_eq!(r1_status.as_str(), "refunded");
        let Value::Dict(row2) = &rows.as_slice()[2] else { panic!() };
        assert_eq!(row2.get_str(&crate::Str::new("status")).unwrap(), &Value::str("pending"));
    }

    #[test]
    fn fast_csv_matches_the_reference_machine() {
        let cases = [
            "", "a", "a,b\n1,2\n", "a,b\r\n1,2\r\n", "a,b\r1,2", "a,\n,b\n,\n", "\n\n", "x,y\n\n1,2",
            "\"q\",\"a,b\"\n\"he said \"\"hi\"\"\",z\n", "\"multi\nline\",x\n", "ab\"cd,e\n", "\"a\"bc,d", "\"\"\"\",x",
            "\"\",\"\"\n", "a,\"\"", "é,ü\n\"ß\",x", "1,2,", "a,b\n1", "\"unterminated", "a,\"b\nc",
        ];
        for delim in [',', ';', '\t', '|', 'é'] {
            for case in cases {
                let text = case.replace(',', &delim.to_string());
                let fast = parse_csv_rows(&text, delim).map(|v| {
                    let Value::List(rows) = v else { panic!() };
                    rows.as_slice()
                        .iter()
                        .map(|r| {
                            let Value::List(cols) = r else { panic!() };
                            cols.as_slice()
                                .iter()
                                .map(|c| {
                                    let Value::Str(s) = c else { panic!() };
                                    s.as_str().to_owned()
                                })
                                .collect::<Vec<_>>()
                        })
                        .collect::<Vec<_>>()
                });
                let reference = parse_csv_chars(&text, delim);
                assert_eq!(fast.as_ref().ok(), reference.as_ref().ok(), "{text:?} with {delim:?}");
                assert_eq!(fast.is_err(), reference.is_err(), "{text:?} with {delim:?}");
            }
        }
    }
}
