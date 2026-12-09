//! A small JSON parser and a JSON Schema checker for the subset that `schemas/` uses (zero
//! dependencies, like the rest of potato). Unknown keywords make the checker fail loudly, so a
//! schema can not silently use something this file does not check.

use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    /// Keys in document order (so duplicate keys can be caught).
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(kv) => kv.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    fn type_name(&self) -> &'static str {
        match self {
            Json::Null => "null",
            Json::Bool(_) => "boolean",
            Json::Num(n) if n.fract() == 0.0 => "integer",
            Json::Num(_) => "number",
            Json::Str(_) => "string",
            Json::Arr(_) => "array",
            Json::Obj(_) => "object",
        }
    }
}

pub fn parse(text: &str) -> Result<Json, String> {
    let mut p = P {
        s: text.as_bytes(),
        i: 0,
    };
    p.ws();
    let v = p.value()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(format!("trailing text at byte {}", p.i));
    }
    Ok(v)
}

struct P<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> P<'a> {
    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\n' | b'\r' | b'\t') {
            self.i += 1;
        }
    }
    fn eat(&mut self, b: u8) -> Result<(), String> {
        if self.s.get(self.i) == Some(&b) {
            self.i += 1;
            Ok(())
        } else {
            Err(format!("expected '{}' at byte {}", b as char, self.i))
        }
    }
    fn value(&mut self) -> Result<Json, String> {
        match self.s.get(self.i) {
            Some(b'{') => {
                self.i += 1;
                let mut kv: Vec<(String, Json)> = Vec::new();
                self.ws();
                if self.s.get(self.i) == Some(&b'}') {
                    self.i += 1;
                    return Ok(Json::Obj(kv));
                }
                loop {
                    self.ws();
                    let k = self.string()?;
                    if kv.iter().any(|(x, _)| *x == k) {
                        return Err(format!("duplicate key {k}"));
                    }
                    self.ws();
                    self.eat(b':')?;
                    self.ws();
                    let v = self.value()?;
                    kv.push((k, v));
                    self.ws();
                    if self.s.get(self.i) == Some(&b',') {
                        self.i += 1;
                        continue;
                    }
                    self.eat(b'}')?;
                    return Ok(Json::Obj(kv));
                }
            }
            Some(b'[') => {
                self.i += 1;
                let mut v = Vec::new();
                self.ws();
                if self.s.get(self.i) == Some(&b']') {
                    self.i += 1;
                    return Ok(Json::Arr(v));
                }
                loop {
                    self.ws();
                    v.push(self.value()?);
                    self.ws();
                    if self.s.get(self.i) == Some(&b',') {
                        self.i += 1;
                        continue;
                    }
                    self.eat(b']')?;
                    return Ok(Json::Arr(v));
                }
            }
            Some(b'"') => Ok(Json::Str(self.string()?)),
            Some(b't') => self.word("true", Json::Bool(true)),
            Some(b'f') => self.word("false", Json::Bool(false)),
            Some(b'n') => self.word("null", Json::Null),
            Some(c) if *c == b'-' || c.is_ascii_digit() => {
                let start = self.i;
                while self.i < self.s.len()
                    && matches!(
                        self.s[self.i],
                        b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'
                    )
                {
                    self.i += 1;
                }
                let t = std::str::from_utf8(&self.s[start..self.i]).unwrap();
                t.parse()
                    .map(Json::Num)
                    .map_err(|_| format!("bad number {t}"))
            }
            _ => Err(format!("unexpected byte at {}", self.i)),
        }
    }
    fn word(&mut self, w: &str, v: Json) -> Result<Json, String> {
        if self.s[self.i..].starts_with(w.as_bytes()) {
            self.i += w.len();
            Ok(v)
        } else {
            Err(format!("bad literal at byte {}", self.i))
        }
    }
    fn string(&mut self) -> Result<String, String> {
        self.eat(b'"')?;
        let mut out = String::new();
        loop {
            let c = *self.s.get(self.i).ok_or("unterminated string")?;
            self.i += 1;
            match c {
                b'"' => return Ok(out),
                b'\\' => {
                    let e = *self.s.get(self.i).ok_or("bad escape")?;
                    self.i += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'u' => {
                            let h = std::str::from_utf8(&self.s[self.i..self.i + 4])
                                .map_err(|_| "bad \\u")?;
                            self.i += 4;
                            out.push(
                                char::from_u32(u32::from_str_radix(h, 16).map_err(|_| "bad \\u")?)
                                    .ok_or("bad \\u")?,
                            );
                        }
                        _ => return Err("bad escape".into()),
                    }
                }
                c if c < 0x20 => return Err("raw control character in string".into()),
                _ => {
                    // Copy one UTF-8 sequence.
                    let start = self.i - 1;
                    let len = match c {
                        0x00..=0x7f => 1,
                        0xc0..=0xdf => 2,
                        0xe0..=0xef => 3,
                        _ => 4,
                    };
                    self.i = start + len;
                    out.push_str(
                        std::str::from_utf8(&self.s[start..self.i]).map_err(|_| "bad utf-8")?,
                    );
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Schemas

/// Every schema file in a directory, by file name.
pub struct Schemas {
    files: BTreeMap<String, Json>,
    /// Checks for the `pattern` strings the schemas use (no regex engine here).
    patterns: Vec<(String, fn(&str) -> bool)>,
}

impl Schemas {
    pub fn load(dir: &Path, patterns: Vec<(String, fn(&str) -> bool)>) -> Schemas {
        let mut files = BTreeMap::new();
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.extension().map(|x| x == "json").unwrap_or(false) {
                let name = p.file_name().unwrap().to_string_lossy().to_string();
                let text = std::fs::read_to_string(&p).unwrap();
                files.insert(
                    name.clone(),
                    parse(&text).unwrap_or_else(|e| panic!("{name}: {e}")),
                );
            }
        }
        Schemas { files, patterns }
    }

    pub fn names(&self) -> Vec<&str> {
        self.files.keys().map(|s| s.as_str()).collect()
    }

    /// Validate `doc` against `reference` (`file.json` or `file.json#/$defs/name`).
    pub fn validate(&self, reference: &str, doc: &Json) -> Result<(), String> {
        let (file, schema) = self.resolve("", reference)?;
        self.check(&file, schema, doc, "$")
    }

    fn resolve<'s>(&'s self, base: &str, reference: &str) -> Result<(String, &'s Json), String> {
        let (file, frag) = match reference.split_once('#') {
            Some((f, frag)) => (if f.is_empty() { base } else { f }, frag),
            None => (reference, ""),
        };
        let mut node = self
            .files
            .get(file)
            .ok_or_else(|| format!("no schema file {file}"))?;
        for part in frag.split('/').filter(|p| !p.is_empty()) {
            node = node
                .get(part)
                .ok_or_else(|| format!("bad $ref {reference}"))?;
        }
        Ok((file.to_string(), node))
    }

    fn check(&self, file: &str, schema: &Json, doc: &Json, path: &str) -> Result<(), String> {
        let Json::Obj(kv) = schema else {
            return Err(format!("{path}: schema is not an object"));
        };
        for (k, v) in kv {
            match k.as_str() {
                "$schema" | "$id" | "title" | "description" | "$defs" => {}
                "$ref" => {
                    let (f, s) = self.resolve(file, v.as_str().unwrap())?;
                    self.check(&f, s, doc, path)?;
                }
                "type" => {
                    let want: Vec<&str> = match v {
                        Json::Str(s) => vec![s.as_str()],
                        Json::Arr(a) => a.iter().map(|x| x.as_str().unwrap()).collect(),
                        _ => return Err("bad type".into()),
                    };
                    let got = doc.type_name();
                    let ok = want
                        .iter()
                        .any(|w| *w == got || (*w == "number" && got == "integer"));
                    if !ok {
                        return Err(format!("{path}: expected {want:?}, found {got}"));
                    }
                }
                "enum" => {
                    let Json::Arr(opts) = v else {
                        return Err("bad enum".into());
                    };
                    if !opts.contains(doc) {
                        return Err(format!("{path}: {doc:?} is not one of {opts:?}"));
                    }
                }
                "const" => {
                    if v != doc {
                        return Err(format!("{path}: expected {v:?}, found {doc:?}"));
                    }
                }
                "required" => {
                    let Json::Arr(names) = v else {
                        return Err("bad required".into());
                    };
                    if let Json::Obj(_) = doc {
                        for n in names {
                            let n = n.as_str().unwrap();
                            if doc.get(n).is_none() {
                                return Err(format!("{path}: missing field {n}"));
                            }
                        }
                    }
                }
                "properties" => {
                    if let Json::Obj(fields) = doc {
                        for (fk, fv) in fields {
                            if let Some(s) = v.get(fk) {
                                self.check(file, s, fv, &format!("{path}.{fk}"))?;
                            }
                        }
                    }
                }
                "additionalProperties" => {
                    if let Json::Obj(fields) = doc {
                        let props = schema.get("properties");
                        for (fk, fv) in fields {
                            if props.and_then(|p| p.get(fk)).is_some() {
                                continue;
                            }
                            match v {
                                Json::Bool(false) => {
                                    return Err(format!("{path}: unknown field {fk}"))
                                }
                                Json::Bool(true) => {}
                                s => self.check(file, s, fv, &format!("{path}.{fk}"))?,
                            }
                        }
                    }
                }
                "items" => {
                    if let Json::Arr(items) = doc {
                        for (i, it) in items.iter().enumerate() {
                            self.check(file, v, it, &format!("{path}[{i}]"))?;
                        }
                    }
                }
                "oneOf" => {
                    let Json::Arr(opts) = v else {
                        return Err("bad oneOf".into());
                    };
                    let errs: Vec<String> = opts
                        .iter()
                        .filter_map(|o| self.check(file, o, doc, path).err())
                        .collect();
                    let passed = opts.len() - errs.len();
                    if passed != 1 {
                        return Err(format!(
                            "{path}: matches {passed} of oneOf ({})",
                            errs.join(" | ")
                        ));
                    }
                }
                "minimum" => {
                    if let (Json::Num(n), Json::Num(m)) = (doc, v) {
                        if n < m {
                            return Err(format!("{path}: {n} < minimum {m}"));
                        }
                    }
                }
                "minLength" | "maxLength" => {
                    if let (Json::Str(s), Json::Num(m)) = (doc, v) {
                        let n = s.chars().count() as f64;
                        if (k == "minLength" && n < *m) || (k == "maxLength" && n > *m) {
                            return Err(format!("{path}: length {n} breaks {k} {m}"));
                        }
                    }
                }
                "pattern" => {
                    if let Json::Str(s) = doc {
                        let pat = v.as_str().unwrap();
                        let f = self
                            .patterns
                            .iter()
                            .find(|(p, _)| p == pat)
                            .map(|(_, f)| *f)
                            .unwrap_or_else(|| panic!("no checker for pattern {pat}"));
                        if !f(s) {
                            return Err(format!("{path}: {s:?} does not match {pat}"));
                        }
                    }
                }
                other => panic!("schema keyword {other} is not supported by tests/diag/json.rs"),
            }
        }
        Ok(())
    }
}
