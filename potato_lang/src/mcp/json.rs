//! Small, strict JSON reader for the dependency-free MCP transport. Unknown fields are retained
//! by the reader and ignored by the request decoder; duplicate keys are rejected.
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Json {
    Object(BTreeMap<String, Json>), Array(Vec<Json>), String(String), Bool(bool), Null, Number(String),
}
impl Json {
    pub(crate) fn object(&self) -> Result<&BTreeMap<String, Json>, String> {
        if let Self::Object(o) = self { Ok(o) } else { Err("expected an object".into()) }
    }
    pub(crate) fn string(&self) -> Result<&str, String> {
        if let Self::String(s) = self { Ok(s) } else { Err("expected a string".into()) }
    }
}
pub(crate) fn parse(source: &str) -> Result<Json, String> {
    let mut p = Reader { source, i: 0 };
    let value = p.value(0)?;
    p.ws();
    if p.i != source.len() { return Err("unexpected text after JSON document".into()); }
    Ok(value)
}
struct Reader<'a> { source: &'a str, i: usize }
impl Reader<'_> {
    fn ws(&mut self) { while self.source.as_bytes().get(self.i).is_some_and(|c| matches!(c, b' ' | b'\n' | b'\r' | b'\t')) { self.i += 1; } }
    fn eat(&mut self, b: u8) -> bool {
        self.ws();
        if self.source.as_bytes().get(self.i) == Some(&b) { self.i += 1; true } else { false }
    }
    fn value(&mut self, depth: usize) -> Result<Json, String> {
        if depth > 64 { return Err("JSON nesting exceeds 64 levels".into()); }
        self.ws();
        match self.source.as_bytes().get(self.i) {
            Some(b'"') => Ok(Json::String(self.text()?)),
            Some(b'{') => {
                self.i += 1;
                let mut o = BTreeMap::new();
                if self.eat(b'}') { return Ok(Json::Object(o)); }
                loop {
                    self.ws();
                    let key = self.text()?;
                    if !self.eat(b':') { return Err("expected `:` after JSON key".into()); }
                    if o.insert(key, self.value(depth + 1)?).is_some() { return Err("duplicate JSON key".into()); }
                    if self.eat(b'}') { break; }
                    if !self.eat(b',') { return Err("expected `,` or `}`".into()); }
                }
                Ok(Json::Object(o))
            }
            Some(b'[') => {
                self.i += 1;
                let mut a = Vec::new();
                if self.eat(b']') { return Ok(Json::Array(a)); }
                loop {
                    a.push(self.value(depth + 1)?);
                    if self.eat(b']') { break; }
                    if !self.eat(b',') { return Err("expected `,` or `]`".into()); }
                }
                Ok(Json::Array(a))
            }
            Some(b't') => { self.literal("true")?; Ok(Json::Bool(true)) }
            Some(b'f') => { self.literal("false")?; Ok(Json::Bool(false)) }
            Some(b'n') => { self.literal("null")?; Ok(Json::Null) }
            Some(b'-' | b'0'..=b'9') => { let start = self.i; self.number()?; Ok(Json::Number(self.source[start..self.i].into())) }
            _ => Err(format!("expected JSON value at byte {}", self.i)),
        }
    }
    fn literal(&mut self, s: &str) -> Result<(), String> {
        if !self.source[self.i..].starts_with(s) { return Err(format!("expected `{s}`")); }
        self.i += s.len(); Ok(())
    }
    fn number(&mut self) -> Result<(), String> {
        let bytes = self.source.as_bytes();
        if bytes.get(self.i) == Some(&b'-') { self.i += 1; }
        match bytes.get(self.i) {
            Some(b'0') => self.i += 1,
            Some(b'1'..=b'9') => { while bytes.get(self.i).is_some_and(u8::is_ascii_digit) { self.i += 1; } }
            _ => return Err("invalid JSON number".into()),
        }
        if bytes.get(self.i) == Some(&b'.') {
            self.i += 1; self.digits()?;
        }
        if self.source.as_bytes().get(self.i).is_some_and(|b| matches!(b, b'e' | b'E')) {
            self.i += 1;
            if self.source.as_bytes().get(self.i).is_some_and(|b| matches!(b, b'+' | b'-')) { self.i += 1; }
            self.digits()?;
        }
        Ok(())
    }
    fn digits(&mut self) -> Result<(), String> {
        let start = self.i;
        while self.source.as_bytes().get(self.i).is_some_and(u8::is_ascii_digit) { self.i += 1; }
        if start == self.i { Err("expected digits in JSON number".into()) } else { Ok(()) }
    }
    fn hex(&mut self) -> Result<u32, String> {
        let end = self.i + 4;
        let text = self.source.get(self.i..end).ok_or("invalid Unicode escape")?;
        if !text.bytes().all(|b| b.is_ascii_hexdigit()) { return Err("invalid Unicode escape".into()); }
        let n = u32::from_str_radix(text, 16).map_err(|_| "invalid Unicode escape")?;
        self.i = end; Ok(n)
    }
    fn text(&mut self) -> Result<String, String> {
        if self.source.as_bytes().get(self.i) != Some(&b'"') { return Err("expected JSON string".into()); }
        self.i += 1;
        let mut out = String::new();
        loop {
            let ch = self.source[self.i..].chars().next().ok_or("unterminated JSON string")?;
            self.i += ch.len_utf8();
            match ch {
                '"' => return Ok(out),
                '\\' => {
                    let escape = self.source.as_bytes().get(self.i).copied().ok_or("unterminated JSON escape")?;
                    self.i += 1;
                    out.push(match escape {
                        b'"' => '"', b'\\' => '\\', b'/' => '/', b'b' => '\u{8}',
                        b'f' => '\u{c}', b'n' => '\n', b'r' => '\r', b't' => '\t',
                        b'u' => {
                            let mut n = self.hex()?;
                            if (0xd800..=0xdbff).contains(&n) {
                                self.literal("\\u")?;
                                let low = self.hex()?;
                                if !(0xdc00..=0xdfff).contains(&low) { return Err("invalid Unicode surrogate pair".into()); }
                                n = 0x10000 + ((n - 0xd800) << 10) + low - 0xdc00;
                            }
                            char::from_u32(n).ok_or("invalid Unicode scalar")?
                        }
                        _ => return Err("invalid JSON escape".into()),
                    });
                }
                c if c < '\u{20}' => return Err("unescaped control character in JSON string".into()),
                c => out.push(c),
            }
        }
    }
}

impl Json {
    pub(crate) fn get(&self, key: &str) -> Option<&Json> { self.object().ok()?.get(key) }
    pub(crate) fn text(&self) -> Option<&str> { self.string().ok() }
    pub(crate) fn array(&self) -> Option<&[Json]> { if let Self::Array(a) = self {Some(a)} else {None} }
    pub(crate) fn flag(&self) -> bool { matches!(self, Self::Bool(true)) }
    pub(crate) fn dump(&self) -> String {
        match self {
            Self::Object(o) => format!("{{{}}}", o.iter().map(|(k,v)| format!("{}:{}", crate::error::json_str(k), v.dump())).collect::<Vec<_>>().join(",")),
            Self::Array(a) => format!("[{}]", a.iter().map(Self::dump).collect::<Vec<_>>().join(",")),
            Self::String(s) => crate::error::json_str(s),
            Self::Bool(b) => b.to_string(), Self::Null => "null".into(), Self::Number(n) => n.clone(),
        }
    }
}
