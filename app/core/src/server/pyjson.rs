//! JSON as the Python supervisor reads and writes it, so that the Rust supervisor's answers are byte for byte
//! the Python one's: objects keep their keys in insertion order, `json.dumps`'s separators (`", "` and
//! `": "`), every character outside printable ASCII escaped (`ensure_ascii`), and floats written as Python's
//! `repr` writes them (`4.0`, `0.0001`, `1e-05`, `1e+16`). `indent` gives `json.dumps(..., indent=2)`, which the
//! state files use. The parser takes what `json.loads` takes (including `NaN` and `Infinity`; a repeated
//! key keeps its last value, in its first place).

use std::fmt::Write as _;

/// A JSON value. Integers that fit `i64` stay integers (Python keeps `1` and `1.0` apart).
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    /// An empty object.
    pub fn obj() -> Json {
        Json::Object(Vec::new())
    }

    /// Builds an object from pairs, in order.
    pub fn from_pairs<K: Into<String>>(pairs: impl IntoIterator<Item = (K, Json)>) -> Json {
        let mut o = Json::obj();
        for (k, v) in pairs {
            o.set(k, v);
        }
        o
    }

    /// Sets `key` (in its place when it is there, else at the end), as `d[key] = value` does.
    pub fn set(&mut self, key: impl Into<String>, value: Json) {
        if let Json::Object(pairs) = self {
            let key = key.into();
            match pairs.iter_mut().find(|(k, _)| *k == key) {
                Some(slot) => slot.1 = value,
                None => pairs.push((key, value)),
            }
        }
    }

    /// Builder form of [`Json::set`].
    pub fn with(mut self, key: impl Into<String>, value: impl Into<Json>) -> Json {
        self.set(key, value.into());
        self
    }

    /// `d.get(key)`: the value, or `None` when there is no such key (or this is not an object).
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// `d.get(key)` with JSON `null` read as missing too.
    pub fn get_some(&self, key: &str) -> Option<&Json> {
        self.get(key).filter(|v| !v.is_null())
    }

    /// Removes `key` and returns its value.
    pub fn remove(&mut self, key: &str) -> Option<Json> {
        if let Json::Object(pairs) = self
            && let Some(at) = pairs.iter().position(|(k, _)| k == key)
        {
            return Some(pairs.remove(at).1);
        }
        None
    }

    /// `{**self, **other}`: other's keys over this one's, new ones at the end.
    pub fn merge(&mut self, other: &Json) {
        if let Json::Object(pairs) = other {
            for (k, v) in pairs {
                self.set(k.clone(), v.clone());
            }
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Json::Null)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(a) => Some(a),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&[(String, Json)]> {
        match self {
            Json::Object(o) => Some(o),
            _ => None,
        }
    }

    /// Python's truth: `None`, `False`, `0`, `0.0`, `""`, `[]` and `{}` are false.
    pub fn truthy(&self) -> bool {
        match self {
            Json::Null => false,
            Json::Bool(b) => *b,
            Json::Int(i) => *i != 0,
            Json::Float(f) => *f != 0.0,
            Json::Str(s) => !s.is_empty(),
            Json::Array(a) => !a.is_empty(),
            Json::Object(o) => !o.is_empty(),
        }
    }

    /// `str(value)` for what JSON holds: a string as it is, numbers and the constants as Python prints them.
    pub fn py_str(&self) -> String {
        match self {
            Json::Null => "None".into(),
            Json::Bool(true) => "True".into(),
            Json::Bool(false) => "False".into(),
            Json::Int(i) => i.to_string(),
            Json::Float(f) => float_repr(*f),
            Json::Str(s) => s.clone(),
            other => other.dumps(),
        }
    }

    /// `int(value)`: an int, a bool, a float (towards zero) or a string of an integer (spaces, a sign and `_`
    /// between digits allowed). `None` where Python raises.
    pub fn py_int(&self) -> Option<i64> {
        match self {
            Json::Bool(b) => Some(*b as i64),
            Json::Int(i) => Some(*i),
            Json::Float(f) if f.is_finite() && f.abs() < 9.2e18 => Some(f.trunc() as i64),
            Json::Str(s) => parse_py_int(s),
            _ => None,
        }
    }

    /// `float(value)` for an int, a bool, a float or a string of a number. Only finite values: `nan` and
    /// `inf` are refused (Python would take them and then save a value no JSON reader takes back).
    pub fn py_float(&self) -> Option<f64> {
        let f = match self {
            Json::Bool(b) => *b as i64 as f64,
            Json::Int(i) => *i as f64,
            Json::Float(f) => *f,
            Json::Str(s) => s.trim().replace('_', "").parse::<f64>().ok()?,
            _ => return None,
        };
        f.is_finite().then_some(f)
    }

    /// `json.dumps(value)`.
    pub fn dumps(&self) -> String {
        let mut out = String::new();
        write_value(&mut out, self, None, 0);
        out
    }

    /// `json.dumps(value, indent=2)`.
    pub fn dumps_indented(&self) -> String {
        let mut out = String::new();
        write_value(&mut out, self, Some(2), 0);
        out
    }

    /// `json.loads(text)`.
    pub fn parse(text: &str) -> Result<Json, String> {
        let mut p = Parser {
            s: text.as_bytes(),
            at: 0,
            text,
        };
        p.ws();
        let v = p.value(0)?;
        p.ws();
        if p.at != p.s.len() {
            return Err(format!("Extra data at {}", p.at));
        }
        Ok(v)
    }
}

impl From<bool> for Json {
    fn from(v: bool) -> Json {
        Json::Bool(v)
    }
}
impl From<i64> for Json {
    fn from(v: i64) -> Json {
        Json::Int(v)
    }
}
impl From<i32> for Json {
    fn from(v: i32) -> Json {
        Json::Int(v as i64)
    }
}
impl From<u32> for Json {
    fn from(v: u32) -> Json {
        Json::Int(v as i64)
    }
}
impl From<u64> for Json {
    fn from(v: u64) -> Json {
        i64::try_from(v)
            .map(Json::Int)
            .unwrap_or(Json::Float(v as f64))
    }
}
impl From<usize> for Json {
    fn from(v: usize) -> Json {
        Json::from(v as u64)
    }
}
impl From<f64> for Json {
    fn from(v: f64) -> Json {
        Json::Float(v)
    }
}
impl From<&str> for Json {
    fn from(v: &str) -> Json {
        Json::Str(v.to_string())
    }
}
impl From<String> for Json {
    fn from(v: String) -> Json {
        Json::Str(v)
    }
}
impl From<&String> for Json {
    fn from(v: &String) -> Json {
        Json::Str(v.clone())
    }
}
impl<T: Into<Json>> From<Option<T>> for Json {
    fn from(v: Option<T>) -> Json {
        v.map_or(Json::Null, Into::into)
    }
}
impl<T: Into<Json>> From<Vec<T>> for Json {
    fn from(v: Vec<T>) -> Json {
        Json::Array(v.into_iter().map(Into::into).collect())
    }
}

fn parse_py_int(s: &str) -> Option<i64> {
    let t = s.trim();
    let (neg, digits) = match t.as_bytes().first()? {
        b'-' => (true, &t[1..]),
        b'+' => (false, &t[1..]),
        _ => (false, t),
    };
    if digits.is_empty()
        || digits.starts_with('_')
        || digits.ends_with('_')
        || digits.contains("__")
        || !digits.bytes().all(|b| b.is_ascii_digit() || b == b'_')
    {
        return None;
    }
    let v: i64 = digits.replace('_', "").parse().ok()?;
    Some(if neg { -v } else { v })
}

/// Python's `repr(float)`: the shortest digits that read back the same, fixed between 1e-4 and 1e16, else
/// with an exponent of at least two digits and a sign.
pub fn float_repr(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    if f == 0.0 {
        return if f.is_sign_negative() {
            "-0.0".into()
        } else {
            "0.0".into()
        };
    }
    // Rust's `{:e}` gives the shortest round-trip digits: "-1.2345e-7"
    let sci = format!("{f:e}");
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let (sign, mant) = mant.strip_prefix('-').map_or(("", mant), |m| ("-", m));
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let n = digits.len() as i32;
    if (-4..16).contains(&exp) {
        if exp < 0 {
            format!("{sign}0.{}{digits}", "0".repeat((-exp - 1) as usize))
        } else if exp + 1 >= n {
            format!("{sign}{digits}{}.0", "0".repeat((exp + 1 - n) as usize))
        } else {
            let (a, b) = digits.split_at((exp + 1) as usize);
            format!("{sign}{a}.{b}")
        }
    } else {
        let m = if n > 1 {
            format!("{}.{}", &digits[..1], &digits[1..])
        } else {
            digits.clone()
        };
        let es = if exp < 0 { '-' } else { '+' };
        format!("{sign}{m}e{es}{:02}", exp.abs())
    }
}

/// Python's `round(x, ndigits)` for the sizes the server reports (round half to even on the decimal string).
pub fn py_round(x: f64, ndigits: i32) -> f64 {
    if !x.is_finite() {
        return x;
    }
    // Python rounds the exact binary value correctly; formatting with enough digits and then rounding the
    // decimal string gives the same answer for these magnitudes.
    let s = format!("{:.*}", ndigits.max(0) as usize, x);
    s.parse().unwrap_or(x)
}

fn write_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            _ => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
        }
    }
    out.push('"');
}

fn newline(out: &mut String, indent: Option<usize>, level: usize) {
    if let Some(n) = indent {
        out.push('\n');
        out.push_str(&" ".repeat(n * level));
    }
}

fn write_value(out: &mut String, v: &Json, indent: Option<usize>, level: usize) {
    let sep = if indent.is_some() { "," } else { ", " };
    match v {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Int(i) => {
            let _ = write!(out, "{i}");
        }
        Json::Float(f) => out.push_str(&float_repr(*f)),
        Json::Str(s) => write_str(out, s),
        Json::Array(a) => {
            if a.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, item) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(sep);
                }
                newline(out, indent, level + 1);
                write_value(out, item, indent, level + 1);
            }
            newline(out, indent, level);
            out.push(']');
        }
        Json::Object(o) => {
            if o.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (i, (k, item)) in o.iter().enumerate() {
                if i > 0 {
                    out.push_str(sep);
                }
                newline(out, indent, level + 1);
                write_str(out, k);
                out.push_str(": ");
                write_value(out, item, indent, level + 1);
            }
            newline(out, indent, level);
            out.push('}');
        }
    }
}

struct Parser<'a> {
    s: &'a [u8],
    at: usize,
    text: &'a str,
}

const MAX_DEPTH: usize = 200;

impl Parser<'_> {
    fn ws(&mut self) {
        while self.at < self.s.len() && matches!(self.s[self.at], b' ' | b'\t' | b'\n' | b'\r') {
            self.at += 1;
        }
    }

    fn eat(&mut self, lit: &str) -> bool {
        if self.s[self.at..].starts_with(lit.as_bytes()) {
            self.at += lit.len();
            true
        } else {
            false
        }
    }

    fn err<T>(&self, what: &str) -> Result<T, String> {
        Err(format!("{what} at {}", self.at))
    }

    fn value(&mut self, depth: usize) -> Result<Json, String> {
        if depth > MAX_DEPTH {
            return self.err("too deep");
        }
        let Some(&c) = self.s.get(self.at) else {
            return self.err("Expecting value");
        };
        match c {
            b'{' => {
                self.at += 1;
                let mut obj = Json::obj();
                self.ws();
                if self.eat("}") {
                    return Ok(obj);
                }
                loop {
                    self.ws();
                    if self.s.get(self.at) != Some(&b'"') {
                        return self.err("Expecting property name enclosed in double quotes");
                    }
                    let key = self.string()?;
                    self.ws();
                    if !self.eat(":") {
                        return self.err("Expecting ':' delimiter");
                    }
                    self.ws();
                    let v = self.value(depth + 1)?;
                    obj.set(key, v);
                    self.ws();
                    if self.eat(",") {
                        continue;
                    }
                    if self.eat("}") {
                        return Ok(obj);
                    }
                    return self.err("Expecting ',' delimiter");
                }
            }
            b'[' => {
                self.at += 1;
                let mut items = Vec::new();
                self.ws();
                if self.eat("]") {
                    return Ok(Json::Array(items));
                }
                loop {
                    self.ws();
                    items.push(self.value(depth + 1)?);
                    self.ws();
                    if self.eat(",") {
                        continue;
                    }
                    if self.eat("]") {
                        return Ok(Json::Array(items));
                    }
                    return self.err("Expecting ',' delimiter");
                }
            }
            b'"' => Ok(Json::Str(self.string()?)),
            b'n' if self.eat("null") => Ok(Json::Null),
            b't' if self.eat("true") => Ok(Json::Bool(true)),
            b'f' if self.eat("false") => Ok(Json::Bool(false)),
            b'N' if self.eat("NaN") => Ok(Json::Float(f64::NAN)),
            b'I' if self.eat("Infinity") => Ok(Json::Float(f64::INFINITY)),
            b'-' if self.eat("-Infinity") => Ok(Json::Float(f64::NEG_INFINITY)),
            b'-' | b'0'..=b'9' => self.number(),
            _ => self.err("Expecting value"),
        }
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.at;
        if self.s[self.at] == b'-' {
            self.at += 1;
        }
        let int_start = self.at;
        match self.s.get(self.at) {
            Some(b'0') => self.at += 1,
            Some(b'1'..=b'9') => {
                while self.s.get(self.at).is_some_and(u8::is_ascii_digit) {
                    self.at += 1;
                }
            }
            _ => {
                self.at = start;
                return self.err("Expecting value");
            }
        }
        let _ = int_start;
        let mut float = false;
        if self.s.get(self.at) == Some(&b'.')
            && self.s.get(self.at + 1).is_some_and(u8::is_ascii_digit)
        {
            float = true;
            self.at += 1;
            while self.s.get(self.at).is_some_and(u8::is_ascii_digit) {
                self.at += 1;
            }
        }
        if matches!(self.s.get(self.at), Some(b'e' | b'E')) {
            let save = self.at;
            self.at += 1;
            if matches!(self.s.get(self.at), Some(b'+' | b'-')) {
                self.at += 1;
            }
            if self.s.get(self.at).is_some_and(u8::is_ascii_digit) {
                float = true;
                while self.s.get(self.at).is_some_and(u8::is_ascii_digit) {
                    self.at += 1;
                }
            } else {
                self.at = save;
            }
        }
        let text = &self.text[start..self.at];
        if !float && let Ok(i) = text.parse::<i64>() {
            return Ok(Json::Int(i));
        }
        text.parse::<f64>()
            .map(Json::Float)
            .map_err(|e| e.to_string())
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let h = self
            .text
            .get(self.at..self.at + 4)
            .ok_or("Invalid \\uXXXX escape")?;
        let v = u32::from_str_radix(h, 16).map_err(|_| "Invalid \\uXXXX escape".to_string())?;
        if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Invalid \\uXXXX escape".into());
        }
        self.at += 4;
        Ok(v)
    }

    fn string(&mut self) -> Result<String, String> {
        self.at += 1; // the opening quote
        let mut out = String::new();
        loop {
            let start = self.at;
            while self.at < self.s.len()
                && !matches!(self.s[self.at], b'"' | b'\\')
                && self.s[self.at] >= 0x20
            {
                self.at += 1;
            }
            out.push_str(&self.text[start..self.at]);
            match self.s.get(self.at) {
                None => return self.err("Unterminated string"),
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.at += 1;
                    let Some(&e) = self.s.get(self.at) else {
                        return self.err("Unterminated string");
                    };
                    self.at += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let mut c = self.hex4()?;
                            if (0xd800..0xdc00).contains(&c)
                                && self.s[self.at..].starts_with(b"\\u")
                            {
                                let save = self.at;
                                self.at += 2;
                                let lo = self.hex4()?;
                                if (0xdc00..0xe000).contains(&lo) {
                                    c = 0x10000 + ((c - 0xd800) << 10) + (lo - 0xdc00);
                                } else {
                                    self.at = save;
                                }
                            }
                            // A lone surrogate: Python keeps it; a Rust string cannot, so it becomes U+FFFD.
                            out.push(char::from_u32(c).unwrap_or('\u{fffd}'));
                        }
                        _ => return self.err("Invalid \\escape"),
                    }
                }
                Some(_) => return self.err("Invalid control character"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_read_as_python_repr() {
        for (f, want) in [
            (4.0, "4.0"),
            (4.5, "4.5"),
            (0.1, "0.1"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (1.5e-7, "1.5e-07"),
            (1e16, "1e+16"),
            (1.2345e16, "1.2345e+16"),
            (123456789012345.0, "123456789012345.0"),
            (-2.25, "-2.25"),
            (0.0, "0.0"),
            (10.0, "10.0"),
            (1.4 * 1024.0 * 1024.0 * 1024.0 / 1073741824.0, "1.4"),
        ] {
            assert_eq!(float_repr(f), want, "{f}");
        }
    }

    #[test]
    fn dumps_is_json_dumps() {
        let v = Json::obj()
            .with("ok", true)
            .with("n", 3)
            .with("x", 0.5)
            .with("s", "caf\u{e9} \"q\"\n\u{1f600}\u{7f}")
            .with("l", vec![Json::Null, Json::Int(1)])
            .with("e", Json::obj());
        assert_eq!(
            v.dumps(),
            r#"{"ok": true, "n": 3, "x": 0.5, "s": "caf\u00e9 \"q\"\n\ud83d\ude00\u007f", "l": [null, 1], "e": {}}"#
        );
        assert_eq!(
            Json::obj()
                .with("model_id", "luxtts")
                .with("a", vec![1, 2])
                .dumps_indented(),
            "{\n  \"model_id\": \"luxtts\",\n  \"a\": [\n    1,\n    2\n  ]\n}"
        );
    }

    #[test]
    fn parse_round_trips_in_order() {
        let text = r#"{"b": 1, "a": [1.5, "x\u00e9\ud83d\ude00", null, true], "b": 2, "c": -0.0, "d": 1e3}"#;
        let v = Json::parse(text).unwrap();
        assert_eq!(v.get("b"), Some(&Json::Int(2)));
        assert_eq!(v.as_object().unwrap()[0].0, "b");
        assert_eq!(v.get("d"), Some(&Json::Float(1000.0)));
        assert_eq!(
            v.get("a").unwrap().as_array().unwrap()[1].as_str(),
            Some("x\u{e9}\u{1f600}")
        );
        assert!(Json::parse("{\"a\": 1} x").is_err());
        assert!(Json::parse("[1,]").is_err());
        assert!(Json::parse("01").is_err());
        assert!(Json::parse("").is_err());
        assert!(Json::parse(&"[".repeat(1000)).is_err());
        assert_eq!(Json::parse(" NaN ").unwrap().py_float(), None);
    }

    #[test]
    fn python_conversions() {
        assert_eq!(Json::from(" 12 ").py_int(), Some(12));
        assert_eq!(Json::from("1_000").py_int(), Some(1000));
        assert_eq!(Json::from("1.5").py_int(), None);
        assert_eq!(Json::Float(-3.9).py_int(), Some(-3));
        assert_eq!(Json::Bool(true).py_int(), Some(1));
        assert_eq!(Json::Null.py_int(), None);
        assert_eq!(Json::from("2.5").py_float(), Some(2.5));
        assert_eq!(Json::from("inf").py_float(), None);
        assert_eq!(Json::Int(5).py_str(), "5");
        assert_eq!(Json::Float(1.0).py_str(), "1.0");
        assert_eq!(Json::Bool(false).py_str(), "False");
        assert!(!Json::from("").truthy() && Json::from("x").truthy() && !Json::Int(0).truthy());
    }

    #[test]
    fn rounding_matches_python() {
        assert_eq!(py_round(1.4 * 1073741824.0 / 1073741824.0, 2), 1.4);
        assert_eq!(py_round(0.123456, 2), 0.12);
        assert_eq!(py_round(15.999, 2), 16.0);
        assert_eq!(py_round(2.675, 2), 2.67); // the binary value is just under 2.675, as in Python
    }
}
