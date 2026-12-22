//! A small JSON reader for the compositor's replies.
//! Reads the whole of RFC 8259 except that numbers are kept as `f64`; writes only strings.

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Value>),
    /// Members in document order.
    Obj(Vec<(String, Value)>),
}

impl Value {
    /// Member `key` of an object.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Obj(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Arr(a) => Some(a),
            _ => None,
        }
    }
}

/// Parse one JSON document (surrounding whitespace allowed).
pub fn parse(text: &str) -> Result<Value, String> {
    let mut p = Parser {
        s: text.as_bytes(),
        i: 0,
        depth: 0,
    };
    let v = p.value()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(format!("trailing data at byte {}", p.i));
    }
    Ok(v)
}

/// `s` as a JSON string literal (also a valid TOML basic string).
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The text of member `path` (objects all the way down) of the document `text`, as written there; `None` when a
/// member on the way is missing.
pub fn member_text<'a>(text: &'a str, path: &[&str]) -> Result<Option<&'a str>, String> {
    Ok(find(text, path)?.and_then(|f| match f {
        Found::Value(r) => Some(&text[r]),
        Found::Missing { .. } => None,
    }))
}

/// `text` with member `path` set to the JSON `value` (inserted, with the objects on the way, when missing). Only that
/// member's bytes change: the rest of the document stays as written (numbers too, which [`parse`] would round).
pub fn set_member(text: &str, path: &[&str], value: &str) -> Result<String, String> {
    parse(value).map_err(|e| format!("new value: {e}"))?;
    let out =
        match find(text, path)?.ok_or("the document, or a member on the way, is not an object")? {
            Found::Value(r) => format!("{}{value}{}", &text[..r.start], &text[r.end..]),
            Found::Missing { at, depth, empty } => {
                let mut v = value.to_string();
                for k in path[depth + 1..].iter().rev() {
                    v = format!("{{{}:{v}}}", quote(k));
                }
                let comma = if empty { "" } else { "," };
                format!(
                    "{}{}:{v}{comma}{}",
                    &text[..at],
                    quote(path[depth]),
                    &text[at..]
                )
            }
        };
    parse(&out)?;
    Ok(out)
}

enum Found {
    /// Byte range of the member's value.
    Value(std::ops::Range<usize>),
    /// `path[depth]` is not in the object whose `{` ends at byte `at`; `empty`: that object has no members.
    Missing {
        at: usize,
        depth: usize,
        empty: bool,
    },
}

/// Walk `path` down from the document's top object. `None` when the document (or a member on the way) is not an object.
fn find(text: &str, path: &[&str]) -> Result<Option<Found>, String> {
    parse(text)?;
    let mut p = Parser {
        s: text.as_bytes(),
        i: 0,
        depth: 0,
    };
    for (depth, key) in path.iter().enumerate() {
        p.ws();
        if p.s.get(p.i) != Some(&b'{') {
            return Ok(None);
        }
        p.i += 1;
        let at = p.i;
        p.ws();
        let empty = p.s.get(p.i) == Some(&b'}');
        let mut hit = None;
        let mut more = !empty;
        while more {
            p.ws();
            let k = p.string()?;
            p.ws();
            p.eat(b":");
            p.ws();
            let start = p.i;
            p.value()?;
            if k == *key {
                hit = Some(start..p.i);
                break;
            }
            p.ws();
            more = p.eat(b",");
        }
        match hit {
            Some(r) if depth + 1 == path.len() => return Ok(Some(Found::Value(r))),
            Some(r) => p.i = r.start,
            None => return Ok(Some(Found::Missing { at, depth, empty })),
        }
    }
    Ok(None)
}

const MAX_DEPTH: usize = 64;

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    depth: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn err<T>(&self, what: &str) -> Result<T, String> {
        Err(format!("{what} at byte {}", self.i))
    }

    fn eat(&mut self, lit: &[u8]) -> bool {
        if self.s[self.i..].starts_with(lit) {
            self.i += lit.len();
            true
        } else {
            false
        }
    }

    fn value(&mut self) -> Result<Value, String> {
        self.ws();
        let Some(&c) = self.s.get(self.i) else {
            return self.err("unexpected end");
        };
        match c {
            b'{' | b'[' => {
                self.depth += 1;
                if self.depth > MAX_DEPTH {
                    return self.err("nested too deep");
                }
                let v = if c == b'{' {
                    self.object()
                } else {
                    self.array()
                };
                self.depth -= 1;
                v
            }
            b'"' => self.string().map(Value::Str),
            b't' if self.eat(b"true") => Ok(Value::Bool(true)),
            b'f' if self.eat(b"false") => Ok(Value::Bool(false)),
            b'n' if self.eat(b"null") => Ok(Value::Null),
            b'-' | b'0'..=b'9' => self.number(),
            _ => self.err("unexpected character"),
        }
    }

    fn object(&mut self) -> Result<Value, String> {
        self.i += 1;
        let mut m = Vec::new();
        self.ws();
        if self.eat(b"}") {
            return Ok(Value::Obj(m));
        }
        loop {
            self.ws();
            if self.s.get(self.i) != Some(&b'"') {
                return self.err("expected a key");
            }
            let k = self.string()?;
            self.ws();
            if !self.eat(b":") {
                return self.err("expected `:`");
            }
            let v = self.value()?;
            m.push((k, v));
            self.ws();
            if self.eat(b",") {
                continue;
            }
            if self.eat(b"}") {
                return Ok(Value::Obj(m));
            }
            return self.err("expected `,` or `}`");
        }
    }

    fn array(&mut self) -> Result<Value, String> {
        self.i += 1;
        let mut a = Vec::new();
        self.ws();
        if self.eat(b"]") {
            return Ok(Value::Arr(a));
        }
        loop {
            a.push(self.value()?);
            self.ws();
            if self.eat(b",") {
                continue;
            }
            if self.eat(b"]") {
                return Ok(Value::Arr(a));
            }
            return self.err("expected `,` or `]`");
        }
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let h = self.s.get(self.i..self.i + 4).ok_or("short \\u escape")?;
        let h = std::str::from_utf8(h).map_err(|_| "bad \\u escape")?;
        let v = u32::from_str_radix(h, 16).map_err(|_| "bad \\u escape")?;
        self.i += 4;
        Ok(v)
    }

    fn string(&mut self) -> Result<String, String> {
        self.i += 1;
        let mut out = Vec::new();
        loop {
            let Some(&c) = self.s.get(self.i) else {
                return self.err("unterminated string");
            };
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).map_err(|_| "invalid UTF-8".into()),
                b'\\' => {
                    let Some(&e) = self.s.get(self.i) else {
                        return self.err("unterminated escape");
                    };
                    self.i += 1;
                    let ch = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hi = self.hex4()?;
                            let cp = if (0xD800..0xDC00).contains(&hi) {
                                if !self.eat(b"\\u") {
                                    return self.err("lone surrogate");
                                }
                                let lo = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&lo) {
                                    return self.err("bad surrogate pair");
                                }
                                0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                            } else {
                                hi
                            };
                            char::from_u32(cp).ok_or("bad code point")?
                        }
                        _ => return self.err("bad escape"),
                    };
                    let mut buf = [0; 4];
                    out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
                c if c < 0x20 => return self.err("control character in string"),
                c => out.push(c),
            }
        }
    }

    fn number(&mut self) -> Result<Value, String> {
        let start = self.i;
        while self.i < self.s.len()
            && matches!(
                self.s[self.i],
                b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'
            )
        {
            self.i += 1;
        }
        let t = std::str::from_utf8(&self.s[start..self.i]).unwrap_or_default();
        t.parse::<f64>()
            .map(Value::Num)
            .map_err(|_| format!("bad number `{t}` at byte {start}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_an_umbriel_reply() {
        let v = parse(r#"{"ok":{"override":false,"value":"on"}}"#).unwrap();
        let ok = v.get("ok").unwrap();
        assert_eq!(ok.get("override").and_then(Value::as_bool), Some(false));
        assert_eq!(ok.get("value").and_then(Value::as_str), Some("on"));
        assert_eq!(
            parse(r#"{"ok":null}"#).unwrap().get("ok"),
            Some(&Value::Null)
        );
    }

    #[test]
    fn parses_all_kinds_and_escapes() {
        let v =
            parse(" [1, -2.5e2, true, false, null, \"a\\\"\\u00e9\\ud83d\\ude00\\n\", {}, []] ")
                .unwrap();
        assert_eq!(
            v,
            Value::Arr(vec![
                Value::Num(1.0),
                Value::Num(-250.0),
                Value::Bool(true),
                Value::Bool(false),
                Value::Null,
                Value::Str("a\"é😀\n".into()),
                Value::Obj(vec![]),
                Value::Arr(vec![]),
            ])
        );
        // Raw UTF-8 passes through (window titles).
        assert_eq!(
            parse("\"Edge\u{200b}\"").unwrap(),
            Value::Str("Edge\u{200b}".into())
        );
    }

    #[test]
    fn rejects_broken_input() {
        for bad in [
            "",
            "{",
            "[1,]",
            "{\"a\" 1}",
            "tru",
            "\"x",
            "1 2",
            "\"\\ud800\"",
        ] {
            assert!(parse(bad).is_err(), "{bad:?} parsed");
        }
        let deep = "[".repeat(100) + &"]".repeat(100);
        assert!(parse(&deep).is_err());
    }

    #[test]
    fn quote_round_trips() {
        for s in ["/home/u/icc/ASUS_sRGB.icm", "a\"b\\c\n\u{1}"] {
            assert_eq!(parse(&quote(s)).unwrap(), Value::Str(s.into()));
        }
    }

    #[test]
    fn sets_a_member_and_keeps_the_rest_as_written() {
        let prefs = r#"{"a":13441623007879857,"media":{"audio_input":{"x":[1]},"video_input":{"user_preference_ranking":["ASUS FHD webcam"]}},"z":0.0}"#;
        let path = ["media", "video_input", "user_preference_ranking"];
        assert_eq!(
            member_text(prefs, &path).unwrap(),
            Some(r#"["ASUS FHD webcam"]"#)
        );
        let out = set_member(prefs, &path, r#"["G14 Camera","ASUS FHD webcam"]"#).unwrap();
        assert_eq!(
            out,
            prefs.replace(
                r#"["ASUS FHD webcam"]"#,
                r#"["G14 Camera","ASUS FHD webcam"]"#
            )
        );
        // missing on the way: inserted with the objects around it
        let out = set_member(r#"{"a":1}"#, &path, "[]").unwrap();
        assert_eq!(
            out,
            r#"{"media":{"video_input":{"user_preference_ranking":[]}},"a":1}"#
        );
        let out = set_member(r#"{ "media" : { } }"#, &path, "[]").unwrap();
        assert_eq!(
            out,
            r#"{ "media" : {"video_input":{"user_preference_ranking":[]} } }"#
        );
        assert_eq!(member_text(r#"{"media":{}}"#, &path).unwrap(), None);
        // not objects, broken documents and values
        assert!(set_member(r#"{"media":3}"#, &path, "[]").is_err());
        assert!(set_member("[1]", &path, "[]").is_err());
        assert!(set_member("{", &path, "[]").is_err());
        assert!(set_member("{}", &path, "[").is_err());
    }
}
