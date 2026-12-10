//! B1 plot helpers: terminal sparkline and bar chart (return `str`), SVG/PNG line plot (to file).
use super::{host::Host, number, text, Args, Runtime};
use crate::{fmt, Fault, RtResult, Value};

fn bad(m: impl std::fmt::Display) -> Fault {
    Fault::new("R218", m.to_string())
}
fn floats(v: &Value) -> RtResult<Vec<f64>> {
    v.iter()?.map(|x| number(&x).map(|n| n.as_float())).collect()
}
fn short(x: f64) -> String {
    if x == x.trunc() && x.abs() < 1e15 {
        format!("{}", x as i64)
    } else {
        let s = format!("{x:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

pub(crate) fn call<H: Host>(rt: &mut Runtime<H>, name: &str, a: &Args) -> RtResult<Value> {
    match name {
        "plot.sparkline" => {
            let ys = floats(a.req(0, "ys")?)?;
            let (lo, hi) = bounds(&ys);
            const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
            Ok(Value::str(&ys.iter().map(|y| {
                BARS[if hi > lo { (((y - lo) / (hi - lo)) * 7.0).round() as usize } else { 0 }]
            }).collect::<String>()))
        }
        "plot.bar" => {
            let data = a.req(0, "data")?;
            let width = a.int_opt(1, "width", 40)?.clamp(1, 500) as usize;
            let rows: Vec<(String, Value)> = match data {
                Value::Dict(d) => d.iter().map(|(k, v)| (fmt::str(k), v.clone())).collect(),
                _ => data.iter()?.enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
            };
            let vals = rows.iter().map(|(_, v)| number(v).map(|n| n.as_float())).collect::<RtResult<Vec<_>>>()?;
            let top = vals.iter().cloned().fold(0.0, f64::max);
            let label_w = rows.iter().map(|(l, _)| l.chars().count()).max().unwrap_or(0);
            // Every row is padded to the widest label and holds up to `width` 3-byte blocks.
            crate::sandbox::reserve(rows.len().saturating_mul(label_w.saturating_mul(4).saturating_add(width * 3 + 64)))?;
            const PART: [&str; 8] = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
            let mut out = Vec::new();
            for ((label, v), x) in rows.iter().zip(&vals) {
                let eighths = if top > 0.0 && *x > 0.0 { (x / top * width as f64 * 8.0).round() as usize } else { 0 };
                let bar = format!("{}{}", "█".repeat(eighths / 8), PART[eighths % 8]);
                out.push(format!("{label:>label_w$} │{bar} {}", fmt::str(v)));
            }
            Ok(Value::str(&out.join("\n")))
        }
        "plot.line" => {
            let ys = floats(a.req(0, "ys")?)?;
            let path = text(a.req(1, "path")?)?;
            let xs = match a.opt(2, "xs").filter(|v| !v.is_none()) {
                Some(v) => floats(v)?,
                None => (0..ys.len()).map(|i| i as f64).collect(),
            };
            if xs.len() != ys.len() || ys.is_empty() {
                return Err(Fault::wrong_type("plot.line needs equal, non-empty xs and ys"));
            }
            let title = a.text_kw("title", "")?;
            let w = a.int_opt(usize::MAX, "width", 640)?.clamp(100, 4000) as usize;
            let h = a.int_opt(usize::MAX, "height", 360)?.clamp(80, 4000) as usize;
            let lower = path.to_ascii_lowercase();
            if lower.ends_with(".svg") {
                // About 20 bytes of text per point (and the points' strings while they join).
                crate::sandbox::reserve(xs.len().saturating_mul(64).saturating_add(4096 + title.len() * 6))?;
                crate::sandbox::charge(xs.len() as u64)?;
                rt.host.write_file(path, &svg(&xs, &ys, title, w, h))?;
            } else if lower.ends_with(".png") {
                // The canvas, the filtered rows, the stored zlib stream, the IDAT chunk and the
                // file are all live at the end: reserve them before drawing anything.
                let canvas = w.saturating_mul(h).saturating_mul(3).saturating_add(h);
                crate::sandbox::reserve(canvas.saturating_mul(5))?;
                // Filtering, checksums and CRC touch every byte several times.
                crate::sandbox::charge((canvas / 16) as u64)?;
                rt.host.write_bytes(path, &png(&xs, &ys, w, h)?)?;
            } else {
                return Err(bad("plot.line writes .svg or .png files"));
            }
            Ok(Value::None)
        }
        _ => Err(Fault::wrong_type(format!("{name} is not implemented"))),
    }
}
fn bounds(v: &[f64]) -> (f64, f64) {
    let lo = v.iter().cloned().fold(f64::INFINITY, f64::min);
    let hi = v.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    if lo.is_finite() { (lo, hi) } else { (0.0, 0.0) }
}
/// Plot area (left, top, right, bottom) and the data-to-pixel maps.
struct Frame { l: f64, t: f64, r: f64, b: f64, x: (f64, f64), y: (f64, f64) }
impl Frame {
    fn new(xs: &[f64], ys: &[f64], w: usize, h: usize) -> Frame {
        let pad = |(lo, hi): (f64, f64)| if hi > lo { (lo, hi) } else { (lo - 1.0, hi + 1.0) };
        let (y0, y1) = pad(bounds(ys));
        let m = (y1 - y0) * 0.05;
        Frame { l: 56.0, t: 30.0, r: w as f64 - 16.0, b: h as f64 - 36.0, x: pad(bounds(xs)), y: (y0 - m, y1 + m) }
    }
    fn px(&self, x: f64) -> f64 { self.l + (x - self.x.0) / (self.x.1 - self.x.0) * (self.r - self.l) }
    fn py(&self, y: f64) -> f64 { self.b - (y - self.y.0) / (self.y.1 - self.y.0) * (self.b - self.t) }
}
fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
fn svg(xs: &[f64], ys: &[f64], title: &str, w: usize, h: usize) -> String {
    let f = Frame::new(xs, ys, w, h);
    let mut s = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\" font-family=\"sans-serif\" font-size=\"11\">\n<rect width=\"100%\" height=\"100%\" fill=\"#fff\"/>\n");
    if !title.is_empty() {
        s.push_str(&format!("<text x=\"{}\" y=\"18\" text-anchor=\"middle\" font-size=\"14\">{}</text>\n", w / 2, xml(title)));
    }
    for i in 0..=4 {
        let k = i as f64 / 4.0;
        let (yv, xv) = (f.y.0 + (f.y.1 - f.y.0) * k, f.x.0 + (f.x.1 - f.x.0) * k);
        let (py, px) = (f.py(yv), f.px(xv));
        s.push_str(&format!("<line x1=\"{:.1}\" y1=\"{py:.1}\" x2=\"{:.1}\" y2=\"{py:.1}\" stroke=\"#e5e5e5\"/>\n<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\" fill=\"#555\">{}</text>\n", f.l, f.r, f.l - 6.0, py + 4.0, short(yv)));
        s.push_str(&format!("<text x=\"{px:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"#555\">{}</text>\n", f.b + 16.0, short(xv)));
    }
    s.push_str(&format!("<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" fill=\"none\" stroke=\"#999\"/>\n", f.l, f.t, f.r - f.l, f.b - f.t));
    let pts = xs.iter().zip(ys).map(|(x, y)| format!("{:.2},{:.2}", f.px(*x), f.py(*y))).collect::<Vec<_>>().join(" ");
    s.push_str(&format!("<polyline points=\"{pts}\" fill=\"none\" stroke=\"#2a6fdb\" stroke-width=\"2\" stroke-linejoin=\"round\"/>\n</svg>\n"));
    s
}
fn png(xs: &[f64], ys: &[f64], w: usize, h: usize) -> RtResult<Vec<u8>> {
    let f = Frame::new(xs, ys, w, h);
    let mut img = vec![255u8; w * h * 3];
    let mut put = |x: i64, y: i64, c: [u8; 3]| {
        if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
            let i = (y as usize * w + x as usize) * 3;
            img[i..i + 3].copy_from_slice(&c);
        }
    };
    let mut line = |x0: f64, y0: f64, x1: f64, y1: f64, c: [u8; 3], thick: i64| -> RtResult<()> {
        let n = ((x1 - x0).abs().max((y1 - y0).abs()).ceil() as usize).max(1);
        // Long point lists draw many segments: each costs fuel by the pixels it touches.
        crate::sandbox::charge(((n + 1) as u64 * (thick * thick) as u64).div_ceil(4))?;
        for i in 0..=n {
            let t = i as f64 / n as f64;
            let (x, y) = ((x0 + (x1 - x0) * t).round() as i64, (y0 + (y1 - y0) * t).round() as i64);
            for dx in 0..thick {
                for dy in 0..thick {
                    put(x + dx - thick / 2, y + dy - thick / 2, c);
                }
            }
        }
        Ok(())
    };
    for i in 0..=4 {
        let k = i as f64 / 4.0;
        let (y, x) = (f.t + (f.b - f.t) * k, f.l + (f.r - f.l) * k);
        line(f.l, y, f.r, y, [229, 229, 229], 1)?;
        line(x, f.t, x, f.b, [229, 229, 229], 1)?;
    }
    for (x0, y0, x1, y1) in [(f.l, f.t, f.r, f.t), (f.l, f.b, f.r, f.b), (f.l, f.t, f.l, f.b), (f.r, f.t, f.r, f.b)] {
        line(x0, y0, x1, y1, [153, 153, 153], 1)?;
    }
    for p in xs.windows(2).zip(ys.windows(2)) {
        line(f.px(p.0[0]), f.py(p.1[0]), f.px(p.0[1]), f.py(p.1[1]), [42, 111, 219], 2)?;
    }
    if xs.len() == 1 {
        line(f.px(xs[0]), f.py(ys[0]), f.px(xs[0]), f.py(ys[0]), [42, 111, 219], 5)?;
    }
    // PNG: RGB, filter 0, zlib "stored" blocks (no compressor needed).
    let mut raw = Vec::with_capacity((w * 3 + 1) * h);
    for row in img.chunks(w * 3) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut z = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65535).peekable();
    while let Some(c) = chunks.next() {
        z.push(chunks.peek().is_none() as u8);
        z.extend_from_slice(&(c.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
        z.extend_from_slice(c);
    }
    let (mut s1, mut s2) = (1u32, 0u32);
    for b in &raw {
        s1 = (s1 + *b as u32) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    z.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    for (kind, data) in [(b"IHDR", ihdr), (b"IDAT", z), (b"IEND", vec![])] {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(&data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
    }
    Ok(out)
}
fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for b in data {
        crc ^= *b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { 0xEDB8_8320 ^ (crc >> 1) } else { crc >> 1 };
        }
    }
    !crc
}
