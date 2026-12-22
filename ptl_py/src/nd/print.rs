//! `str` and `repr` of arrays and scalars, after numpy's arrayprint.
use super::*;
use crate::ops::repr_str;

struct Opts { precision: usize, suppress: bool, threshold: usize, edge: usize, width: usize, formatter: Val, sign: char, mode: Mode }
#[derive(Clone, Copy, PartialEq, Default)]
enum Mode { #[default] MaxPrec, Equal, Fixed, Unique }
/// `numpy._printoptions`: [precision, suppress, threshold, edgeitems, linewidth, formatter, sign, floatmode].
fn options(vm: &mut Vm) -> R<Opts> {
    let v = np_global(vm, "_printoptions")?;
    let mut o = Opts { precision: 8, suppress: false, threshold: 1000, edge: 3, width: 75, formatter: Val::None, sign: '-', mode: Mode::MaxPrec };
    if let Val::List(l) = &v {
        let x = l.v.borrow().clone();
        if x.len() == 8 {
            o.formatter = x[5].clone();
            o.sign = x[6].as_str().and_then(|t| t.s.chars().next()).unwrap_or('-');
            o.mode = match x[7].as_str().map(|t| &*t.s) { Some("fixed") => Mode::Fixed, Some("unique") => Mode::Unique, Some("maxprec_equal") => Mode::Equal, _ => Mode::MaxPrec };
            o.precision = vm.index(&x[0])?.clamp(0, 100) as usize;
            o.suppress = vm.truth(&x[1])?;
            o.threshold = vm.index(&x[2])?.max(0) as usize;
            o.edge = vm.index(&x[3])?.clamp(0, 1 << 30) as usize;
            o.width = vm.index(&x[4])?.clamp(0, 1 << 30) as usize;
        }
    }
    Ok(o)
}

/// Integer part and fraction digits of a finite number in positional notation, at most `precision` of the latter.
fn positional(x: f64, single: bool, precision: usize, mode: Mode) -> (String, String) {
    let split = |s: String| match s.split_once('.') { Some((a, b)) => (a.to_string(), b.to_string()), None => (s, String::new()) };
    if mode == Mode::Fixed { return split(if single { format!("{:.precision$}", x as f32) } else { format!("{x:.precision$}") }) }
    let (i, f) = split(if single { format!("{}", x as f32) } else { format!("{x}") });
    if f.len() <= precision || mode == Mode::Unique { return (i, f) }
    let (i, f) = split(format!("{x:.precision$}"));
    (i, f.trim_end_matches('0').to_string())
}
/// Mantissa integer part, mantissa fraction and exponent of `{:e}` output.
fn split_exp(s: &str) -> (String, String, i32) {
    let (m, e) = s.split_once('e').unwrap_or((s, "0"));
    let (i, f) = m.split_once('.').unwrap_or((m, ""));
    (i.to_string(), f.to_string(), e.parse().unwrap_or(0))
}
fn shortest_exp(x: f64, single: bool) -> (String, String, i32) { split_exp(&if single { format!("{:e}", x as f32) } else { format!("{x:e}") }) }

#[derive(Default)]
struct FloatFmt { exp: bool, left: usize, right: usize, precision: usize, exp_size: usize, single: bool, sign: char, mode: Mode }
/// Put the sign character numpy was asked for before a number that has no `-`.
fn signed(mut s: String, x: f64, sign: char) -> String {
    if sign != '-' && !x.is_sign_negative() { s.insert(0, sign) }
    s
}
impl FloatFmt {
    fn new(vals: &[f64], single: bool, plus: bool, o: &Opts) -> FloatFmt {
        // a space is kept for the sign only when no number here has one
        let sign = if plus { '+' } else if o.sign == ' ' && vals.iter().any(|x| x.is_finite() && x.is_sign_negative()) { '-' } else { o.sign };
        let mut f = FloatFmt { single, sign, precision: o.precision, mode: o.mode, ..Default::default() };
        let (mut lo, mut hi) = (f64::INFINITY, 0.0f64);
        for x in vals { if x.is_finite() && *x != 0.0 { lo = lo.min(x.abs()); hi = hi.max(x.abs()) } }
        let cutoff = if single { 1e6 } else { 1e8 };
        if hi > 0.0 && (hi >= cutoff || (!o.suppress && (lo < 0.0001 || hi / lo > 1000.0))) { f.exp = true }
        if f.exp {
            let (mut left, mut frac, mut es) = (0, 0, 2);
            for &x in vals.iter().filter(|x| x.is_finite()) {
                let (i, mut d, mut e) = shortest_exp(x, single);
                if (d.len() > o.precision && o.mode != Mode::Unique) || o.mode == Mode::Fixed {
                    let t = split_exp(&format!("{:.*e}", o.precision, x));
                    d = if o.mode == Mode::Fixed { t.1 } else { t.1.trim_end_matches('0').to_string() };
                    e = t.2;
                }
                left = left.max(signed(i, x, sign).len());
                frac = frac.max(d.len());
                es = es.max(e.unsigned_abs().to_string().len());
            }
            f.left = left;
            f.precision = frac;
            f.exp_size = es;
            f.right = es + 2 + frac;
        } else {
            for &x in vals.iter().filter(|x| x.is_finite()) {
                let (i, d) = positional(x, single, o.precision, o.mode);
                f.left = f.left.max(signed(i, x, sign).len());
                f.right = f.right.max(d.len());
            }
            // every number then shows as many digits as the longest one
            if o.mode == Mode::Equal { f.mode = Mode::Fixed; f.precision = f.right }
        }
        if vals.iter().any(|x| !x.is_finite()) {
            let neginf = sign != '-' || vals.iter().any(|x| *x == f64::NEG_INFINITY);
            let offset = f.right + 1;
            f.left = f.left.max(3usize.saturating_sub(offset)).max((3 + neginf as usize).saturating_sub(offset));
        }
        f
    }
    fn format(&self, x: f64) -> String {
        if !x.is_finite() {
            let mut t = if x.is_nan() { "nan".to_string() } else if x < 0.0 { "-inf".to_string() } else { "inf".to_string() };
            if self.sign == '+' && !t.starts_with('-') { t.insert(0, '+') }
            return format!("{t:>w$}", w = self.left + self.right + 1);
        }
        if self.exp {
            let (i, d, e) = split_exp(&format!("{:.*e}", self.precision, if self.single { (x as f32) as f64 } else { x }));
            let i = signed(i, x, self.sign);
            let es = if e < 0 { '-' } else { '+' };
            format!("{i:>l$}.{d}e{es}{:0>w$}", e.unsigned_abs(), l = self.left, w = self.exp_size)
        } else {
            let (i, d) = positional(x, self.single, self.precision, self.mode);
            let i = signed(i, x, self.sign);
            format!("{i:>l$}.{d:<r$}", l = self.left, r = self.right)
        }
    }
}

enum Fmt { Float(FloatFmt), Complex(FloatFmt, FloatFmt), Int(usize, char), Bool(bool), Repr, Custom(Val, Dt) }

/// The user's `formatter=` entry for this dtype.
fn custom(vm: &mut Vm, dt: Dt, table: &Val) -> R<Option<Val>> {
    if table.is_none() { return Ok(None) }
    let keys: &[&str] = match dt.kind() { Kind::B => &["bool", "all"], Kind::I | Kind::U => &["int", "int_kind", "all"], Kind::F => &["float", "float_kind", "all"], Kind::C => &["complexfloat", "complex_kind", "all"], Kind::S => &["numpystr", "str_kind", "all"], Kind::O => &["object", "all"] };
    let n = vm.sym("get");
    let get = vm.getattr(table, n)?;
    for k in keys { let f = vm.call(&get, &[Val::str(k)], NO_KW)?; if !f.is_none() { return Ok(Some(f)) } }
    Ok(None)
}

fn int_text(d: &Data, i: usize) -> String {
    match d { Data::U64(v) => v.get(i).map_or_else(String::new, |x| x.to_string()), _ => match data_val(d, i) { Val::Int(n) => n.to_string(), _ => String::new() } }
}
fn formatter(vm: &mut Vm, dt: Dt, scalar: bool, d: &Data, o: &Opts) -> R<Fmt> {
    let n = d.len();
    vm.tick(n as u64 + 1)?;
    vm.room(n * 16)?;
    if let Some(f) = custom(vm, dt, &o.formatter)? { return Ok(Fmt::Custom(f, dt)) }
    Ok(match d {
        Data::F32(v) => Fmt::Float(FloatFmt::new(&v.iter().map(|x| *x as f64).collect::<Vec<_>>(), true, false, o)),
        Data::F64(v) => Fmt::Float(FloatFmt::new(v, false, false, o)),
        Data::C128(v) => {
            let re: Vec<f64> = v.iter().map(|x| x.0).collect();
            let im: Vec<f64> = v.iter().map(|x| x.1).collect();
            Fmt::Complex(FloatFmt::new(&re, false, false, o), FloatFmt::new(&im, false, true, o))
        }
        Data::Bool(_) => Fmt::Bool(scalar),
        Data::Str(_) | Data::Obj(_) => Fmt::Repr,
        _ => {
            let neg = (0..n).any(|i| int_text(d, i).starts_with('-'));
            let w = (0..n).map(|i| { let t = int_text(d, i); t.len() + (!t.starts_with('-') && (o.sign == '+' || o.sign == ' ' && !neg)) as usize }).max().unwrap_or(0);
            Fmt::Int(w, if o.sign == '+' { '+' } else { '-' })
        }
    })
}
fn word(vm: &mut Vm, f: &Fmt, d: &Data, i: usize) -> R<String> {
    Ok(match (f, d) {
        (Fmt::Float(f), Data::F64(v)) => f.format(v.get(i).copied().unwrap_or(0.0)),
        (Fmt::Float(f), Data::F32(v)) => f.format(v.get(i).copied().unwrap_or(0.0) as f64),
        (Fmt::Complex(r, m), Data::C128(v)) => {
            let x = v.get(i).copied().unwrap_or((0.0, 0.0));
            let mut t = m.format(x.1);
            let at = t.trim_end().len();
            t.insert(at, 'j');
            r.format(x.0) + &t
        }
        (Fmt::Int(w, sign), _) => { let mut t = int_text(d, i); if *sign == '+' && !t.starts_with('-') { t.insert(0, '+') } format!("{t:>w$}") }
        (Fmt::Custom(f, dt), _) => { let x = data_val(d, i); let x = mk_scalar(vm, *dt, x)?; let r = vm.call(f, &[x], NO_KW)?; vm.str(&r)?.s.to_string() }
        (Fmt::Bool(scalar), Data::Bool(v)) => { let b = v.get(i).copied().unwrap_or(false); if b { if *scalar { "True".into() } else { " True".into() } } else { "False".into() } }
        (Fmt::Repr, Data::Str(v)) => repr_str(v.get(i).map_or("", |x| x)),
        (Fmt::Repr, _) => { let v = data_val(d, i); let r = vm.repr(&v)?; if matches!(v, Val::List(_)) { format!("list({r})") } else { r.to_string() } }
        _ => String::new(),
    })
}

/// The buffer positions whose values decide the column format.
fn shown(a: &Nd, axis: usize, off: isize, edge: usize, summary: bool, out: &mut Vec<usize>) {
    if axis == a.ndim() { out.push(off.max(0) as usize); return }
    let n = a.shape[axis];
    let cut = summary && n > edge.saturating_mul(2);
    for i in (0..if cut { edge } else { n }).chain(if cut { n - edge..n } else { 0..0 }) {
        shown(a, axis + 1, off + i as isize * a.strides[axis], edge, summary, out);
    }
}
struct Layout<'a> { a: &'a Nd, data: &'a Data, fmt: Fmt, edge: usize, summary: bool, sep: &'a str, used: usize }
fn extend(s: &mut String, line: &mut String, word: &str, width: usize, prefix: usize, indent: &str) {
    let len = line.chars().count();
    if len + word.chars().count() > width && len > prefix {
        s.push_str(line.trim_end());
        s.push('\n');
        line.clear();
        line.push_str(indent);
    }
    line.push_str(word);
}
impl Layout<'_> {
    fn element(&mut self, vm: &mut Vm, off: isize) -> R<String> {
        vm.tick(1)?;
        let w = word(vm, &self.fmt, self.data, off.max(0) as usize)?;
        self.used += w.len() + 2;
        if self.used > 1 << 16 { vm.room(self.used.saturating_mul(2))?; self.used = 0 }
        Ok(w)
    }
    fn array(&mut self, vm: &mut Vm, axis: usize, off: isize, indent: &str, width: usize) -> R<String> {
        let axes_left = self.a.ndim() - axis;
        if axes_left == 0 { return self.element(vm, off) }
        let next_indent = format!("{indent} ");
        let next_width = width.saturating_sub(1);
        let n = self.a.shape[axis];
        let stride = self.a.strides[axis];
        let cut = self.summary && n > self.edge.saturating_mul(2);
        let (lead, trail) = if cut { (self.edge, self.edge) } else { (0, n) };
        let mut s = String::new();
        if axes_left == 1 {
            let elem_width = width.saturating_sub(self.sep.trim_end().len().max(1));
            let mut line = indent.to_string();
            let p = indent.len();
            for i in 0..lead {
                let w = self.element(vm, off + i as isize * stride)?;
                extend(&mut s, &mut line, &w, elem_width, p, indent);
                line.push_str(self.sep);
            }
            if cut { extend(&mut s, &mut line, "...", elem_width, p, indent); line.push_str(self.sep) }
            for i in (1..=trail).rev() {
                let w = self.element(vm, off + (n - i) as isize * stride)?;
                extend(&mut s, &mut line, &w, elem_width, p, indent);
                if i > 1 { line.push_str(self.sep) }
            }
            s.push_str(&line);
        } else {
            let line_sep = format!("{}{}", self.sep.trim_end(), "\n".repeat(axes_left - 1));
            for i in 0..lead {
                let w = self.array(vm, axis + 1, off + i as isize * stride, &next_indent, next_width)?;
                s.push_str(indent); s.push_str(&w); s.push_str(&line_sep);
            }
            if cut { s.push_str(indent); s.push_str("..."); s.push_str(&line_sep) }
            for i in (1..=trail).rev() {
                let w = self.array(vm, axis + 1, off + (n - i) as isize * stride, &next_indent, next_width)?;
                s.push_str(indent); s.push_str(&w);
                if i > 1 { s.push_str(&line_sep) }
            }
        }
        let body = if s.len() >= indent.len() { &s[indent.len()..] } else { "" };
        Ok(format!("[{body}]"))
    }
}
fn render(vm: &mut Vm, a: &Nd, o: &Opts, sep: &str, indent: &str, width: usize) -> R<String> {
    let size = a.size();
    if size == 0 { return Ok("[]".into()) }
    let summary = size > o.threshold;
    let mut ix = Vec::new();
    if summary {
        let shown_count = a.shape.iter().fold(1usize, |p, &n| p.saturating_mul(n.min(o.edge.saturating_mul(2))));
        budget(vm, Dt::I64, shown_count)?;
        shown(a, 0, a.offset as isize, o.edge, true, &mut ix);
    } else {
        budget(vm, Dt::I64, size)?;
        ix.extend(a.offsets());
    }
    // the formatter keeps the text of each element it shows
    vm.room(ix.len().saturating_mul(96))?;
    let sample = a.buf.borrow().gather(ix.into_iter());
    let fmt = formatter(vm, a.dt, a.ndim() == 0, &sample, o)?;
    // object reprs and formatters run Python code, so they work on a copy of the buffer
    let buf = a.buf.clone();
    let copy;
    let guard = buf.borrow();
    let data: &Data = if a.dt == Dt::Obj || matches!(fmt, Fmt::Custom(..)) { copy = guard.clone(); drop(guard); &copy } else { &guard };
    let mut l = Layout { a, data, fmt, edge: o.edge, summary, sep, used: 0 };
    l.array(vm, 0, a.offset as isize, indent, width)
}

/// `np.array2string` with its own separator.
pub fn array_format(vm: &mut Vm, a: &Nd, sep: &str, prefix: usize, suffix: usize) -> R<String> {
    let o = options(vm)?;
    let indent = " ".repeat(prefix.min(1 << 16) + 1);
    vm.nested(|vm| render(vm, a, &o, sep, &indent, o.width.saturating_sub(suffix)))
}
pub fn array_text(vm: &mut Vm, a: &Nd, is_str: bool) -> R<String> {
    let o = options(vm)?;
    if is_str {
        if a.ndim() == 0 { let d = a.data(vm)?; return scalar_str(vm, a.dt, &data_val(&d, 0)) }
        return vm.nested(|vm| render(vm, a, &o, " ", " ", o.width));
    }
    let body = vm.nested(|vm| render(vm, a, &o, ", ", "       ", o.width.saturating_sub(1)))?;
    let size = a.size();
    let mut extras = vec![];
    if (size == 0 && a.shape != [0]) || size > o.threshold { extras.push(format!("shape={}", shape_repr(&a.shape))) }
    if !matches!(a.dt, Dt::F64 | Dt::C128 | Dt::I64 | Dt::Bool) || size == 0 {
        extras.push(match a.dt { Dt::Str(_) => format!("dtype='{}'", a.dt.name()), d => format!("dtype={}", d.name()) });
    }
    if extras.is_empty() { return Ok(format!("array({body})")) }
    let head = format!("array({body},");
    let extra = extras.join(", ") + ")";
    let last = head.len() - head.rfind('\n').map_or(0, |i| i + 1);
    let spacer = if last + extra.len() + 1 > o.width { "\n      " } else { " " };
    Ok(head + spacer + &extra)
}

/// A float32 as numpy's scalar prints it.
fn single_repr(x: f32) -> String {
    if x.is_nan() { return "nan".into() }
    if x.is_infinite() { return if x < 0.0 { "-inf".into() } else { "inf".into() } }
    let m = x.abs();
    if m == 0.0 || (m >= 1e-4 && m < 1e6) {
        let t = format!("{x}");
        if t.contains('.') { t } else { t + ".0" }
    } else {
        let (i, f, e) = split_exp(&format!("{x:e}"));
        let dot = if f.is_empty() { "" } else { "." };
        format!("{i}{dot}{f}e{}{:02}", if e < 0 { '-' } else { '+' }, e.unsigned_abs())
    }
}
/// `str(x)` for a numpy scalar of dtype `dt` holding `v`.
pub fn scalar_str(vm: &mut Vm, dt: Dt, v: &Val) -> R<String> {
    Ok(match (dt, v) {
        (Dt::F32, Val::Float(f)) => single_repr(f.get() as f32),
        (Dt::F64, Val::Float(f)) => numfmt::float_repr(f.get()),
        _ => vm.str(v)?.s.to_string(),
    })
}
/// `repr(x)` for a numpy scalar.
pub fn scalar_repr(vm: &mut Vm, dt: Dt, v: &Val) -> R<String> {
    Ok(match dt {
        Dt::Bool => if vm.truth(v)? { "np.True_".into() } else { "np.False_".into() },
        Dt::Str(_) => format!("np.str_({})", vm.repr(v)?),
        Dt::C128 => { let t = vm.repr(v)?; format!("np.complex128({})", t.trim_start_matches('(').trim_end_matches(')')) }
        Dt::Obj => vm.repr(v)?.to_string(),
        d => format!("np.{}({})", d.name(), scalar_str(vm, d, v)?),
    })
}
pub fn dtype_text(d: Dt, is_str: bool) -> String {
    if is_str { return d.name() }
    match d { Dt::Obj => "dtype('O')".into(), d => format!("dtype('{}')", d.name()) }
}
