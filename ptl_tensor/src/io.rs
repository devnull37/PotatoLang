//! Data I/O: NumPy `.npy` (read/write) and numeric CSV (read).

use crate::dtype::DType;
use crate::error::{bail, ErrorKind, Result, TensorError};
use crate::shape::numel;
use crate::storage::{ABuf, Storage};
use crate::tensor::Tensor;
use std::path::Path;

const MAGIC: &[u8] = b"\x93NUMPY";

fn ok<T>(v: T) -> Result<T> {
    Ok(v)
}

fn parse_err(msg: impl Into<String>) -> TensorError {
    TensorError::new(ErrorKind::Parse, msg)
}

/// Load a `.npy` file. Supported dtypes: `f4 f8 i4 i8 b1` natively; `i1 i2
/// u1 u2` load as i32 and `u4` as i64; `u8` loads as i64 (range-checked);
/// `f2` is not supported. Fortran order is converted to C order.
pub fn load_npy(path: impl AsRef<Path>) -> Result<Tensor> {
    let path = path.as_ref();
    let bytes = std::fs::read(path).map_err(|e| TensorError::new(ErrorKind::Io, format!("{}: {}", path.display(), e)))?;
    read_npy(&bytes)
}

/// Parse `.npy` bytes.
pub fn read_npy(bytes: &[u8]) -> Result<Tensor> {
    if bytes.len() < 10 || &bytes[..6] != MAGIC {
        return Err(parse_err("not a .npy file (bad magic)"));
    }
    let major = bytes[6];
    let (hlen, start) = match major {
        1 => (u16::from_le_bytes([bytes[8], bytes[9]]) as usize, 10),
        2 | 3 => {
            if bytes.len() < 12 {
                return Err(parse_err("truncated .npy header"));
            }
            (u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize, 12)
        }
        v => return Err(parse_err(format!("unsupported .npy version {v}"))),
    };
    if bytes.len() < start + hlen {
        return Err(parse_err("truncated .npy header"));
    }
    let header = std::str::from_utf8(&bytes[start..start + hlen]).map_err(|_| parse_err("header is not UTF-8"))?;
    let descr = dict_str(header, "descr").ok_or_else(|| parse_err("header has no 'descr'"))?;
    let fortran = dict_raw(header, "fortran_order").map(|v| v.starts_with("True")).unwrap_or(false);
    let shape = dict_shape(header)?;
    let data = &bytes[start + hlen..];
    let n = numel(&shape);

    let (endian, kind) = descr.split_at(1);
    if endian == ">" && !kind.ends_with('1') {
        bail!(Parse, "big-endian .npy ('{}') is not supported", descr)
    }
    let need = |size: usize| -> Result<()> {
        if data.len() < n * size {
            bail!(Parse, ".npy data too short: need {} bytes, have {}", n * size, data.len())
        }
        Ok(())
    };
    macro_rules! read_as {
        ($src:ty, $size:expr, $dst:ty, $conv:expr) => {{
            need($size)?;
            let mut b = ABuf::<$dst>::zeroed(n);
            for (i, c) in data[..n * $size].chunks_exact($size).enumerate() {
                let v = <$src>::from_le_bytes(c.try_into().unwrap());
                b[i] = ($conv)(v)?;
            }
            b
        }};
    }
    let storage = match kind {
        "f4" => Storage::F32(read_as!(f32, 4, f32, ok)),
        "f8" => Storage::F64(read_as!(f64, 8, f64, ok)),
        "i4" => Storage::I32(read_as!(i32, 4, i32, ok)),
        "i8" => Storage::I64(read_as!(i64, 8, i64, ok)),
        "u8" => Storage::I64(read_as!(u64, 8, i64, |v: u64| i64::try_from(v).map_err(|_| parse_err(format!("value {v} does not fit in i64"))))),
        "i2" => Storage::I32(read_as!(i16, 2, i32, |v: i16| ok(v as i32))),
        "i1" => Storage::I32(read_as!(i8, 1, i32, |v: i8| ok(v as i32))),
        "u1" => Storage::I32(read_as!(u8, 1, i32, |v: u8| ok(v as i32))),
        "u2" => Storage::I32(read_as!(u16, 2, i32, |v: u16| ok(v as i32))),
        "u4" => Storage::I64(read_as!(u32, 4, i64, |v: u32| ok(v as i64))),
        "b1" => Storage::Bool(read_as!(u8, 1, bool, |v: u8| ok(v != 0))),
        _ => bail!(Parse, "unsupported .npy dtype '{}'", descr),
    };
    if fortran && shape.len() > 1 {
        let rev: Vec<usize> = shape.iter().rev().copied().collect();
        let t = Tensor::from_storage(storage, rev);
        let perm: Vec<usize> = (0..shape.len()).rev().collect();
        Ok(t.permute(&perm)?.detach().contiguous())
    } else {
        Ok(Tensor::from_storage(storage, shape))
    }
}

fn dict_raw<'a>(header: &'a str, key: &str) -> Option<&'a str> {
    let pat_s = format!("'{key}'");
    let pat_d = format!("\"{key}\"");
    let i = header.find(&pat_s).map(|i| i + pat_s.len()).or_else(|| header.find(&pat_d).map(|i| i + pat_d.len()))?;
    let rest = header[i..].trim_start();
    let rest = rest.strip_prefix(':')?;
    Some(rest.trim_start())
}

fn dict_str(header: &str, key: &str) -> Option<String> {
    let rest = dict_raw(header, key)?;
    let q = rest.chars().next()?;
    if q != '\'' && q != '"' {
        return None;
    }
    let end = rest[1..].find(q)?;
    Some(rest[1..1 + end].to_string())
}

fn dict_shape(header: &str) -> Result<Vec<usize>> {
    let rest = dict_raw(header, "shape").ok_or_else(|| parse_err("header has no 'shape'"))?;
    let rest = rest.strip_prefix('(').ok_or_else(|| parse_err("bad shape tuple"))?;
    let end = rest.find(')').ok_or_else(|| parse_err("bad shape tuple"))?;
    rest[..end]
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches('L').parse::<usize>().map_err(|_| parse_err(format!("bad shape entry '{s}'"))))
        .collect()
}

/// Serialise a tensor to `.npy` bytes (format version 1.0, C order).
pub fn write_npy(t: &Tensor) -> Vec<u8> {
    let descr = match t.dtype() {
        DType::F32 => "<f4",
        DType::F64 => "<f8",
        DType::I32 => "<i4",
        DType::I64 => "<i8",
        DType::Bool => "|b1",
    };
    let shape = match t.ndim() {
        0 => "()".to_string(),
        1 => format!("({},)", t.shape()[0]),
        _ => format!("({})", t.shape().iter().map(|d| d.to_string()).collect::<Vec<_>>().join(", ")),
    };
    let mut header = format!("{{'descr': '{descr}', 'fortran_order': False, 'shape': {shape}, }}");
    let total = MAGIC.len() + 4 + header.len() + 1;
    let pad = (64 - total % 64) % 64;
    header.push_str(&" ".repeat(pad));
    header.push('\n');
    let mut out = Vec::with_capacity(10 + header.len() + t.numel() * t.dtype().size_of());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&[1, 0]);
    out.extend_from_slice(&(header.len() as u16).to_le_bytes());
    out.extend_from_slice(header.as_bytes());
    let c = t.contiguous();
    match t.dtype() {
        DType::F32 => c.contig_slice::<f32>().iter().for_each(|v| out.extend_from_slice(&v.to_le_bytes())),
        DType::F64 => c.contig_slice::<f64>().iter().for_each(|v| out.extend_from_slice(&v.to_le_bytes())),
        DType::I32 => c.contig_slice::<i32>().iter().for_each(|v| out.extend_from_slice(&v.to_le_bytes())),
        DType::I64 => c.contig_slice::<i64>().iter().for_each(|v| out.extend_from_slice(&v.to_le_bytes())),
        DType::Bool => c.contig_slice::<bool>().iter().for_each(|&v| out.push(v as u8)),
    }
    out
}

/// Save a tensor as `.npy`.
pub fn save_npy(path: impl AsRef<Path>, t: &Tensor) -> Result<()> {
    let path = path.as_ref();
    std::fs::write(path, write_npy(t)).map_err(|e| TensorError::new(ErrorKind::Io, format!("{}: {}", path.display(), e)))
}

/// CSV reading options.
#[derive(Clone, Debug)]
pub struct CsvOptions {
    /// Field separator (default `,`).
    pub delimiter: char,
    /// `Some(true)`: skip the first row; `Some(false)`: no header;
    /// `None` (default): skip the first row if any field is not a number.
    pub header: Option<bool>,
    /// Output dtype (default f32).
    pub dtype: DType,
}

impl Default for CsvOptions {
    fn default() -> Self {
        CsvOptions { delimiter: ',', header: None, dtype: DType::F32 }
    }
}

/// Load a numeric CSV file as a 2-D f32 tensor `(rows, cols)` (header auto-detected).
pub fn load_csv(path: impl AsRef<Path>) -> Result<Tensor> {
    load_csv_with(path, &CsvOptions::default())
}

pub fn load_csv_with(path: impl AsRef<Path>, opts: &CsvOptions) -> Result<Tensor> {
    let path = path.as_ref();
    let text = std::fs::read_to_string(path).map_err(|e| TensorError::new(ErrorKind::Io, format!("{}: {}", path.display(), e)))?;
    parse_csv(&text, opts)
}

/// Parse numeric CSV text. Empty lines are skipped; `nan`/`inf` are accepted.
pub fn parse_csv(text: &str, opts: &CsvOptions) -> Result<Tensor> {
    let mut lines = text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()).peekable();
    let parse_row = |l: &str| -> std::result::Result<Vec<f64>, String> {
        l.split(opts.delimiter)
            .map(|f| {
                let f = f.trim().trim_matches('"');
                f.parse::<f64>().map_err(|_| f.to_string())
            })
            .collect()
    };
    let skip = match opts.header {
        Some(h) => h,
        None => lines.peek().map(|(_, l)| parse_row(l).is_err()).unwrap_or(false),
    };
    if skip {
        lines.next();
    }
    let mut cols = None;
    let mut vals = Vec::new();
    let mut rows = 0;
    for (ln, l) in lines {
        let row = parse_row(l).map_err(|f| parse_err(format!("line {}: '{}' is not a number", ln + 1, f)))?;
        match cols {
            None => cols = Some(row.len()),
            Some(c) if c != row.len() => bail!(Parse, "line {}: {} fields, expected {}", ln + 1, row.len(), c),
            _ => {}
        }
        vals.extend(row);
        rows += 1;
    }
    let cols = cols.unwrap_or(0);
    let t = Tensor::from_vec(vals, &[rows, cols])?;
    t.cast(opts.dtype)
}
