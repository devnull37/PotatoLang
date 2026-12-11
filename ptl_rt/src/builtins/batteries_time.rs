//! B1 date and time basics. A datetime is an ISO 8601 string in UTC (`2026-10-10T08:30:00`),
//! so it prints, sorts, compares and goes through JSON like any `str`.
use super::{host::Host, integer, number, text, Args, Runtime};
use crate::num::Number;
use crate::{Fault, RtResult, Value};

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

fn bad(m: impl std::fmt::Display) -> Fault {
    Fault::new("R218", m.to_string())
}
/// Days since 1970-01-01 of a proleptic Gregorian date.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m, d)
}
fn leap(y: i64) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}
fn month_len(y: i64, m: i64) -> i64 {
    [31, if leap(y) { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][(m - 1) as usize]
}

/// Microseconds since the epoch, split into fields.
struct Dt {
    y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64, us: i64,
}
impl Dt {
    fn from_micros(t: i64) -> Dt {
        let secs = t.div_euclid(1_000_000);
        let (y, mo, d) = civil_from_days(secs.div_euclid(86400));
        let r = secs.rem_euclid(86400);
        Dt { y, mo, d, h: r / 3600, mi: r % 3600 / 60, s: r % 60, us: t.rem_euclid(1_000_000) }
    }
    fn micros(&self) -> i64 {
        ((days_from_civil(self.y, self.mo, self.d) * 86400 + self.h * 3600 + self.mi * 60 + self.s) * 1_000_000) + self.us
    }
    fn weekday(&self) -> i64 {
        (days_from_civil(self.y, self.mo, self.d) + 3).rem_euclid(7)
    }
    fn yday(&self) -> i64 {
        days_from_civil(self.y, self.mo, self.d) - days_from_civil(self.y, 1, 1) + 1
    }
    fn iso(&self) -> String {
        let mut s = format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", self.y, self.mo, self.d, self.h, self.mi, self.s);
        if self.us != 0 {
            s.push_str(&format!(".{:06}", self.us));
        }
        s
    }
    fn valid(&self) -> bool {
        (1..=9999).contains(&self.y) && (1..=12).contains(&self.mo) && self.d >= 1 && self.d <= month_len(self.y, self.mo)
            && (0..24).contains(&self.h) && (0..60).contains(&self.mi) && (0..60).contains(&self.s)
    }
}
fn num(s: &str, at: &mut usize, max: usize) -> Option<i64> {
    let b = s.as_bytes();
    let start = *at;
    while *at < b.len() && *at - start < max && b[*at].is_ascii_digit() {
        *at += 1;
    }
    (*at > start).then(|| s[start..*at].parse().ok()).flatten()
}
fn parse_iso(s: &str) -> RtResult<Dt> {
    let fail = || bad(format!("invalid ISO datetime: {s:?}"));
    let t = s.trim();
    let mut at = 0;
    let y = num(t, &mut at, 4).filter(|_| at == 4).ok_or_else(fail)?;
    let field = |sep: u8, at: &mut usize| -> Option<i64> {
        (t.as_bytes().get(*at) == Some(&sep)).then(|| *at += 1)?;
        num(t, at, 2)
    };
    let mo = field(b'-', &mut at).ok_or_else(fail)?;
    let d = field(b'-', &mut at).ok_or_else(fail)?;
    let (mut h, mut mi, mut sec, mut us, mut off) = (0, 0, 0, 0, 0);
    if at < t.len() && matches!(t.as_bytes()[at], b'T' | b' ') {
        at += 1;
        h = num(t, &mut at, 2).ok_or_else(fail)?;
        mi = field(b':', &mut at).ok_or_else(fail)?;
        if t.as_bytes().get(at) == Some(&b':') {
            sec = field(b':', &mut at).ok_or_else(fail)?;
            if t.as_bytes().get(at) == Some(&b'.') {
                at += 1;
                let st = at;
                let f = num(t, &mut at, 9).ok_or_else(fail)?;
                us = (f as f64 * 10f64.powi(6 - (at - st) as i32)) as i64;
            }
        }
        match t.as_bytes().get(at) {
            Some(b'Z') => at += 1,
            Some(&c @ (b'+' | b'-')) => {
                at += 1;
                let oh = num(t, &mut at, 2).ok_or_else(fail)?;
                let om = if t.as_bytes().get(at) == Some(&b':') { field(b':', &mut at).ok_or_else(fail)? } else { num(t, &mut at, 2).unwrap_or(0) };
                off = (oh * 3600 + om * 60) * if c == b'+' { 1 } else { -1 };
            }
            _ => {}
        }
    }
    let dt = Dt { y, mo, d, h, mi, s: sec, us };
    if at != t.len() || !dt.valid() {
        return Err(fail());
    }
    Ok(Dt::from_micros(dt.micros() - off * 1_000_000))
}
fn format(dt: &Dt, fmt: &str) -> RtResult<String> {
    let mut out = String::new();
    let mut it = fmt.chars();
    while let Some(c) = it.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let h12 = if dt.h % 12 == 0 { 12 } else { dt.h % 12 };
        match it.next().ok_or_else(|| bad("strftime format ends with %"))? {
            'Y' => out.push_str(&format!("{:04}", dt.y)),
            'y' => out.push_str(&format!("{:02}", dt.y % 100)),
            'm' => out.push_str(&format!("{:02}", dt.mo)),
            'd' => out.push_str(&format!("{:02}", dt.d)),
            'e' => out.push_str(&format!("{:2}", dt.d)),
            'H' => out.push_str(&format!("{:02}", dt.h)),
            'I' => out.push_str(&format!("{h12:02}")),
            'M' => out.push_str(&format!("{:02}", dt.mi)),
            'S' => out.push_str(&format!("{:02}", dt.s)),
            'f' => out.push_str(&format!("{:06}", dt.us)),
            'p' => out.push_str(if dt.h < 12 { "AM" } else { "PM" }),
            'j' => out.push_str(&format!("{:03}", dt.yday())),
            'a' => out.push_str(&DAYS[dt.weekday() as usize][..3]),
            'A' => out.push_str(DAYS[dt.weekday() as usize]),
            'b' => out.push_str(&MONTHS[dt.mo as usize - 1][..3]),
            'B' => out.push_str(MONTHS[dt.mo as usize - 1]),
            'w' => out.push_str(&((dt.weekday() + 1) % 7).to_string()),
            'F' => out.push_str(&format!("{:04}-{:02}-{:02}", dt.y, dt.mo, dt.d)),
            'T' => out.push_str(&format!("{:02}:{:02}:{:02}", dt.h, dt.mi, dt.s)),
            's' => out.push_str(&dt.micros().div_euclid(1_000_000).to_string()),
            'z' => out.push_str("+0000"),
            'Z' => out.push_str("UTC"),
            '%' => out.push('%'),
            o => return Err(bad(format!("unsupported strftime directive %{o}"))),
        }
    }
    Ok(out)
}
fn parse(s: &str, fmt: &str) -> RtResult<Dt> {
    let fail = || bad(format!("time data {s:?} does not match format {fmt:?}"));
    let (mut y, mut mo, mut d, mut h, mut mi, mut sec, mut us, mut pm) = (1900, 1, 1, 0, 0, 0, 0, None);
    let mut at = 0;
    let mut f = fmt.chars();
    let name = |s: &str, at: &mut usize, names: &[&str], short: bool| -> Option<i64> {
        for (i, n) in names.iter().enumerate() {
            let n = if short { &n[..3] } else { n };
            if rest(s, *at).len() >= n.len() && rest(s, *at).get(..n.len()).unwrap_or("").eq_ignore_ascii_case(n) {
                *at += n.len();
                return Some(i as i64);
            }
        }
        None
    };
    while let Some(c) = f.next() {
        if c != '%' {
            if !rest(s, at).starts_with(c) {
                return Err(fail());
            }
            at += c.len_utf8();
            continue;
        }
        match f.next().ok_or_else(fail)? {
            'Y' => y = num(s, &mut at, 4).ok_or_else(fail)?,
            'y' => y = { let v = num(s, &mut at, 2).ok_or_else(fail)?; if v < 69 { 2000 + v } else { 1900 + v } },
            'm' => mo = num(s, &mut at, 2).ok_or_else(fail)?,
            'd' | 'e' => d = num(s, &mut at, 2).ok_or_else(fail)?,
            'H' | 'I' => h = num(s, &mut at, 2).ok_or_else(fail)?,
            'M' => mi = num(s, &mut at, 2).ok_or_else(fail)?,
            'S' => sec = num(s, &mut at, 2).ok_or_else(fail)?,
            'f' => {
                let st = at;
                let v = num(s, &mut at, 6).ok_or_else(fail)?;
                us = v * 10i64.pow(6 - (at - st) as u32);
            }
            'p' => {
                pm = Some(if rest(s, at).len() >= 2 && rest(s, at).get(..2).unwrap_or("").eq_ignore_ascii_case("pm") { true } else if rest(s, at).len() >= 2 && rest(s, at).get(..2).unwrap_or("").eq_ignore_ascii_case("am") { false } else { return Err(fail()) });
                at += 2;
            }
            'b' => mo = name(s, &mut at, &MONTHS, true).ok_or_else(fail)? + 1,
            'B' => mo = name(s, &mut at, &MONTHS, false).ok_or_else(fail)? + 1,
            'a' => { name(s, &mut at, &DAYS, true).ok_or_else(fail)?; }
            'A' => { name(s, &mut at, &DAYS, false).ok_or_else(fail)?; }
            'F' => { y = num(s, &mut at, 4).ok_or_else(fail)?; at += 1; mo = num(s, &mut at, 2).ok_or_else(fail)?; at += 1; d = num(s, &mut at, 2).ok_or_else(fail)?; }
            'T' => { h = num(s, &mut at, 2).ok_or_else(fail)?; at += 1; mi = num(s, &mut at, 2).ok_or_else(fail)?; at += 1; sec = num(s, &mut at, 2).ok_or_else(fail)?; }
            '%' => { if !rest(s, at).starts_with('%') { return Err(fail()); } at += 1; }
            o => return Err(bad(format!("unsupported strptime directive %{o}"))),
        }
        if at > s.len() {
            return Err(fail());
        }
    }
    if let Some(pm) = pm {
        h = h % 12 + if pm { 12 } else { 0 };
    }
    let dt = Dt { y, mo, d, h, mi, s: sec, us };
    if at != s.len() || !dt.valid() {
        return Err(fail());
    }
    Ok(dt)
}
fn rest(s: &str, at: usize) -> &str {
    s.get(at..).unwrap_or("")
}
fn micros_of(t: f64) -> RtResult<i64> {
    let us = (t * 1e6).round();
    if us.is_finite() && us.abs() < 2.5e17 { Ok(us as i64) } else { Err(Fault::out_of_range("timestamp out of range")) }
}
const DAY_US: i64 = 86_400_000_000;
fn overflow() -> Fault {
    Fault::out_of_range("date value out of range")
}
/// "YYYY-MM-DD" with nothing after it.
fn is_date(s: &str) -> bool {
    let t = s.trim();
    t.len() == 10 && t.as_bytes()[4] == b'-' && t.as_bytes()[7] == b'-'
}
fn date_text(dt: &Dt) -> String {
    format!("{:04}-{:02}-{:02}", dt.y, dt.mo, dt.d)
}
fn iso_arg(a: &Args, i: usize, k: &str) -> RtResult<Dt> {
    parse_iso(text(a.req(i, k)?)?)
}

pub(crate) fn call<H: Host>(rt: &mut Runtime<H>, name: &str, a: &Args) -> RtResult<Value> {
    Ok(match name {
        "time.strftime" => {
            let t = match a.opt(1, "t").filter(|v| !v.is_none()) {
                Some(v) => number(v)?.as_float(),
                None => rt.host.time()?,
            };
            Value::str(&format(&Dt::from_micros(micros_of(t)?), text(a.req(0, "format")?)?)?)
        }
        "datetime.now" | "datetime.utcnow" => {
            let t = micros_of(rt.host.time()?)?;
            Value::str(&Dt::from_micros(t - t.rem_euclid(1_000_000)).iso())
        }
        "datetime.today" => {
            let t = micros_of(rt.host.time()?)?;
            Value::str(&format(&Dt::from_micros(t), "%F")?)
        }
        "datetime.fromtimestamp" => Value::str(&Dt::from_micros(micros_of(number(a.req(0, "ts")?)?.as_float())?).iso()),
        "datetime.timestamp" => Value::Float(iso_arg(a, 0, "dt")?.micros() as f64 / 1e6),
        "datetime.fromisoformat" => Value::str(&iso_arg(a, 0, "s")?.iso()),
        "datetime.strftime" => Value::str(&format(&iso_arg(a, 0, "dt")?, text(a.req(1, "format")?)?)?),
        "datetime.strptime" => Value::str(&parse(text(a.req(0, "s")?)?, text(a.req(1, "format")?)?)?.iso()),
        "datetime.weekday" => Value::Int(iso_arg(a, 0, "dt")?.weekday()),
        "datetime.add" => {
            let dt = iso_arg(a, 0, "dt")?;
            let mut secs = 0.0;
            for (k, mul) in [("weeks", 604800.0), ("days", 86400.0), ("hours", 3600.0), ("minutes", 60.0), ("seconds", 1.0)] {
                if let Some(v) = a.kw(k) {
                    secs += number(v)?.as_float() * mul;
                }
            }
            Value::str(&Dt::from_micros(dt.micros() + micros_of(secs)?).iso())
        }
        "datetime.diff" => Value::Float((iso_arg(a, 0, "a")?.micros() - iso_arg(a, 1, "b")?.micros()) as f64 / 1e6),
        // Dates (ISO "YYYY-MM-DD" text) and the Python dialect's `timedelta` support.
        "datetime.date" => {
            let (y, m, d) = (integer(a.req(0, "year")?)?, integer(a.req(1, "month")?)?, integer(a.req(2, "day")?)?);
            let dt = Dt { y, mo: m, d, h: 0, mi: 0, s: 0, us: 0 };
            if !(1..=9999).contains(&y) {
                return Err(Fault::new("R213", format!("year {y} is out of range")));
            }
            if !(1..=12).contains(&m) {
                return Err(Fault::new("R213", "month must be in 1..12"));
            }
            if !dt.valid() {
                return Err(Fault::new("R213", "day is out of range for month"));
            }
            Value::str(&date_text(&dt))
        }
        "datetime.date_fromisoformat" => {
            let s = text(a.req(0, "s")?)?;
            let dt = parse_iso(s).ok().filter(|_| is_date(s)).ok_or_else(|| Fault::new("R213", format!("Invalid isoformat string: {s:?}")))?;
            Value::str(&date_text(&dt))
        }
        "datetime.isoformat" => {
            let s = text(a.req(0, "dt")?)?;
            let dt = parse_iso(s)?;
            Value::str(&if is_date(s) { date_text(&dt) } else { dt.iso() })
        }
        "datetime.year" => Value::Int(iso_arg(a, 0, "dt")?.y),
        "datetime.month" => Value::Int(iso_arg(a, 0, "dt")?.mo),
        "datetime.day" => Value::Int(iso_arg(a, 0, "dt")?.d),
        "datetime.hour" => Value::Int(iso_arg(a, 0, "dt")?.h),
        "datetime.minute" => Value::Int(iso_arg(a, 0, "dt")?.mi),
        "datetime.second" => Value::Int(iso_arg(a, 0, "dt")?.s),
        "datetime.microsecond" => Value::Int(iso_arg(a, 0, "dt")?.us),
        "datetime.isoweekday" => Value::Int(iso_arg(a, 0, "dt")?.weekday() + 1),
        "datetime.toordinal" => {
            let dt = iso_arg(a, 0, "dt")?;
            Value::Int(days_from_civil(dt.y, dt.mo, dt.d) + 719_163)
        }
        "datetime.shift" => {
            let s = text(a.req(0, "dt")?)?;
            let dt = parse_iso(s)?;
            let us = integer(a.req(1, "micros")?)?;
            let out = if is_date(s) {
                // date + timedelta uses the span's whole days (Python's `td.days`).
                let days = days_from_civil(dt.y, dt.mo, dt.d).checked_add(us.div_euclid(DAY_US)).ok_or_else(overflow)?;
                Dt::from_micros(days.checked_mul(DAY_US).ok_or_else(overflow)?)
            } else {
                Dt::from_micros(dt.micros().checked_add(us).ok_or_else(overflow)?)
            };
            if !(1..=9999).contains(&out.y) {
                return Err(overflow());
            }
            Value::str(&if is_date(s) { date_text(&out) } else { out.iso() })
        }
        "datetime.diff_us" => Value::Int(iso_arg(a, 0, "a")?.micros() - iso_arg(a, 1, "b")?.micros()),
        "datetime.td_micros" => {
            const UNITS: [(&str, i128); 7] = [("days", 86_400_000_000), ("seconds", 1_000_000), ("microseconds", 1), ("milliseconds", 1_000), ("minutes", 60_000_000), ("hours", 3_600_000_000), ("weeks", 604_800_000_000)];
            let (mut exact, mut float, mut any_float) = (0i128, 0f64, false);
            for (i, (k, unit)) in UNITS.iter().enumerate() {
                match a.opt(i, k).filter(|v| !v.is_none()).map(number).transpose()? {
                    Some(Number::Int(n)) => exact += n as i128 * unit,
                    Some(Number::Float(f)) => {
                        any_float = true;
                        float += f * *unit as f64;
                    }
                    None => {}
                }
            }
            let total = if any_float {
                let t = exact as f64 + float;
                if !t.is_finite() {
                    return Err(overflow());
                }
                t.round_ties_even() as i128
            } else {
                exact
            };
            if total.abs() >= 999_999_999 * DAY_US as i128 + DAY_US as i128 {
                return Err(Fault::out_of_range("days must be in -999999999..999999999"));
            }
            Value::Int(total as i64)
        }
        "datetime.td_parts" => {
            let us = integer(a.req(0, "micros")?)?;
            let rem = us.rem_euclid(DAY_US);
            Value::tuple(vec![Value::Int(us.div_euclid(DAY_US)), Value::Int(rem / 1_000_000), Value::Int(rem % 1_000_000)])
        }
        _ => return Err(Fault::wrong_type(format!("{name} is not implemented"))),
    })
}
