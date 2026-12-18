//! Minimal JSON value, parser and serializer.
//!
//! Bootra ships with zero external crates so the single portable exe has no
//! runtime dependencies and builds offline. Only the JSON shapes Bootra
//! needs are supported: objects, arrays, strings, numbers, booleans, null.

use std::collections::BTreeMap;
use std::fmt::Write as _;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Value>),
    Obj(BTreeMap<String, Value>),
}

impl Value {
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Obj(map) => map.get(key),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Num(n) => Some(*n as i64),
            Value::Str(s) => s.trim().parse().ok(),
            _ => None,
        }
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }
    pub fn as_arr(&self) -> Option<&Vec<Value>> {
        match self {
            Value::Arr(a) => Some(a),
            _ => None,
        }
    }
    /// String field with default; numbers/bools are stringified like the
    /// reference implementation's `"$($disk.UniqueId)"` interpolation.
    pub fn str_field(&self, key: &str) -> String {
        match self.get(key) {
            Some(Value::Str(s)) => s.clone(),
            Some(Value::Num(n)) => {
                if n.fract() == 0.0 {
                    format!("{}", *n as i64)
                } else {
                    format!("{n}")
                }
            }
            Some(Value::Bool(b)) => b.to_string(),
            _ => String::new(),
        }
    }
    pub fn i64_field(&self, key: &str) -> i64 {
        self.get(key).and_then(|v| v.as_i64()).unwrap_or(0)
    }
    pub fn bool_field(&self, key: &str) -> bool {
        self.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
    }

    pub fn to_string_pretty(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0, true);
        out
    }

    fn write(&self, out: &mut String, indent: usize, pretty: bool) {
        match self {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Num(n) => {
                if n.fract() == 0.0 && n.abs() < 9.0e15 {
                    let _ = write!(out, "{}", *n as i64);
                } else {
                    let _ = write!(out, "{n}");
                }
            }
            Value::Str(s) => write_json_string(out, s),
            Value::Arr(items) => {
                if items.is_empty() {
                    out.push_str("[]");
                    return;
                }
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    if pretty {
                        out.push('\n');
                        out.push_str(&"  ".repeat(indent + 1));
                    }
                    item.write(out, indent + 1, pretty);
                }
                if pretty {
                    out.push('\n');
                    out.push_str(&"  ".repeat(indent));
                }
                out.push(']');
            }
            Value::Obj(map) => {
                if map.is_empty() {
                    out.push_str("{}");
                    return;
                }
                out.push('{');
                for (i, (k, v)) in map.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    if pretty {
                        out.push('\n');
                        out.push_str(&"  ".repeat(indent + 1));
                    }
                    write_json_string(out, k);
                    out.push_str(": ");
                    v.write(out, indent + 1, pretty);
                }
                if pretty {
                    out.push('\n');
                    out.push_str(&"  ".repeat(indent));
                }
                out.push('}');
            }
        }
    }
}

fn write_json_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

pub fn obj(pairs: Vec<(&str, Value)>) -> Value {
    Value::Obj(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

pub fn parse(text: &str) -> Result<Value, String> {
    let bytes: Vec<char> = text.chars().collect();
    let mut pos = 0usize;
    let value = parse_value(&bytes, &mut pos, 0)?;
    skip_ws(&bytes, &mut pos);
    if pos != bytes.len() {
        return Err(format!("trailing characters at position {pos}"));
    }
    Ok(value)
}

fn skip_ws(b: &[char], pos: &mut usize) {
    while *pos < b.len() && b[*pos].is_whitespace() {
        *pos += 1;
    }
}

fn peek(b: &[char], pos: usize) -> Result<char, String> {
    b.get(pos)
        .copied()
        .ok_or_else(|| "unexpected end of JSON".to_string())
}

fn parse_value(b: &[char], pos: &mut usize, depth: usize) -> Result<Value, String> {
    if depth > 64 {
        return Err("JSON nesting too deep".into());
    }
    skip_ws(b, pos);
    match peek(b, *pos)? {
        '{' => {
            *pos += 1;
            let mut map = BTreeMap::new();
            skip_ws(b, pos);
            if peek(b, *pos)? == '}' {
                *pos += 1;
                return Ok(Value::Obj(map));
            }
            loop {
                skip_ws(b, pos);
                let key = match parse_value(b, pos, depth + 1)? {
                    Value::Str(s) => s,
                    _ => return Err("object key must be a string".into()),
                };
                skip_ws(b, pos);
                if peek(b, *pos)? != ':' {
                    return Err("expected ':' in object".into());
                }
                *pos += 1;
                let value = parse_value(b, pos, depth + 1)?;
                map.insert(key, value);
                skip_ws(b, pos);
                match peek(b, *pos)? {
                    ',' => *pos += 1,
                    '}' => {
                        *pos += 1;
                        return Ok(Value::Obj(map));
                    }
                    c => return Err(format!("expected ',' or '}}' in object, found '{c}'")),
                }
            }
        }
        '[' => {
            *pos += 1;
            let mut items = Vec::new();
            skip_ws(b, pos);
            if peek(b, *pos)? == ']' {
                *pos += 1;
                return Ok(Value::Arr(items));
            }
            loop {
                items.push(parse_value(b, pos, depth + 1)?);
                skip_ws(b, pos);
                match peek(b, *pos)? {
                    ',' => *pos += 1,
                    ']' => {
                        *pos += 1;
                        return Ok(Value::Arr(items));
                    }
                    c => return Err(format!("expected ',' or ']' in array, found '{c}'")),
                }
            }
        }
        '"' => Ok(Value::Str(parse_string(b, pos)?)),
        't' => parse_lit(b, pos, "true", Value::Bool(true)),
        'f' => parse_lit(b, pos, "false", Value::Bool(false)),
        'n' => parse_lit(b, pos, "null", Value::Null),
        c if c == '-' || c.is_ascii_digit() => parse_number(b, pos),
        c => Err(format!("unexpected character '{c}' in JSON")),
    }
}

fn parse_lit(b: &[char], pos: &mut usize, lit: &str, value: Value) -> Result<Value, String> {
    for expected in lit.chars() {
        if peek(b, *pos)? != expected {
            return Err(format!("invalid literal, expected {lit}"));
        }
        *pos += 1;
    }
    Ok(value)
}

fn parse_number(b: &[char], pos: &mut usize) -> Result<Value, String> {
    let start = *pos;
    while *pos < b.len()
        && (b[*pos].is_ascii_digit() || matches!(b[*pos], '-' | '+' | '.' | 'e' | 'E'))
    {
        *pos += 1;
    }
    let text: String = b[start..*pos].iter().collect();
    text.parse::<f64>()
        .map(Value::Num)
        .map_err(|_| format!("invalid number '{text}'"))
}

fn parse_string(b: &[char], pos: &mut usize) -> Result<String, String> {
    if peek(b, *pos)? != '"' {
        return Err("expected string".into());
    }
    *pos += 1;
    let mut out = String::new();
    loop {
        let ch = peek(b, *pos)?;
        *pos += 1;
        match ch {
            '"' => return Ok(out),
            '\\' => {
                let esc = peek(b, *pos)?;
                *pos += 1;
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'b' => out.push('\u{0008}'),
                    'f' => out.push('\u{000C}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let hi = parse_hex4(b, pos)?;
                        if (0xD800..0xDC00).contains(&hi) {
                            // Surrogate pair.
                            if peek(b, *pos)? == '\\' {
                                *pos += 1;
                                if peek(b, *pos)? == 'u' {
                                    *pos += 1;
                                    let lo = parse_hex4(b, pos)?;
                                    if !(0xDC00..0xE000).contains(&lo) {
                                        return Err("invalid surrogate pair".into());
                                    }
                                    let c = 0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00);
                                    out.push(char::from_u32(c).unwrap_or('\u{FFFD}'));
                                    continue;
                                }
                                return Err("invalid surrogate pair".into());
                            }
                            return Err("unpaired surrogate".into());
                        }
                        out.push(char::from_u32(hi).unwrap_or('\u{FFFD}'));
                    }
                    c => return Err(format!("invalid escape '\\{c}'")),
                }
            }
            c => out.push(c),
        }
    }
}

fn parse_hex4(b: &[char], pos: &mut usize) -> Result<u32, String> {
    let mut value: u32 = 0;
    for _ in 0..4 {
        let ch = peek(b, *pos)?;
        *pos += 1;
        let digit = ch.to_digit(16).ok_or("invalid hex escape")?;
        value = value * 16 + digit;
    }
    Ok(value)
}
