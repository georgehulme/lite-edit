//! A small GLSL/C-preprocessor tokenizer shared by the preprocessor, the directive scanner and the
//! core-profile patcher. It never fails: unknown characters become [`TokenKind::Other`].

/// What a [`Token`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    /// An identifier or keyword.
    Ident,
    /// A preprocessing number (`1`, `0x1F`, `1.0e-3`, `2.0f`, ...).
    Number,
    /// An operator or punctuator.
    Punct,
    /// Spaces and tabs (never contains a newline).
    Whitespace,
    /// A single `\n`.
    Newline,
    /// `// ...` up to (not including) the end of the line.
    LineComment,
    /// `/* ... */`, possibly spanning lines.
    BlockComment,
    /// A `"..."` string (only meaningful in `#include`).
    String,
    /// Any other character.
    Other,
}

/// A token borrowed from the source text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token<'a> {
    /// The token's category.
    pub kind: TokenKind,
    /// The exact source text.
    pub text: &'a str,
    /// 1-based line on which the token starts.
    pub line: u32,
}

impl Token<'_> {
    /// Whether this token is whitespace or a comment (both separate tokens without meaning).
    #[must_use]
    pub const fn is_trivia(&self) -> bool {
        matches!(
            self.kind,
            TokenKind::Whitespace | TokenKind::LineComment | TokenKind::BlockComment
        )
    }

    /// Whether this is the punctuator `p`.
    #[must_use]
    pub fn is_punct(&self, p: &str) -> bool {
        self.kind == TokenKind::Punct && self.text == p
    }

    /// Whether this is the identifier `name`.
    #[must_use]
    pub fn is_ident(&self, name: &str) -> bool {
        self.kind == TokenKind::Ident && self.text == name
    }
}

const PUNCT3: [&str; 4] = ["<<=", ">>=", "...", "##="];
const PUNCT2: [&str; 21] = [
    "##", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<", ">>", "<=", ">=", "==",
    "!=", "&&", "||", "^^", "->",
];

/// Splits `src` into tokens. Concatenating every token's text reproduces `src` exactly.
#[must_use]
pub fn tokenize(src: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut pos = 0usize;
    let mut line = 1u32;
    while let Some(rest) = src.get(pos..) {
        let mut chars = rest.chars();
        let Some(c) = chars.next() else { break };
        let next = chars.next();
        let (kind, len) = match c {
            '\n' => (TokenKind::Newline, 1),
            ' ' | '\t' | '\r' | '\u{c}' | '\u{b}' => (
                TokenKind::Whitespace,
                rest.find(|ch: char| !matches!(ch, ' ' | '\t' | '\r' | '\u{c}' | '\u{b}'))
                    .unwrap_or(rest.len()),
            ),
            '/' if next == Some('/') => (
                TokenKind::LineComment,
                rest.find('\n').unwrap_or(rest.len()),
            ),
            '/' if next == Some('*') => (
                TokenKind::BlockComment,
                rest.get(2..)
                    .and_then(|body| body.find("*/"))
                    .map_or(rest.len(), |end| end.saturating_add(4)),
            ),
            '"' => (
                TokenKind::String,
                rest.get(1..)
                    .and_then(|body| body.find(['"', '\n']))
                    .map_or(rest.len(), |end| {
                        let closed = rest
                            .get(end.saturating_add(1)..)
                            .is_some_and(|r| r.starts_with('"'));
                        end.saturating_add(if closed { 2 } else { 1 })
                    }),
            ),
            c if c.is_ascii_alphabetic() || c == '_' => (
                TokenKind::Ident,
                rest.find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                    .unwrap_or(rest.len()),
            ),
            c if c.is_ascii_digit() || (c == '.' && next.is_some_and(|n| n.is_ascii_digit())) => {
                (TokenKind::Number, number_len(rest))
            }
            _ => PUNCT3
                .iter()
                .chain(PUNCT2.iter())
                .find(|p| rest.starts_with(**p))
                .map_or_else(
                    || {
                        if c.is_ascii_punctuation() {
                            (TokenKind::Punct, 1)
                        } else {
                            (TokenKind::Other, c.len_utf8())
                        }
                    },
                    |p| (TokenKind::Punct, p.len()),
                ),
        };
        let end = pos.saturating_add(len.max(1));
        let text = src.get(pos..end).unwrap_or("");
        tokens.push(Token { kind, text, line });
        let newlines = u32::try_from(text.matches('\n').count()).unwrap_or(u32::MAX);
        line = line.saturating_add(newlines);
        pos = end;
    }
    tokens
}

fn number_len(rest: &str) -> usize {
    let mut len = 0usize;
    let mut prev = '\0';
    for ch in rest.chars() {
        let exponent_sign = matches!(ch, '+' | '-') && matches!(prev, 'e' | 'E' | 'p' | 'P');
        if !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' || exponent_sign) {
            break;
        }
        // Hex digits `e` followed by a sign are not an exponent, but `0x1e+2` is rare enough that
        // the C rules (which also treat it as one pp-number) are fine here.
        len = len.saturating_add(ch.len_utf8());
        prev = ch;
    }
    len
}

/// Whether `name` is a valid GLSL identifier.
#[must_use]
pub fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_counts_lines() {
        let src = "a /* x\ny */ b // c\n#define X 1.0e-3f\n\"s\"";
        let tokens = tokenize(src);
        let joined: String = tokens.iter().map(|t| t.text).collect();
        assert_eq!(joined, src);
        let b = tokens.iter().find(|t| t.text == "b").unwrap();
        assert_eq!(b.line, 2);
        let num = tokens.iter().find(|t| t.kind == TokenKind::Number).unwrap();
        assert_eq!(num.text, "1.0e-3f");
        assert_eq!(num.line, 3);
    }

    #[test]
    fn multi_char_punctuators() {
        let kinds: Vec<_> = tokenize("a<<=b##c&&d")
            .into_iter()
            .filter(|t| t.kind == TokenKind::Punct)
            .map(|t| t.text)
            .collect();
        assert_eq!(kinds, ["<<=", "##", "&&"]);
    }
}
