//! In-source directives Iris reads from preprocessed GLSL.
//!
//! These are `/* DRAWBUFFERS:01 */`, `/* RENDERTARGETS: 0,1 */` and `const <type> <name> = <value>;` declarations (which packs
//! often place inside comments, e.g. `/* const int colortex0Format = RGBA16F; */`).

use crate::lexer::{Token, TokenKind, tokenize};

/// The render targets a fragment shader writes, in output order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawBuffers {
    /// Colour texture indices; output `i` goes to `colortex<targets[i]>`.
    pub targets: Vec<u32>,
    /// Whether this came from `RENDERTARGETS` (as opposed to `DRAWBUFFERS`).
    pub render_targets_syntax: bool,
}

/// Finds the last `DRAWBUFFERS` or `RENDERTARGETS` directive in a comment.
#[must_use]
pub fn find_draw_buffers(source: &str) -> Option<DrawBuffers> {
    let mut found = None;
    for tok in tokenize(source) {
        if !matches!(tok.kind, TokenKind::BlockComment | TokenKind::LineComment) {
            continue;
        }
        let body = comment_body(tok.text);
        for (keyword, render_targets_syntax) in [("DRAWBUFFERS", false), ("RENDERTARGETS", true)] {
            let Some(at) = body.rfind(keyword) else {
                continue;
            };
            let rest = body.get(at.saturating_add(keyword.len())..).unwrap_or("");
            let Some(rest) = rest.trim_start().strip_prefix(':') else {
                continue;
            };
            let rest = rest.trim();
            let targets = if render_targets_syntax {
                rest.split(',')
                    .map(|n| n.trim().parse().ok())
                    .collect::<Option<Vec<u32>>>()
            } else {
                rest.split_whitespace()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .map(|c| c.to_digit(10))
                    .collect::<Option<Vec<u32>>>()
            };
            if let Some(targets) = targets.filter(|t| !t.is_empty()) {
                found = Some(DrawBuffers {
                    targets,
                    render_targets_syntax,
                });
            }
        }
    }
    found
}

fn comment_body(text: &str) -> &str {
    text.strip_prefix("//")
        .or_else(|| {
            text.strip_prefix("/*")
                .map(|t| t.strip_suffix("*/").unwrap_or(t))
        })
        .unwrap_or(text)
}

/// A `const <type> <name> = <value>;` declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConstDirective {
    /// GLSL type, e.g. `int`, `float`, `bool`, `vec4`.
    pub ty: String,
    /// Name, e.g. `colortex0Format`.
    pub name: String,
    /// The value's tokens joined without spaces, e.g. `RGBA16F` or `vec4(0.0,0.0,0.0,1.0)`.
    pub value: String,
}

/// Finds every `const` declaration in code and inside comments, in source order.
#[must_use]
pub fn find_const_directives(source: &str) -> Vec<ConstDirective> {
    let mut out = Vec::new();
    scan_consts(&tokenize(source), &mut out);
    out
}

fn scan_consts(tokens: &[Token], out: &mut Vec<ConstDirective>) {
    let mut code: Vec<&Token> = Vec::new();
    let flush = |code: &mut Vec<&Token>, out: &mut Vec<ConstDirective>| {
        scan_code(code, out);
        code.clear();
    };
    for tok in tokens {
        match tok.kind {
            TokenKind::BlockComment | TokenKind::LineComment => {
                flush(&mut code, out);
                scan_consts(&tokenize(comment_body(tok.text)), out);
            }
            TokenKind::Whitespace | TokenKind::Newline => {}
            _ => code.push(tok),
        }
    }
    flush(&mut code, out);
}

fn scan_code(code: &[&Token], out: &mut Vec<ConstDirective>) {
    let mut i = 0usize;
    while let Some(tok) = code.get(i) {
        i = i.saturating_add(1);
        if !tok.is_ident("const") {
            continue;
        }
        let (Some(ty), Some(name), Some(eq)) = (
            code.get(i),
            code.get(i.saturating_add(1)),
            code.get(i.saturating_add(2)),
        ) else {
            continue;
        };
        if ty.kind != TokenKind::Ident || name.kind != TokenKind::Ident || !eq.is_punct("=") {
            continue;
        }
        let start = i.saturating_add(3);
        let Some(len) = code
            .get(start..)
            .and_then(|rest| rest.iter().position(|t| t.is_punct(";")))
        else {
            continue;
        };
        let value: String = code
            .get(start..start.saturating_add(len))
            .unwrap_or(&[])
            .iter()
            .map(|t| t.text)
            .collect();
        out.push(ConstDirective {
            ty: ty.text.to_owned(),
            name: name.text.to_owned(),
            value,
        });
        i = start.saturating_add(len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_draw_buffer_directive_wins() {
        let src = "/* DRAWBUFFERS:0123 */\nvoid main() {}\n/* RENDERTARGETS: 4, 5 */\n";
        assert_eq!(
            find_draw_buffers(src),
            Some(DrawBuffers {
                targets: vec![4, 5],
                render_targets_syntax: true
            })
        );
        assert_eq!(
            find_draw_buffers("// DRAWBUFFERS:72\n").unwrap().targets,
            [7, 2]
        );
        assert_eq!(find_draw_buffers("/* DRAWBUFFERS: */"), None);
    }

    #[test]
    fn const_directives_in_code_and_comments() {
        let src = "/*\nconst int colortex0Format = RGBA16F;\nconst vec4 colortex1ClearColor = vec4(0.0, 0.0, 0.0, 1.0);\n*/\nconst float sunPathRotation = -30.0;\nconst bool colortex2Clear = false; // comment\nfloat f() { const float local = 1.0; return local; }";
        let found: Vec<(String, String)> = find_const_directives(src)
            .into_iter()
            .map(|d| (d.name, d.value))
            .collect();
        assert_eq!(
            found,
            [
                ("colortex0Format".to_owned(), "RGBA16F".to_owned()),
                (
                    "colortex1ClearColor".to_owned(),
                    "vec4(0.0,0.0,0.0,1.0)".to_owned()
                ),
                ("sunPathRotation".to_owned(), "-30.0".to_owned()),
                ("colortex2Clear".to_owned(), "false".to_owned()),
                ("local".to_owned(), "1.0".to_owned()),
            ]
        );
    }
}
