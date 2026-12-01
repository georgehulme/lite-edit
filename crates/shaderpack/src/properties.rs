//! A Java `.properties` parser (the format of `shaders.properties`, `block.properties`, ...).

/// One `key = value` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Property {
    /// The key, with escapes resolved.
    pub key: String,
    /// The value, with escapes and line continuations resolved and outer whitespace trimmed.
    pub value: String,
    /// 1-based line where the entry starts.
    pub line: u32,
}

/// Parses `.properties` text.
///
/// Comment lines start with `#` or `!`; a line ending in an odd
/// number of backslashes continues on the next line; keys end at the first unescaped `=`, `:` or
/// whitespace. Never fails: malformed lines become keys with empty values.
#[must_use]
pub fn parse_properties(text: &str) -> Vec<Property> {
    let mut properties = Vec::new();
    let mut lines = text.lines().enumerate();
    while let Some((index, raw)) = lines.next() {
        let trimmed = raw.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('!') {
            continue;
        }
        let mut logical = String::from(trimmed);
        while ends_with_continuation(&logical) {
            logical.pop();
            match lines.next() {
                Some((_, next)) => logical.push_str(next.trim_start()),
                None => break,
            }
        }
        let (key, value) = split_entry(&logical);
        properties.push(Property {
            key: unescape(&key),
            value: unescape(value.trim()).trim().to_owned(),
            line: u32::try_from(index.saturating_add(1)).unwrap_or(u32::MAX),
        });
    }
    properties
}

fn ends_with_continuation(line: &str) -> bool {
    line.chars().rev().take_while(|c| *c == '\\').count() % 2 == 1
}

fn split_entry(line: &str) -> (String, &str) {
    let mut key = String::new();
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        if escaped {
            key.push('\\');
            key.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '=' | ':' => return (key, line.get(index.saturating_add(1)..).unwrap_or("")),
            c if c.is_whitespace() => {
                let rest = line.get(index..).unwrap_or("").trim_start();
                let rest = rest.strip_prefix(['=', ':']).unwrap_or(rest);
                return (key, rest);
            }
            c => key.push(c),
        }
    }
    (key, "")
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('f') => out.push('\u{c}'),
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    out.push(c);
                }
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_separators_comments_and_continuations() {
        let text = "# comment\n! also\nscreen = <profile> A \\\n    B\nkey:value\nspaced  value here\nblock.1=minecraft:stone:axis=y\nescaped\\=key = \\u0041\n";
        let props = parse_properties(text);
        let pairs: Vec<(&str, &str, u32)> = props
            .iter()
            .map(|p| (p.key.as_str(), p.value.as_str(), p.line))
            .collect();
        assert_eq!(
            pairs,
            [
                ("screen", "<profile> A B", 3),
                ("key", "value", 5),
                ("spaced", "value here", 6),
                ("block.1", "minecraft:stone:axis=y", 7),
                ("escaped=key", "A", 8),
            ]
        );
    }
}
