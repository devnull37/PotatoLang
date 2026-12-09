// ---- PotatoLang runtime for Rust (std only). You can skip this part. ----
use std::cell::RefCell;
use std::io::{BufRead, Write};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Debug)]
enum V {
    I(i64),
    F(f64),
    T(Rc<str>),
    B(bool),
    L(Rc<RefCell<Vec<V>>>),
    N,
}

static P_LINE: AtomicUsize = AtomicUsize::new(0);
fn p_set_line(n: usize) { P_LINE.store(n, Ordering::Relaxed); }
/// Back from a user function: problems belong to the caller's line again.
fn p_back(v: V, n: usize) -> V { p_set_line(n); v }

fn p_fail(msg: &str, hint: Option<&str>) -> ! {
    let _ = std::io::stdout().flush();
    let mut e = format!("🥔 Potato problem on line {} (while running)\n   {}\n", P_LINE.load(Ordering::Relaxed), msg);
    if let Some(h) = hint { e.push_str(&format!("   = hint: {}\n", h)); }
    eprint!("{}", e);
    std::process::exit(1);
}
fn p_err(msg: String) -> ! { p_fail(&msg, None) }
fn p_too_big() -> ! { p_fail("That number got too big for a potato.", Some("Whole numbers can go up to 9223372036854775807. Use a float (like 1.0) for bigger, rougher numbers.")) }
fn p_flt(f: f64) -> V { if f.is_finite() { V::F(f) } else { p_too_big() } }
fn p_ck(r: Option<i64>) -> V { match r { Some(n) => V::I(n), None => p_too_big() } }
fn p_text(s: &str) -> V { V::T(Rc::from(s)) }
fn p_textS(s: String) -> V { V::T(Rc::from(s)) }
fn p_list(v: Vec<V>) -> V { V::L(Rc::new(RefCell::new(v))) }
fn p_num(v: &V) -> Option<f64> { match v { V::I(n) => Some(*n as f64), V::F(f) => Some(*f), _ => None } }
fn p_isnum(v: &V) -> bool { matches!(v, V::I(_) | V::F(_)) }

fn p_fmt_float(f: f64) -> String {
    let a = f.abs();
    if a >= 1e16 || (a < 1e-4 && a != 0.0) {
        let s = format!("{:e}", f);
        return match s.find('e') { Some(i) if !s[i + 1..].starts_with('-') => format!("{}e+{}", &s[..i], &s[i + 1..]), _ => s };
    }
    if f.fract() == 0.0 { format!("{:.1}", f) } else { format!("{}", f) }
}
fn p_str(v: &V) -> String {
    match v {
        V::I(n) => n.to_string(),
        V::F(f) => p_fmt_float(*f),
        V::T(s) => s.to_string(),
        V::B(b) => b.to_string(),
        V::N => "nothing".to_string(),
        V::L(l) => format!("[{}]", l.borrow().iter().map(p_repr).collect::<Vec<_>>().join(", ")),
    }
}
fn p_repr(v: &V) -> String { match v { V::T(s) => format!("\"{}\"", s), o => p_str(o) } }
fn p_type(v: &V) -> &'static str { match v { V::I(_) => "int", V::F(_) => "float", V::T(_) => "text", V::B(_) => "truth", V::L(_) => "list", V::N => "nothing" } }
fn p_desc(v: &V) -> String {
    match v {
        V::I(_) | V::F(_) => format!("the number {}", p_str(v)),
        V::T(s) => format!("the text \"{}\"", s.chars().take(30).collect::<String>()),
        V::B(b) => b.to_string(),
        V::L(l) => { let n = l.borrow().len(); format!("a list of {} item{}", n, if n == 1 { "" } else { "s" }) }
        V::N => "nothing".to_string(),
    }
}
fn p_cat(parts: Vec<V>) -> V { p_textS(parts.iter().map(p_str).collect::<String>()) }
fn p_truth(v: &V) -> bool {
    match v { V::B(b) => *b, o => p_fail(&format!("This needs to be true or false, but it was {}.", p_desc(o)), Some("Compare it to something, like:  x > 0  or  name == \"Spud\"")) }
}
fn p_add(a: &V, b: &V) -> V {
    match (a, b) {
        (V::I(x), V::I(y)) => p_ck(x.checked_add(*y)),
        (V::T(_), _) | (_, V::T(_)) => p_textS(format!("{}{}", p_str(a), p_str(b))),
        (V::L(x), V::L(y)) => { let mut v = x.borrow().clone(); v.extend(y.borrow().iter().cloned()); p_list(v) }
        _ if p_isnum(a) && p_isnum(b) => p_flt(p_num(a).unwrap() + p_num(b).unwrap()),
        _ => p_err(format!("I can't add {} and {}.", p_desc(a), p_desc(b))),
    }
}
fn p_sub(a: &V, b: &V) -> V {
    match (a, b) {
        (V::I(x), V::I(y)) => p_ck(x.checked_sub(*y)),
        _ if p_isnum(a) && p_isnum(b) => p_flt(p_num(a).unwrap() - p_num(b).unwrap()),
        (V::T(_), _) => p_err(format!("I can't take {} away from {}.", p_desc(b), p_desc(a))),
        _ => p_err(format!("I can't subtract {} from {}.", p_desc(b), p_desc(a))),
    }
}
fn p_mul(a: &V, b: &V) -> V {
    match (a, b) {
        (V::I(x), V::I(y)) => p_ck(x.checked_mul(*y)),
        (V::T(s), V::I(n)) | (V::I(n), V::T(s)) => {
            if *n < 0 { p_err("I can't repeat text a negative number of times.".into()) }
            if (*n as u128) * (s.len() as u128) > 100_000_000 { p_err("That much repeated text would fill the whole potato field.".into()) }
            p_textS(s.repeat(*n as usize))
        }
        _ if p_isnum(a) && p_isnum(b) => p_flt(p_num(a).unwrap() * p_num(b).unwrap()),
        _ => p_err(format!("I can't multiply {} by {}.", p_desc(a), p_desc(b))),
    }
}
fn p_div(a: &V, b: &V) -> V {
    match (a, b) {
        (V::I(x), V::I(y)) => { if *y == 0 { p_fail("You divided by zero.", Some("No potato can be split into zero pieces.")) } p_ck(x.checked_div(*y)) }
        _ if p_isnum(a) && p_isnum(b) => { let d = p_num(b).unwrap(); if d == 0.0 { p_fail("You divided by zero.", Some("No potato can be split into zero pieces.")) } p_flt(p_num(a).unwrap() / d) }
        _ => p_err(format!("I can't divide {} by {}.", p_desc(a), p_desc(b))),
    }
}
fn p_mod(a: &V, b: &V) -> V {
    match (a, b) {
        (V::I(x), V::I(y)) => { if *y == 0 { p_err("You asked for the remainder after dividing by zero.".into()) } V::I(x.wrapping_rem(*y)) }
        _ if p_isnum(a) && p_isnum(b) => { let d = p_num(b).unwrap(); if d == 0.0 { p_err("You asked for the remainder after dividing by zero.".into()) } p_flt(p_num(a).unwrap() % d) }
        _ => p_err(format!("I can't do {} % {}.", p_desc(a), p_desc(b))),
    }
}
fn p_pow(a: &V, b: &V) -> V {
    match (a, b) {
        (V::I(x), V::I(y)) if *y >= 0 => {
            if *y > u32::MAX as i64 { return if *x == 0 || *x == 1 { V::I(*x) } else if *x == -1 { V::I(if y % 2 == 0 { 1 } else { -1 }) } else { p_too_big() }; }
            p_ck(x.checked_pow(*y as u32))
        }
        _ if p_isnum(a) && p_isnum(b) => { let r = p_num(a).unwrap().powf(p_num(b).unwrap()); if r.is_nan() { p_err("That power doesn't have a real answer.".into()) } p_flt(r) }
        _ => p_err(format!("I can't raise {} to the power of {}.", p_desc(a), p_desc(b))),
    }
}
fn p_neg(a: &V) -> V {
    match a { V::I(x) => p_ck(x.checked_neg()), V::F(f) => V::F(-f), o => p_err(format!("I can't put a minus sign in front of {}.", p_desc(o))) }
}
fn p_eq(a: &V, b: &V) -> bool {
    match (a, b) {
        (V::I(x), V::I(y)) => x == y,
        _ if p_isnum(a) && p_isnum(b) => p_num(a) == p_num(b),
        (V::T(x), V::T(y)) => x == y,
        (V::B(x), V::B(y)) => x == y,
        (V::N, V::N) => true,
        (V::L(x), V::L(y)) => Rc::ptr_eq(x, y) || { let (x, y) = (x.borrow(), y.borrow()); x.len() == y.len() && x.iter().zip(y.iter()).all(|(a, b)| p_eq(a, b)) },
        _ => false,
    }
}
fn p_order(a: &V, b: &V, op: &str) -> std::cmp::Ordering {
    match (a, b) {
        (V::I(x), V::I(y)) => x.cmp(y),
        _ if p_isnum(a) && p_isnum(b) => p_num(a).unwrap().partial_cmp(&p_num(b).unwrap()).unwrap_or(std::cmp::Ordering::Equal),
        (V::T(x), V::T(y)) => x.cmp(y),
        _ => p_err(format!("I can't compare {} with {} using '{}'.", p_desc(a), p_desc(b), op)),
    }
}
fn p_cmp(op: &str, a: &V, b: &V) -> V {
    use std::cmp::Ordering::*;
    let o = p_order(a, b, op);
    V::B(match op { "<" => o == Less, ">" => o == Greater, "<=" => o != Greater, _ => o != Less })
}
fn p_in(a: &V, b: &V) -> bool {
    match b {
        V::L(l) => l.borrow().iter().any(|x| p_eq(x, a)),
        V::T(t) => match a { V::T(s) => t.contains(&**s), o => p_err(format!("I can only look for text inside text, not {}.", p_desc(o))) },
        o => p_err(format!("I can't look inside {}. 'in' works with lists and text.", p_desc(o))),
    }
}
fn p_pos(len: usize, idx: &V, what: &str) -> usize {
    let i = match idx { V::I(i) => *i, o => p_err(format!("Positions have to be whole numbers, not {}.", p_desc(o))) };
    let r = if i < 0 { len as i64 + i } else { i };
    if r < 0 || r >= len as i64 {
        if len == 0 { p_err(format!("This {} is empty, so there is nothing at position {}.", what, i)) }
        p_fail(&format!("This {} only has {} item{}, so there is nothing at position {}.", what, len, if len == 1 { "" } else { "s" }, i),
            Some(&format!("Positions start at 0, so the last one is {}. You can also use -1 for the last one.", len - 1)))
    }
    r as usize
}
fn p_index(x: &V, i: &V) -> V {
    match x {
        V::L(l) => { let l = l.borrow(); l[p_pos(l.len(), i, "list")].clone() }
        V::T(t) => { let n = t.chars().count(); p_textS(t.chars().nth(p_pos(n, i, "text")).unwrap().to_string()) }
        o => p_err(format!("I can only use [ ] on lists and text, not on {}.", p_desc(o))),
    }
}
fn p_set_index(x: &V, i: &V, v: V) {
    match x {
        V::L(l) => { let n = l.borrow().len(); let p = p_pos(n, i, "list"); l.borrow_mut()[p] = v; }
        V::T(_) => p_fail("Text can't be changed one letter at a time.", Some("Build new text instead, for example with slice() and +.")),
        o => p_err(format!("I can only use [ ] on lists, not on {}.", p_desc(o))),
    }
}
fn p_add_to(cur: &V, v: V) -> V { match cur { V::L(l) => { l.borrow_mut().push(v); cur.clone() } _ => p_add(cur, &v) } }
fn p_remove_from(cur: &V, v: &V) {
    match cur {
        V::L(l) => {
            let pos = l.borrow().iter().position(|x| p_eq(x, v));
            match pos { Some(p) => { l.borrow_mut().remove(p); } None => p_err(format!("I can't remove {} because it isn't in the list.", p_desc(v))) }
        }
        o => p_err(format!("I can only remove things from lists, not from {}.", p_desc(o))),
    }
}
fn p_write(s: &str) { let mut o = std::io::stdout().lock(); let _ = o.write_all(s.as_bytes()); if !s.ends_with('\n') { let _ = o.flush(); } }
fn p_print(args: Vec<V>, style: u8) {
    let mut t = args.iter().map(p_str).collect::<Vec<_>>().join(" ");
    if style == 1 { t = t.to_uppercase() } else if style == 2 { t = t.to_lowercase() }
    if style != 3 { t.push('\n') }
    p_write(&t);
}
fn p_parse_number(s: &str) -> Option<V> {
    let t = s.trim();
    let body = t.strip_prefix('-').or_else(|| t.strip_prefix('+')).unwrap_or(t);
    if !body.is_empty() && body.chars().all(|c| c.is_ascii_digit()) { return t.parse::<i64>().ok().map(V::I); }
    let (mant, exp) = match body.find(['e', 'E']) { Some(i) => (&body[..i], Some(&body[i + 1..])), None => (body, None) };
    let parts: Vec<&str> = mant.split('.').collect();
    let mant_ok = match parts.len() {
        1 => !parts[0].is_empty() && parts[0].chars().all(|c| c.is_ascii_digit()),
        2 => (!parts[0].is_empty() || !parts[1].is_empty()) && parts[0].chars().all(|c| c.is_ascii_digit()) && parts[1].chars().all(|c| c.is_ascii_digit()),
        _ => false,
    };
    let exp_ok = match exp { None => true, Some(e) => { let e = e.strip_prefix('-').or_else(|| e.strip_prefix('+')).unwrap_or(e); !e.is_empty() && e.chars().all(|c| c.is_ascii_digit()) } };
    if mant_ok && exp_ok { let f: f64 = t.parse().ok()?; if f.is_finite() { return Some(V::F(f)); } }
    None
}
fn p_ask(number: bool, prompt: Option<&V>) -> V {
    let text = match prompt { Some(p) => p_str(p), None => String::new() };
    loop {
        p_write(&text);
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line).unwrap_or(0) == 0 { p_fail("The program asked for input, but there is no more.", Some("If you piped input in, add one more line. In the playground, use the input box.")) }
        let t = line.trim();
        if !number { return p_text(t); }
        match p_parse_number(t) { Some(v) => return v, None => p_write("🥔 That's not a number. Try again!\n") }
    }
}
fn p_sleep(v: &V) {
    let ms = match v { V::I(n) => (*n).max(0) as f64, V::F(f) => f.max(0.0), o => p_err(format!("'sleep' needs a number, not {}.", p_desc(o))) };
    let _ = std::io::stdout().flush();
    if std::env::var("POTATO_NO_SLEEP").map(|v| v == "1").unwrap_or(false) { return; }
    std::thread::sleep(std::time::Duration::from_millis(ms as u64));
}
fn p_exit(code: &V) -> ! {
    let c = match code { V::I(n) => *n as i32, o => p_err(format!("'exit' wants a whole number, but got {}.", p_desc(o))) };
    let _ = std::io::stdout().flush();
    std::process::exit(c)
}
thread_local! { static P_DEPTH: std::cell::Cell<usize> = std::cell::Cell::new(0); }
struct PDepth;
impl Drop for PDepth { fn drop(&mut self) { P_DEPTH.with(|d| d.set(d.get() - 1)); } }
fn p_enter(name: &str) -> PDepth {
    let n = P_DEPTH.with(|d| { d.set(d.get() + 1); d.get() });
    if n > 3000 { p_fail(&format!("'{}' went 3000 calls deep and I ran out of room.", name), Some("A function that calls itself needs an 'if' that makes it stop.")) }
    PDepth
}
fn p_undef(name: &str) -> ! { p_fail(&format!("There is no variable called '{}'.", name), Some(&format!("Make it first with:  var {} = ...", name))) }

thread_local! { static P_RNG: std::cell::Cell<u32> = std::cell::Cell::new(p_seed()); }
fn p_seed() -> u32 {
    let s: u64 = match std::env::var("POTATO_SEED").ok().and_then(|v| v.parse::<u64>().ok()) {
        Some(s) => s,
        None => (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(1)) ^ 0x5DEECE66D,
    };
    let x = (s as u32) ^ ((s >> 32) as u32);
    if x == 0 { 0x9E37_79B9 } else { x }
}
fn p_next() -> u32 { P_RNG.with(|r| { let mut x = r.get(); x ^= x << 13; x ^= x >> 17; x ^= x << 5; r.set(x); x }) }
fn p_rand(a: i64, b: i64) -> i64 { let span = (b as i128 - a as i128 + 1) as u128; (a as i128 + (p_next() as u128 % span) as i128) as i64 }

fn p_want_int(v: &V, f: &str) -> i64 { match v { V::I(n) => *n, o => p_err(format!("'{}' wants a whole number, but got {}.", f, p_desc(o))) } }
fn p_count(a: &V, b: &V) -> std::ops::Range<i64> {
    let a = p_want_int(a, "for");
    let b = p_want_int(b, "for");
    a..b
}
fn p_assert(ok: &V, src: &str) { if !p_truth(ok) { p_err(format!("This assert failed: {}", src)) } }
fn p_repeat(n: &V) -> i64 { match n { V::I(n) => (*n).max(0), o => p_err(format!("'repeat' needs a whole number of times, not {}.", p_desc(o))) } }
fn p_items(x: &V) -> Vec<V> {
    match x { V::L(l) => l.borrow().clone(), V::T(t) => t.chars().map(|c| p_textS(c.to_string())).collect(), o => p_err(format!("'for' needs a list or text, not {}.", p_desc(o))) }
}
const P_SPUD: &str = /*SPUD*/;
const P_VARIETIES: &[&str] = &/*VARIETIES*/;
const P_FACTS: &[&str] = &/*FACTS*/;
fn p_want_text<'a>(v: &'a V, f: &str) -> &'a str { match v { V::T(s) => s, o => p_err(format!("'{}' wants text, but got {}.", f, p_desc(o))) } }
fn p_want_list(v: &V, f: &str) -> Vec<V> { match v { V::L(l) => l.borrow().clone(), o => p_err(format!("'{}' wants a list, but got {}.", f, p_desc(o))) } }
fn p_to_int(f: f64) -> V { if f.is_finite() && f >= -9.223372036854776e18 && f < 9.223372036854776e18 { V::I(f as i64) } else { p_too_big() } }
fn p_slice_bounds(len: usize, from: i64, to: i64) -> (usize, usize) {
    let fix = |i: i64| -> usize { let r = if i < 0 { len as i64 + i } else { i }; r.clamp(0, len as i64) as usize };
    let (a, b) = (fix(from), fix(to));
    if a > b { (a, a) } else { (a, b) }
}
fn p_minmax(args: &[V], want_max: bool, f: &str) -> V {
    let items: Vec<V> = if args.len() == 1 { match &args[0] { V::L(l) => l.borrow().clone(), o => vec![o.clone()] } } else { args.to_vec() };
    if items.is_empty() { p_err(format!("'{}' needs at least one value, but the list is empty.", f)) }
    let mut best = items[0].clone();
    for x in &items[1..] { if let V::B(true) = p_cmp(if want_max { ">" } else { "<" }, x, &best) { best = x.clone(); } }
    best
}
fn p_builtin(name: &str, a: Vec<V>) -> V {
    match name {
        "len" => match &a[0] { V::L(l) => V::I(l.borrow().len() as i64), V::T(t) => V::I(t.chars().count() as i64), o => p_err(format!("'{}' works on lists and text, not {}.", name, p_desc(o))) },
        "upper" => p_textS(p_want_text(&a[0], name).to_uppercase()),
        "lower" => p_textS(p_want_text(&a[0], name).to_lowercase()),
        "trim" => p_text(p_want_text(&a[0], name).trim()),
        "peel" => p_text(p_want_text(&a[0], name).trim_matches(|c: char| c.is_whitespace() || c.is_ascii_punctuation())),
        "split" => {
            let t = p_want_text(&a[0], name);
            if a.len() == 1 { return p_list(t.split_whitespace().map(p_text).collect()); }
            let sep = p_want_text(&a[1], name);
            if sep.is_empty() { p_list(t.chars().map(|c| p_textS(c.to_string())).collect()) } else { p_list(t.split(sep).map(p_text).collect()) }
        }
        "join" | "mash" => { let xs = p_want_list(&a[0], name); let sep = if a.len() > 1 { p_want_text(&a[1], name).to_string() } else { String::new() }; p_textS(xs.iter().map(p_str).collect::<Vec<_>>().join(&sep)) }
        "contains" => V::B(p_in(&a[1], &a[0])),
        "replace" => p_textS(p_want_text(&a[0], name).replace(p_want_text(&a[1], name), p_want_text(&a[2], name))),
        "starts_with" => V::B(p_want_text(&a[0], name).starts_with(p_want_text(&a[1], name))),
        "ends_with" => V::B(p_want_text(&a[0], name).ends_with(p_want_text(&a[1], name))),
        "chars" => p_list(p_want_text(&a[0], name).chars().map(|c| p_textS(c.to_string())).collect()),
        "index_of" => match &a[0] {
            V::L(l) => V::I(l.borrow().iter().position(|x| p_eq(x, &a[1])).map(|p| p as i64).unwrap_or(-1)),
            V::T(t) => { let n = p_want_text(&a[1], name); V::I(match t.find(n) { Some(b) => t[..b].chars().count() as i64, None => -1 }) }
            o => p_err(format!("'index_of' works on lists and text, not {}.", p_desc(o))),
        },
        "slice" => {
            let from = p_want_int(&a[1], name);
            match &a[0] {
                V::L(l) => { let l = l.borrow(); let to = if a.len() > 2 { p_want_int(&a[2], name) } else { l.len() as i64 }; let (s, e) = p_slice_bounds(l.len(), from, to); p_list(l[s..e].to_vec()) }
                V::T(t) => { let cs: Vec<char> = t.chars().collect(); let to = if a.len() > 2 { p_want_int(&a[2], name) } else { cs.len() as i64 }; let (s, e) = p_slice_bounds(cs.len(), from, to); p_textS(cs[s..e].iter().collect()) }
                o => p_err(format!("'slice' works on lists and text, not {}.", p_desc(o))),
            }
        }
        "number" => match &a[0] { v @ (V::I(_) | V::F(_)) => v.clone(), V::T(t) => p_parse_number(t).unwrap_or_else(|| p_err(format!("I can't turn \"{}\" into a number.", t))), o => p_err(format!("I can't turn {} into a number.", p_desc(o))) },
        "int" => match &a[0] {
            V::I(n) => V::I(*n),
            V::F(f) => p_to_int(f.trunc()),
            V::T(t) => match p_parse_number(t) { Some(V::I(n)) => V::I(n), Some(V::F(f)) => p_to_int(f.trunc()), _ => p_err(format!("I can't turn \"{}\" into a whole number.", t)) },
            o => p_err(format!("I can't turn {} into a whole number.", p_desc(o))),
        },
        "float" => match &a[0] {
            V::I(n) => V::F(*n as f64),
            V::F(f) => V::F(*f),
            V::T(t) => match p_parse_number(t) { Some(v) => V::F(p_num(&v).unwrap()), None => p_err(format!("I can't turn \"{}\" into a number.", t)) },
            o => p_err(format!("I can't turn {} into a number.", p_desc(o))),
        },
        "text" => p_textS(p_str(&a[0])),
        "round" | "floor" | "ceil" => match &a[0] {
            V::I(n) => V::I(*n),
            V::F(f) => p_to_int(match name { "round" => f.round(), "floor" => f.floor(), _ => f.ceil() }),
            o => p_err(format!("'{}' wants a number, but got {}.", name, p_desc(o))),
        },
        "abs" => match &a[0] { V::I(n) => p_ck(n.checked_abs()), V::F(f) => V::F(f.abs()), o => p_err(format!("'abs' wants a number, but got {}.", p_desc(o))) },
        "sqrt" => { let f = p_num(&a[0]).unwrap_or_else(|| p_err(format!("'sqrt' wants a number, but got {}.", p_desc(&a[0])))); if f < 0.0 { p_err("Negative numbers don't have a real square root.".into()) } V::F(f.sqrt()) }
        "min" => p_minmax(&a, false, name),
        "max" => p_minmax(&a, true, name),
        "random" => {
            if a.is_empty() { return V::F(p_next() as f64 / 4294967296.0); }
            if a.len() == 1 { p_err("'random' wants two numbers (a smallest and a biggest), or none at all.".into()) }
            let (lo, hi) = (p_want_int(&a[0], name), p_want_int(&a[1], name));
            if lo > hi { p_err(format!("random({}, {}) is backwards: the first number has to be the smaller one.", lo, hi)) }
            V::I(p_rand(lo, hi))
        }
        "time" => V::I(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)),
        "range" => {
            let (lo, hi) = (p_want_int(&a[0], name), p_want_int(&a[1], name));
            let st = if a.len() > 2 { p_want_int(&a[2], name) } else { 1 };
            if st == 0 { p_err("range's step can't be 0.".into()) }
            let (l, h, s) = (lo as i128, hi as i128, st as i128);
            let n = (if s > 0 { (h - l + s - 1).div_euclid(s) } else { (l - h - s - 1).div_euclid(-s) }).max(0);
            if n > 10_000_000 { p_err("That range is too big. A potato sack only holds ten million things.".into()) }
            p_list((0..n).map(|k| V::I((l + k * s) as i64)).collect())
        }
        "ask" => p_ask(false, a.first()),
        "ask_num" => p_ask(true, a.first()),
        "sort" => {
            let mut xs = p_want_list(&a[0], name);
            if !(xs.iter().all(p_isnum) || xs.iter().all(|x| matches!(x, V::T(_)))) { p_err("'sort' needs a list of only numbers or only text.".into()) }
            xs.sort_by(|x, y| p_order(x, y, "<"));
            p_list(xs)
        }
        "reverse" => match &a[0] { V::L(l) => p_list(l.borrow().iter().rev().cloned().collect()), V::T(t) => p_textS(t.chars().rev().collect()), o => p_err(format!("'reverse' works on lists and text, not {}.", p_desc(o))) },
        "copy" => match &a[0] { V::L(l) => p_list(l.borrow().clone()), o => o.clone() },
        "pop" => match &a[0] { V::L(l) => l.borrow_mut().pop().unwrap_or_else(|| p_err("I can't pop from an empty list.".into())), o => p_err(format!("'pop' wants a list, but got {}.", p_desc(o))) },
        "pick" => { let xs = p_want_list(&a[0], name); if xs.is_empty() { p_err("I can't pick from an empty list.".into()) } xs[p_rand(0, xs.len() as i64 - 1) as usize].clone() }
        "shuffle" => { let mut xs = p_want_list(&a[0], name); let mut i = xs.len(); while i > 1 { i -= 1; let j = p_rand(0, i as i64) as usize; xs.swap(i, j); } p_list(xs) }
        "sum" => { let mut t = V::I(0); for x in p_want_list(&a[0], name) { if !p_isnum(&x) { p_err(format!("'sum' needs a list of numbers, but it has {} in it.", p_desc(&x))) } t = p_add(&t, &x); } t }
        "type_of" => p_text(p_type(&a[0])),
        "potato" => p_text(P_VARIETIES[p_rand(0, P_VARIETIES.len() as i64 - 1) as usize]),
        "potato_fact" => p_text(P_FACTS[p_rand(0, P_FACTS.len() as i64 - 1) as usize]),
        "spud" => p_text("🥔"),
        _ => p_err(format!("There is no function called '{}'.", name)),
    }
}
fn p_main(f: fn()) {
    let t = std::thread::Builder::new().stack_size(512 * 1024 * 1024).spawn(f).expect("could not start the potato thread");
    let ok = t.join().is_ok();
    let _ = std::io::stdout().flush();
    std::process::exit(if ok { 0 } else { 101 });
}
// ---- end of the PotatoLang runtime ----
