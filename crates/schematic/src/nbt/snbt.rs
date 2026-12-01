//! Stringified NBT (SNBT), the text form used by Minecraft commands.
//!
//! Printing always quotes strings and suffixes every non-int number, so `parse(print(tag))`
//! reproduces the tag exactly, with two exceptions inherent to the text format: an empty list
//! parses back with element type `End`, and NaN payload bits are not kept.

use std::fmt::Write as _;

use super::{Compound, List, MAX_DEPTH, NbtError, Tag};

/// Formats a tag as SNBT.
#[must_use]
pub fn to_snbt(tag: &Tag) -> String {
    let mut out = String::new();
    print_tag(&mut out, tag);
    out
}

fn print_tag(out: &mut String, tag: &Tag) {
    // `write!` into a `String` cannot fail.
    match tag {
        Tag::Byte(v) => _ = write!(out, "{v}b"),
        Tag::Short(v) => _ = write!(out, "{v}s"),
        Tag::Int(v) => _ = write!(out, "{v}"),
        Tag::Long(v) => _ = write!(out, "{v}L"),
        Tag::Float(v) => print_float(out, f64::from(*v), v.is_nan(), &format!("{v:?}"), 'f'),
        Tag::Double(v) => print_float(out, *v, v.is_nan(), &format!("{v:?}"), 'd'),
        Tag::String(s) => print_string(out, s),
        Tag::ByteArray(v) => print_array(out, 'B', v.iter().map(|x| format!("{x}b"))),
        Tag::IntArray(v) => print_array(out, 'I', v.iter().map(ToString::to_string)),
        Tag::LongArray(v) => print_array(out, 'L', v.iter().map(|x| format!("{x}L"))),
        Tag::List(list) => {
            out.push('[');
            for (i, item) in list.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                print_tag(out, item);
            }
            out.push(']');
        }
        Tag::Compound(map) => print_compound(out, map),
    }
}

fn print_float(out: &mut String, value: f64, nan: bool, debug: &str, suffix: char) {
    if nan {
        out.push_str("NaN");
    } else if value.is_infinite() {
        out.push_str(if value > 0.0 { "Infinity" } else { "-Infinity" });
    } else {
        out.push_str(debug);
    }
    out.push(suffix);
}

fn print_array(out: &mut String, prefix: char, items: impl Iterator<Item = String>) {
    out.push('[');
    out.push(prefix);
    out.push(';');
    for (i, item) in items.enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&item);
    }
    out.push(']');
}

fn print_compound(out: &mut String, map: &Compound) {
    out.push('{');
    for (i, (key, value)) in map.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        if !key.is_empty() && key.bytes().all(is_unquoted_byte) {
            out.push_str(key);
        } else {
            print_string(out, key);
        }
        out.push(':');
        print_tag(out, value);
    }
    out.push('}');
}

fn print_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        if ch == '"' || ch == '\\' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
}

const fn is_unquoted_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'+')
}

/// Parses SNBT text into a tag. Leading and trailing whitespace is allowed.
///
/// # Errors
/// [`NbtError::Snbt`] with the byte offset of the problem, or [`NbtError::TooDeep`].
pub fn parse_snbt(text: &str) -> Result<Tag, NbtError> {
    let mut p = Parser {
        bytes: text.as_bytes(),
        pos: 0,
    };
    let tag = p.value(0)?;
    p.skip_ws();
    if p.pos < p.bytes.len() {
        return Err(p.error("unexpected trailing characters"));
    }
    Ok(tag)
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Parser<'_> {
    fn error(&self, message: &str) -> NbtError {
        NbtError::Snbt {
            position: self.pos,
            message: message.to_owned(),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    const fn bump(&mut self) {
        self.pos = self.pos.saturating_add(1);
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(|b| b.is_ascii_whitespace()) {
            self.bump();
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), NbtError> {
        self.skip_ws();
        if self.peek() == Some(byte) {
            self.bump();
            Ok(())
        } else {
            Err(self.error(&format!("expected '{}'", char::from(byte))))
        }
    }

    fn value(&mut self, depth: usize) -> Result<Tag, NbtError> {
        if depth >= MAX_DEPTH {
            return Err(NbtError::TooDeep);
        }
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.compound(depth).map(Tag::Compound),
            Some(b'[') => self.list(depth),
            Some(b'"' | b'\'') => self.quoted().map(Tag::String),
            Some(_) => {
                let start = self.pos;
                let token = self.unquoted()?;
                classify(token).ok_or_else(|| NbtError::Snbt {
                    position: start,
                    message: "invalid value".to_owned(),
                })
            }
            None => Err(self.error("expected a value")),
        }
    }

    fn unquoted(&mut self) -> Result<&str, NbtError> {
        let start = self.pos;
        while self.peek().is_some_and(is_unquoted_byte) {
            self.bump();
        }
        let token = self
            .bytes
            .get(start..self.pos)
            .and_then(|b| std::str::from_utf8(b).ok())
            .unwrap_or_default();
        if token.is_empty() {
            return Err(self.error("expected a value"));
        }
        Ok(token)
    }

    fn quoted(&mut self) -> Result<String, NbtError> {
        let Some(quote) = self.peek() else {
            return Err(self.error("expected a string"));
        };
        self.bump();
        let mut buf = Vec::new();
        loop {
            match self.peek() {
                None => return Err(self.error("unterminated string")),
                Some(b'\\') => {
                    self.bump();
                    match self.peek() {
                        Some(b @ (b'\\' | b'"' | b'\'')) => buf.push(b),
                        _ => return Err(self.error("invalid escape sequence")),
                    }
                }
                Some(b) if b == quote => {
                    self.bump();
                    break;
                }
                Some(b) => buf.push(b),
            }
            self.bump();
        }
        String::from_utf8(buf).map_err(|_| self.error("invalid UTF-8 in string"))
    }

    fn key(&mut self) -> Result<String, NbtError> {
        self.skip_ws();
        match self.peek() {
            Some(b'"' | b'\'') => self.quoted(),
            _ => self.unquoted().map(str::to_owned),
        }
    }

    fn compound(&mut self, depth: usize) -> Result<Compound, NbtError> {
        self.expect(b'{')?;
        let mut map = Compound::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.bump();
            return Ok(map);
        }
        loop {
            let key = self.key()?;
            self.expect(b':')?;
            let value = self.value(depth.saturating_add(1))?;
            map.insert(key, value);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.bump(),
                Some(b'}') => {
                    self.bump();
                    return Ok(map);
                }
                _ => return Err(self.error("expected ',' or '}'")),
            }
        }
    }

    fn list(&mut self, depth: usize) -> Result<Tag, NbtError> {
        self.expect(b'[')?;
        self.skip_ws();
        let array_kind = match (self.peek(), self.bytes.get(self.pos.saturating_add(1))) {
            (Some(k @ (b'B' | b'I' | b'L')), Some(b';')) => Some(k),
            _ => None,
        };
        if let Some(kind) = array_kind {
            self.pos = self.pos.saturating_add(2);
            let items = self.items(depth)?;
            return self.typed_array(kind, &items);
        }
        let start = self.pos;
        let items = self.items(depth)?;
        List::from_tags(items)
            .map(Tag::List)
            .map_err(|e| NbtError::Snbt {
                position: start,
                message: e.to_string(),
            })
    }

    fn items(&mut self, depth: usize) -> Result<Vec<Tag>, NbtError> {
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.bump();
            return Ok(items);
        }
        loop {
            items.push(self.value(depth.saturating_add(1))?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.bump(),
                Some(b']') => {
                    self.bump();
                    return Ok(items);
                }
                _ => return Err(self.error("expected ',' or ']'")),
            }
        }
    }

    fn typed_array(&self, kind: u8, items: &[Tag]) -> Result<Tag, NbtError> {
        let ints = items
            .iter()
            .map(|t| match t {
                Tag::Byte(_) | Tag::Short(_) | Tag::Int(_) | Tag::Long(_) => t.as_i64(),
                _ => None,
            })
            .collect::<Option<Vec<i64>>>()
            .ok_or_else(|| self.error("array elements must be integers"))?;
        let range = || self.error("array element out of range");
        Ok(match kind {
            b'B' => Tag::ByteArray(
                ints.into_iter()
                    .map(i8::try_from)
                    .collect::<Result<_, _>>()
                    .map_err(|_| range())?,
            ),
            b'I' => Tag::IntArray(
                ints.into_iter()
                    .map(i32::try_from)
                    .collect::<Result<_, _>>()
                    .map_err(|_| range())?,
            ),
            _ => Tag::LongArray(ints),
        })
    }
}

/// Interprets an unquoted token as a number, boolean, or bare string.
fn classify(token: &str) -> Option<Tag> {
    match token {
        "true" => return Some(Tag::Byte(1)),
        "false" => return Some(Tag::Byte(0)),
        _ => {}
    }
    let (body, suffix) = match token.char_indices().last() {
        Some((i, c)) if c.is_ascii_alphabetic() => (token.get(..i)?, Some(c.to_ascii_lowercase())),
        _ => (token, None),
    };
    if let Some(special) = special_float(body) {
        match suffix {
            Some('f') => return Some(Tag::Float(special.to_f32())),
            Some('d') => return Some(Tag::Double(special.to_f64())),
            _ => {}
        }
    }
    let numeric = !body.is_empty()
        && body
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E'))
        && body.bytes().any(|b| b.is_ascii_digit());
    let integral = numeric
        && body
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-'));
    let parsed = if numeric {
        match suffix {
            Some('b') if integral => body.parse().ok().map(Tag::Byte),
            Some('s') if integral => body.parse().ok().map(Tag::Short),
            Some('l') if integral => body.parse().ok().map(Tag::Long),
            Some('f') => body.parse().ok().map(Tag::Float),
            None if integral => body.parse().ok().map(Tag::Int),
            Some('d') | None => body.parse().ok().map(Tag::Double),
            Some(_) => None,
        }
    } else {
        None
    };
    Some(parsed.unwrap_or_else(|| Tag::String(token.to_owned())))
}

#[derive(Clone, Copy)]
enum SpecialFloat {
    NaN,
    Inf,
    NegInf,
}

impl SpecialFloat {
    const fn to_f64(self) -> f64 {
        match self {
            Self::NaN => f64::NAN,
            Self::Inf => f64::INFINITY,
            Self::NegInf => f64::NEG_INFINITY,
        }
    }

    const fn to_f32(self) -> f32 {
        match self {
            Self::NaN => f32::NAN,
            Self::Inf => f32::INFINITY,
            Self::NegInf => f32::NEG_INFINITY,
        }
    }
}

fn special_float(body: &str) -> Option<SpecialFloat> {
    match body {
        "NaN" => Some(SpecialFloat::NaN),
        "Infinity" | "+Infinity" => Some(SpecialFloat::Inf),
        "-Infinity" => Some(SpecialFloat::NegInf),
        _ => None,
    }
}
