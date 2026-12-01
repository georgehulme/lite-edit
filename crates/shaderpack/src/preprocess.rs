//! A C-style preprocessor for pack GLSL and `.properties` files.
//!
//! Pack GLSL is preprocessed before patching, exactly as Iris does: `#include` is resolved
//! (absolute paths from `shaders/`, relative paths from the including file), conditionals are
//! evaluated against the option and environment macros, and macros are fully expanded. Comments
//! in active code are kept because `/* DRAWBUFFERS:... */` and friends live in them. The output
//! carries `#line <line> <file-id>` directives so driver error messages can be mapped back to
//! pack files with [`SourceMap::map_log`].

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::rc::Rc;

use crate::diagnostics::{Diagnostic, Severity, SourceLocation, resolve_path};
use crate::lexer::{Token, TokenKind, tokenize};

/// Supplies file contents by path relative to the pack's `shaders/` directory.
pub trait SourceProvider {
    /// Returns the text of `path`, or `None` when it does not exist.
    fn read_source(&self, path: &str) -> Option<String>;
}

impl<F: Fn(&str) -> Option<String>> SourceProvider for F {
    fn read_source(&self, path: &str) -> Option<String> {
        self(path)
    }
}

/// Macros to predefine, by name. Values are macro bodies (`""` for flag macros).
pub type Defines = BTreeMap<String, String>;

/// The files that make up a preprocessed source, indexed by the file id used in `#line`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceMap {
    files: Vec<String>,
}

impl SourceMap {
    /// All files, in file-id order.
    #[must_use]
    pub fn files(&self) -> &[String] {
        &self.files
    }

    /// The path of file `id`.
    #[must_use]
    pub fn path(&self, id: u32) -> Option<&str> {
        self.files
            .get(usize::try_from(id).ok()?)
            .map(String::as_str)
    }

    fn intern(&mut self, path: &str) -> u32 {
        let index = self
            .files
            .iter()
            .position(|file| file == path)
            .unwrap_or_else(|| {
                self.files.push(path.to_owned());
                self.files.len().saturating_sub(1)
            });
        u32::try_from(index).unwrap_or(u32::MAX)
    }

    /// Rewrites `<file-id>:<line>` (Mesa, Apple, AMD) and `<file-id>(<line>)` (NVIDIA) references
    /// in a driver info log to `<path>:<line>`.
    #[must_use]
    pub fn map_log(&self, log: &str) -> String {
        log.lines()
            .map(|line| self.map_log_line(line))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn map_log_line(&self, line: &str) -> String {
        let bytes: Vec<char> = line.chars().collect();
        let mut start = 0usize;
        while start < bytes.len() {
            let at_boundary = start == 0
                || bytes
                    .get(start.wrapping_sub(1))
                    .is_some_and(|c| !c.is_ascii_alphanumeric());
            if at_boundary
                && let Some((end, file, line_no)) = parse_log_ref(&bytes, start)
                && let Some(path) = self.path(file)
            {
                let before: String = bytes.iter().take(start).collect();
                let after: String = bytes.iter().skip(end).collect();
                return format!("{before}{path}:{line_no}{after}");
            }
            start = start.saturating_add(1);
        }
        line.to_owned()
    }
}

/// Parses `D+:D+` or `D+(D+)` starting at `start`; returns (end, file, line).
fn parse_log_ref(chars: &[char], start: usize) -> Option<(usize, u32, u32)> {
    let digits = |from: usize| -> (usize, Option<u32>) {
        let end = chars
            .iter()
            .skip(from)
            .position(|c| !c.is_ascii_digit())
            .map_or(chars.len(), |n| from.saturating_add(n));
        let text: String = chars
            .iter()
            .skip(from)
            .take(end.saturating_sub(from))
            .collect();
        (end, text.parse().ok())
    };
    let (sep, file) = digits(start);
    let file = file?;
    let open = *chars.get(sep)?;
    if open != ':' && open != '(' {
        return None;
    }
    let (end, line) = digits(sep.saturating_add(1));
    let line = line?;
    if open == '(' {
        if chars.get(end) != Some(&')') {
            return None;
        }
        return Some((end.saturating_add(1), file, line));
    }
    Some((end, file, line))
}

/// The `#version` directive of a preprocessed GLSL source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionDirective {
    /// The version number, e.g. `120` or `330`.
    pub number: u32,
    /// `core`, `compatibility` or `es`, when given.
    pub profile: Option<String>,
    /// Where the directive was.
    pub location: SourceLocation,
}

/// An `#extension` directive of a preprocessed GLSL source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtensionDirective {
    /// The extension name, e.g. `GL_ARB_shader_texture_lod`.
    pub name: String,
    /// `enable`, `require`, `warn` or `disable`.
    pub behavior: String,
    /// Where the directive was.
    pub location: SourceLocation,
}

/// The result of preprocessing a GLSL entry file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preprocessed {
    /// The (first) `#version` directive, which is removed from [`Preprocessed::body`].
    pub version: Option<VersionDirective>,
    /// `#extension` directives in order, also removed from the body.
    pub extensions: Vec<ExtensionDirective>,
    /// Fully expanded GLSL without `#version`/`#extension`, starting with a `#line` directive.
    pub body: String,
    /// File ids used by the body's `#line` directives.
    pub source_map: SourceMap,
    /// Non-fatal problems.
    pub diagnostics: Vec<Diagnostic>,
}

/// A fatal preprocessing error.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PreprocessError {
    /// The entry file does not exist.
    #[error("cannot read `{0}`")]
    MissingEntry(String),
    /// An `#include` names a file that does not exist (or escapes `shaders/`).
    #[error("{location}: cannot find included file `{path}`")]
    IncludeNotFound {
        /// The include target as written.
        path: String,
        /// The `#include` directive.
        location: SourceLocation,
    },
    /// A file includes itself, directly or indirectly.
    #[error("{location}: include cycle {}", chain.join(" -> "))]
    IncludeCycle {
        /// The include stack, ending with the file that closes the cycle.
        chain: Vec<String>,
        /// The `#include` directive that closes the cycle.
        location: SourceLocation,
    },
    /// A malformed or unbalanced directive.
    #[error("{location}: {message}")]
    Directive {
        /// What is wrong.
        message: String,
        /// The directive.
        location: SourceLocation,
    },
    /// An `#error` directive in active code.
    #[error("{location}: #error {message}")]
    ErrorDirective {
        /// The directive's text.
        message: String,
        /// The directive.
        location: SourceLocation,
    },
}

/// Preprocesses the GLSL file `entry` (a path relative to `shaders/`).
///
/// # Errors
///
/// Fails on missing files, include cycles, unbalanced conditionals, malformed `#define`s,
/// unterminated macro invocations and `#error`.
pub fn preprocess_glsl(
    provider: &dyn SourceProvider,
    entry: &str,
    defines: &Defines,
) -> Result<Preprocessed, PreprocessError> {
    let text = provider
        .read_source(entry)
        .ok_or_else(|| PreprocessError::MissingEntry(entry.to_owned()))?;
    let mut engine = Engine::new(Mode::Glsl, Some(provider), defines);
    engine.stack.push(entry.to_owned());
    engine.process_file(entry, &text)?;
    Ok(Preprocessed {
        version: engine.version,
        extensions: engine.extensions,
        body: engine.out,
        source_map: engine.map,
        diagnostics: engine.diagnostics,
    })
}

/// Preprocesses a `.properties` file.
///
/// Evaluates `#if`/`#ifdef`/`#define`, blanks inactive lines and keeps the line count, so line `n` of the result is line `n` of the input. Lines starting
/// with `#` that are not directives (written without a space after `#`) are comments.
///
/// # Errors
///
/// Fails on unbalanced conditionals and `#error`.
pub fn preprocess_properties(
    text: &str,
    path: &str,
    defines: &Defines,
) -> Result<(String, Vec<Diagnostic>), PreprocessError> {
    let mut engine = Engine::new(Mode::Properties, None, defines);
    engine.process_file(path, text)?;
    Ok((engine.out, engine.diagnostics))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Glsl,
    Properties,
}

type HideSet = Rc<Vec<Rc<str>>>;

#[derive(Clone, Debug)]
struct PTok {
    kind: TokenKind,
    text: Rc<str>,
    space: bool,
    hide: Option<HideSet>,
}

impl PTok {
    fn new(kind: TokenKind, text: &str, space: bool) -> Self {
        Self {
            kind,
            text: Rc::from(text),
            space,
            hide: None,
        }
    }

    fn hidden(&self, name: &str) -> bool {
        self.hide
            .as_ref()
            .is_some_and(|set| set.iter().any(|n| &**n == name))
    }

    fn is_punct(&self, p: &str) -> bool {
        self.kind == TokenKind::Punct && &*self.text == p
    }

    const fn is_trivia(&self) -> bool {
        matches!(
            self.kind,
            TokenKind::Whitespace
                | TokenKind::Newline
                | TokenKind::LineComment
                | TokenKind::BlockComment
        )
    }
}

#[derive(Clone, Debug)]
struct Macro {
    params: Option<Vec<String>>,
    body: Vec<PTok>,
}

/// Where an `#if` group stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Branch {
    /// No branch taken yet; the current one is inactive.
    Waiting,
    /// The current branch is active.
    Active,
    /// A branch was taken already (or the parent is inactive).
    Done,
}

struct Cond {
    branch: Branch,
    seen_else: bool,
}

const MAX_INCLUDE_DEPTH: usize = 64;
const MAX_EXPANSION_STEPS: u64 = 5_000_000;
const MAX_MERGED_LINES: usize = 256;

struct Engine<'p> {
    mode: Mode,
    provider: Option<&'p dyn SourceProvider>,
    macros: HashMap<String, Macro>,
    map: SourceMap,
    out: String,
    cursor: Option<(u32, u32)>,
    stack: Vec<String>,
    once: HashSet<String>,
    version: Option<VersionDirective>,
    extensions: Vec<ExtensionDirective>,
    diagnostics: Vec<Diagnostic>,
    steps: u64,
}

struct Ctx {
    file: u32,
    line: u32,
}

impl<'p> Engine<'p> {
    fn new(mode: Mode, provider: Option<&'p dyn SourceProvider>, defines: &Defines) -> Self {
        let macros = defines
            .iter()
            .map(|(name, body)| {
                (
                    name.clone(),
                    Macro {
                        params: None,
                        body: to_ptoks(&tokenize(body), true),
                    },
                )
            })
            .collect();
        Self {
            mode,
            provider,
            macros,
            map: SourceMap::default(),
            out: String::new(),
            cursor: None,
            stack: Vec::new(),
            once: HashSet::new(),
            version: None,
            extensions: Vec::new(),
            diagnostics: Vec::new(),
            steps: 0,
        }
    }

    fn emit(&mut self, file: u32, line: u32, content: &str) {
        if self.mode == Mode::Glsl && self.cursor != Some((file, line)) {
            let _ = writeln!(self.out, "#line {line} {file}");
        }
        self.out.push_str(content);
        self.out.push('\n');
        let newlines = u32::try_from(content.matches('\n').count()).unwrap_or(0);
        self.cursor = Some((file, line.saturating_add(newlines).saturating_add(1)));
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one match over directive kinds reads best in one place"
    )]
    fn process_file(&mut self, path: &str, text: &str) -> Result<(), PreprocessError> {
        let file = self.map.intern(path);
        let text = splice_lines(&text.replace("\r\n", "\n"));
        let tokens = tokenize(&text);
        let lines = split_lines(&tokens);
        let mut conds: Vec<Cond> = Vec::new();
        let mut index = 0usize;
        while let Some((line_no, toks)) = lines.get(index) {
            let line_no = *line_no;
            let location = SourceLocation::new(path, line_no);
            let active = conds.last().is_none_or(|c| c.branch == Branch::Active);
            index = index.saturating_add(1);
            let Some((name, rest)) = self.directive(toks) else {
                if !active {
                    self.emit(file, line_no, "");
                } else if self.mode == Mode::Properties {
                    let raw: String = toks.iter().map(|t| t.text).collect();
                    self.emit(file, line_no, &raw);
                } else {
                    let consumed = self.text_line(file, line_no, toks, &lines, index, &location)?;
                    index = index.saturating_add(consumed);
                }
                continue;
            };
            let mut emitted = false;
            match name {
                "if" | "ifdef" | "ifndef" => {
                    let branch = if !active {
                        Branch::Done
                    } else if self.condition(name, rest, file, &location) {
                        Branch::Active
                    } else {
                        Branch::Waiting
                    };
                    conds.push(Cond {
                        branch,
                        seen_else: false,
                    });
                }
                "elif" => {
                    let Some(frame) = conds.last() else {
                        return Err(directive_error("#elif without #if", location));
                    };
                    if frame.seen_else {
                        return Err(directive_error("#elif after #else", location));
                    }
                    let branch = match frame.branch {
                        Branch::Waiting if self.condition("if", rest, file, &location) => {
                            Branch::Active
                        }
                        Branch::Waiting => Branch::Waiting,
                        Branch::Active | Branch::Done => Branch::Done,
                    };
                    if let Some(frame) = conds.last_mut() {
                        frame.branch = branch;
                    }
                }
                "else" => {
                    let Some(frame) = conds.last_mut() else {
                        return Err(directive_error("#else without #if", location));
                    };
                    if frame.seen_else {
                        return Err(directive_error("duplicate #else", location));
                    }
                    frame.branch = if frame.branch == Branch::Waiting {
                        Branch::Active
                    } else {
                        Branch::Done
                    };
                    frame.seen_else = true;
                }
                "endif" => {
                    if conds.pop().is_none() {
                        return Err(directive_error("#endif without #if", location));
                    }
                }
                _ if !active => {}
                "define" => self.define(rest, &location)?,
                "undef" => {
                    if let Some(name) = rest.iter().find(|t| !t.is_trivia()) {
                        self.macros.remove(name.text);
                    }
                }
                "error" => {
                    let message: String = rest.iter().map(|t| t.text).collect();
                    return Err(PreprocessError::ErrorDirective {
                        message: message.trim().to_owned(),
                        location,
                    });
                }
                "warning" if self.mode == Mode::Glsl => {
                    let message: String = rest.iter().map(|t| t.text).collect();
                    self.diagnostics.push(
                        Diagnostic::new(Severity::Warning, format!("#warning {}", message.trim()))
                            .at(location),
                    );
                }
                "include" if self.mode == Mode::Glsl => {
                    self.include(rest, path, location)?;
                    emitted = true;
                }
                "version" if self.mode == Mode::Glsl => self.version(rest, location),
                "extension" if self.mode == Mode::Glsl => {
                    let words: Vec<&str> = rest
                        .iter()
                        .filter(|t| !t.is_trivia() && !t.is_punct(":"))
                        .map(|t| t.text)
                        .collect();
                    if let [name, behavior, ..] = words.as_slice() {
                        self.extensions.push(ExtensionDirective {
                            name: (*name).to_owned(),
                            behavior: (*behavior).to_owned(),
                            location,
                        });
                    }
                }
                "pragma"
                    if self.mode == Mode::Glsl
                        && rest
                            .iter()
                            .find(|t| !t.is_trivia())
                            .is_some_and(|t| t.text == "once") =>
                {
                    self.once.insert(path.to_owned());
                }
                "line" if self.mode == Mode::Glsl => {
                    self.diagnostics.push(
                        Diagnostic::new(Severity::Warning, "#line in pack source is ignored")
                            .at(location),
                    );
                }
                _ if self.mode == Mode::Glsl => {
                    let raw: String = toks.iter().map(|t| t.text).collect();
                    self.emit(file, line_no, &raw);
                    emitted = true;
                }
                _ => {}
            }
            if !emitted {
                self.emit(file, line_no, "");
            }
        }
        if !conds.is_empty() {
            let last = lines.last().map_or(1, |(line, _)| *line);
            return Err(directive_error(
                "unterminated #if",
                SourceLocation::new(path, last),
            ));
        }
        Ok(())
    }

    /// Splits a directive line into its name and remaining tokens.
    fn directive<'t, 'a>(&self, toks: &'t [Token<'a>]) -> Option<(&'a str, &'t [Token<'a>])> {
        let start = toks.iter().position(|t| !t.is_trivia())?;
        if !toks.get(start)?.is_punct("#") {
            return None;
        }
        let after_hash = toks.get(start.saturating_add(1)..)?;
        let name_at = after_hash.iter().position(|t| !t.is_trivia());
        let Some(name_at) = name_at else {
            return Some(("", &[]));
        };
        if self.mode == Mode::Properties && name_at != 0 {
            return None;
        }
        let name = after_hash.get(name_at)?;
        if name.kind != TokenKind::Ident {
            return if self.mode == Mode::Properties {
                None
            } else {
                Some(("", &[]))
            };
        }
        if self.mode == Mode::Properties
            && !matches!(
                name.text,
                "if" | "ifdef"
                    | "ifndef"
                    | "elif"
                    | "else"
                    | "endif"
                    | "define"
                    | "undef"
                    | "error"
            )
        {
            return None;
        }
        Some((name.text, after_hash.get(name_at.saturating_add(1)..)?))
    }

    fn condition(
        &mut self,
        kind: &str,
        rest: &[Token],
        file: u32,
        location: &SourceLocation,
    ) -> bool {
        if kind != "if" {
            let defined = rest
                .iter()
                .find(|t| !t.is_trivia())
                .is_some_and(|t| self.macros.contains_key(t.text));
            return defined == (kind == "ifdef");
        }
        let ctx = Ctx {
            file,
            line: location.line,
        };
        let result = self
            .replace_defined(rest)
            .and_then(|toks| self.expand(toks, &ctx))
            .and_then(|toks| {
                let toks: Vec<PTok> = toks.into_iter().filter(|t| !t.is_trivia()).collect();
                eval_expression(&toks)
            });
        match result {
            Ok(value) => value.truthy(),
            Err(message) => {
                self.diagnostics.push(
                    Diagnostic::new(
                        Severity::Error,
                        format!("cannot evaluate #if ({message}); treating it as false"),
                    )
                    .at(location.clone()),
                );
                false
            }
        }
    }

    fn replace_defined(&self, rest: &[Token]) -> Result<Vec<PTok>, String> {
        let toks = to_ptoks(rest, true);
        let mut out = Vec::with_capacity(toks.len());
        let mut iter = toks.into_iter();
        while let Some(tok) = iter.next() {
            if tok.kind != TokenKind::Ident || &*tok.text != "defined" {
                out.push(tok);
                continue;
            }
            let mut name = iter.next().ok_or("`defined` without a name")?;
            let parenthesised = name.is_punct("(");
            if parenthesised {
                name = iter.next().ok_or("`defined(` without a name")?;
            }
            if parenthesised && !iter.next().is_some_and(|t| t.is_punct(")")) {
                return Err("`defined(` without `)`".to_owned());
            }
            let value = if self.macros.contains_key(&*name.text) {
                "1"
            } else {
                "0"
            };
            out.push(PTok::new(TokenKind::Number, value, tok.space));
        }
        Ok(out)
    }

    fn define(&mut self, rest: &[Token], location: &SourceLocation) -> Result<(), PreprocessError> {
        let start = rest.iter().position(|t| !t.is_trivia());
        let Some(name) = start.and_then(|s| rest.get(s)) else {
            return Err(directive_error("#define without a name", location.clone()));
        };
        if name.kind != TokenKind::Ident {
            return Err(directive_error(
                format!("invalid macro name `{}`", name.text),
                location.clone(),
            ));
        }
        let mut body_start = start.unwrap_or(0).saturating_add(1);
        let params = if rest.get(body_start).is_some_and(|t| t.is_punct("(")) {
            let mut names = Vec::new();
            let mut closed = false;
            body_start = body_start.saturating_add(1);
            while let Some(tok) = rest.get(body_start) {
                body_start = body_start.saturating_add(1);
                if tok.is_punct(")") {
                    closed = true;
                    break;
                }
                if tok.kind == TokenKind::Ident {
                    names.push(tok.text.to_owned());
                } else if !tok.is_trivia() && !tok.is_punct(",") && !tok.is_punct("...") {
                    return Err(directive_error(
                        format!("invalid parameter `{}` in macro `{}`", tok.text, name.text),
                        location.clone(),
                    ));
                }
            }
            if !closed {
                return Err(directive_error(
                    format!("unterminated parameter list in macro `{}`", name.text),
                    location.clone(),
                ));
            }
            Some(names)
        } else {
            None
        };
        let body = to_ptoks(rest.get(body_start..).unwrap_or(&[]), true);
        self.macros
            .insert(name.text.to_owned(), Macro { params, body });
        Ok(())
    }

    fn include(
        &mut self,
        rest: &[Token],
        path: &str,
        location: SourceLocation,
    ) -> Result<(), PreprocessError> {
        let raw: String = rest.iter().map(|t| t.text).collect();
        let raw = raw.trim();
        let target = raw
            .strip_prefix('"')
            .and_then(|r| r.split('"').next())
            .or_else(|| raw.strip_prefix('<').and_then(|r| r.split('>').next()))
            .ok_or_else(|| {
                directive_error(format!("malformed #include {raw}"), location.clone())
            })?;
        let not_found = || PreprocessError::IncludeNotFound {
            path: target.to_owned(),
            location: location.clone(),
        };
        let resolved = resolve_path(path, target).ok_or_else(not_found)?;
        if self.stack.contains(&resolved) {
            let mut chain = self.stack.clone();
            chain.push(resolved);
            return Err(PreprocessError::IncludeCycle { chain, location });
        }
        if self.once.contains(&resolved) {
            return Ok(());
        }
        if self.stack.len() >= MAX_INCLUDE_DEPTH {
            return Err(directive_error("#include nested too deeply", location));
        }
        let text = self
            .provider
            .and_then(|p| p.read_source(&resolved))
            .ok_or_else(not_found)?;
        self.stack.push(resolved.clone());
        let result = self.process_file(&resolved, &text);
        self.stack.pop();
        result
    }

    fn version(&mut self, rest: &[Token], location: SourceLocation) {
        let words: Vec<&str> = rest
            .iter()
            .filter(|t| !t.is_trivia())
            .map(|t| t.text)
            .collect();
        let Some(number) = words.first().and_then(|w| w.parse().ok()) else {
            self.diagnostics
                .push(Diagnostic::new(Severity::Error, "malformed #version").at(location));
            return;
        };
        if self.version.is_some() {
            self.diagnostics.push(
                Diagnostic::new(Severity::Warning, "duplicate #version ignored").at(location),
            );
            return;
        }
        self.version = Some(VersionDirective {
            number,
            profile: words.get(1).map(|p| (*p).to_owned()),
            location,
        });
    }

    /// Emits an active text line (merging following lines when a macro call spans them) and
    /// returns how many extra lines were consumed.
    fn text_line(
        &mut self,
        file: u32,
        line_no: u32,
        toks: &[Token],
        lines: &[(u32, &[Token])],
        next: usize,
        location: &SourceLocation,
    ) -> Result<usize, PreprocessError> {
        let needs_expansion = toks.iter().any(|t| {
            t.kind == TokenKind::Ident
                && (self.macros.contains_key(t.text)
                    || matches!(t.text, "__LINE__" | "__FILE__" | "__VERSION__"))
        });
        if !needs_expansion {
            let raw: String = toks.iter().map(|t| t.text).collect();
            self.emit(file, line_no, &raw);
            return Ok(0);
        }
        let mut merged: Vec<Token> = toks.to_vec();
        let mut consumed = 0usize;
        while self.pending_call(&merged) && consumed < MAX_MERGED_LINES {
            let Some((_, more)) = lines.get(next.saturating_add(consumed)) else {
                break;
            };
            if self.directive(more).is_some() {
                break;
            }
            merged.retain(|t| t.kind != TokenKind::LineComment);
            merged.push(Token {
                kind: TokenKind::Whitespace,
                text: " ",
                line: line_no,
            });
            merged.extend(more.iter().filter(|t| t.kind != TokenKind::LineComment));
            consumed = consumed.saturating_add(1);
        }
        let indent: String = merged
            .iter()
            .take_while(|t| t.kind == TokenKind::Whitespace)
            .map(|t| t.text)
            .collect();
        let ctx = Ctx {
            file,
            line: line_no,
        };
        let expanded = self
            .expand(to_ptoks(&merged, false), &ctx)
            .map_err(|message| directive_error(message, location.clone()))?;
        let mut text = indent;
        let mut prev: Option<&PTok> = None;
        for tok in &expanded {
            if let Some(prev) = prev
                && (tok.space || needs_separator(prev, tok))
            {
                text.push(' ');
            }
            text.push_str(&tok.text);
            prev = Some(tok);
        }
        self.emit(file, line_no, &text);
        Ok(consumed)
    }

    /// Whether the line ends inside the argument list of a function-like macro call.
    fn pending_call(&self, toks: &[Token]) -> bool {
        let mut depth: Option<u32> = None;
        let mut iter = toks.iter().filter(|t| !t.is_trivia()).peekable();
        while let Some(tok) = iter.next() {
            if let Some(d) = depth {
                if tok.is_punct("(") {
                    depth = Some(d.saturating_add(1));
                } else if tok.is_punct(")") {
                    depth = d.checked_sub(1).filter(|d| *d > 0);
                }
            } else {
                let function_like = tok.kind == TokenKind::Ident
                    && self
                        .macros
                        .get(tok.text)
                        .is_some_and(|m| m.params.is_some());
                if function_like && iter.peek().is_some_and(|t| t.is_punct("(")) {
                    iter.next();
                    depth = Some(1);
                }
            }
        }
        depth.is_some()
    }

    fn expand(&mut self, tokens: Vec<PTok>, ctx: &Ctx) -> Result<Vec<PTok>, String> {
        let mut input: VecDeque<PTok> = tokens.into();
        let mut out = Vec::with_capacity(input.len());
        while let Some(tok) = input.pop_front() {
            self.steps = self.steps.saturating_add(1);
            if self.steps > MAX_EXPANSION_STEPS {
                return Err("macro expansion does not terminate".to_owned());
            }
            if tok.kind != TokenKind::Ident || tok.hidden(&tok.text) {
                out.push(tok);
                continue;
            }
            let Some(mac) = self.macros.get(&*tok.text).cloned() else {
                out.push(self.special(tok, ctx));
                continue;
            };
            let name: Rc<str> = Rc::clone(&tok.text);
            let mut hide: Vec<Rc<str>> = tok.hide.as_deref().cloned().unwrap_or_default();
            hide.push(Rc::clone(&name));
            let hide = Rc::new(hide);
            let substituted = match &mac.params {
                None => mac.body.clone(),
                Some(params) => {
                    let Some(open) = input.iter().position(|t| !t.is_trivia()) else {
                        out.push(tok);
                        continue;
                    };
                    if !input.get(open).is_some_and(|t| t.is_punct("(")) {
                        out.push(tok);
                        continue;
                    }
                    input.drain(..=open);
                    let args = collect_args(&mut input)
                        .ok_or_else(|| format!("unterminated call to macro `{name}`"))?;
                    let args = match (params.len(), args.len()) {
                        (0, 1) if args.first().is_some_and(Vec::is_empty) => Vec::new(),
                        (p, a) if p == a => args,
                        (p, a) => {
                            return Err(format!(
                                "macro `{name}` takes {p} arguments but {a} were given"
                            ));
                        }
                    };
                    self.substitute(&mac.body, params, &args, ctx)?
                }
            };
            for (i, mut sub) in substituted.into_iter().enumerate().rev() {
                if i == 0 {
                    sub.space = tok.space;
                }
                let mut set: Vec<Rc<str>> = sub.hide.as_deref().cloned().unwrap_or_default();
                set.extend(hide.iter().cloned());
                sub.hide = Some(Rc::new(set));
                input.push_front(sub);
            }
        }
        Ok(out)
    }

    fn special(&self, tok: PTok, ctx: &Ctx) -> PTok {
        let value = match &*tok.text {
            "__LINE__" => ctx.line.to_string(),
            "__FILE__" => ctx.file.to_string(),
            "__VERSION__" => self.version.as_ref().map_or(110, |v| v.number).to_string(),
            _ => return tok,
        };
        PTok::new(TokenKind::Number, &value, tok.space)
    }

    fn substitute(
        &mut self,
        body: &[PTok],
        params: &[String],
        args: &[Vec<PTok>],
        ctx: &Ctx,
    ) -> Result<Vec<PTok>, String> {
        let arg_of = |tok: &PTok| -> Option<&Vec<PTok>> {
            if tok.kind != TokenKind::Ident {
                return None;
            }
            params
                .iter()
                .position(|p| *p == *tok.text)
                .and_then(|i| args.get(i))
        };
        let mut result: Vec<PTok> = Vec::new();
        let mut index = 0usize;
        while let Some(tok) = body.get(index) {
            index = index.saturating_add(1);
            if tok.is_punct("#")
                && let Some(arg) = body.get(index).and_then(arg_of)
            {
                index = index.saturating_add(1);
                let text: String = arg
                    .iter()
                    .enumerate()
                    .map(|(i, t)| {
                        if i > 0 && t.space {
                            format!(" {}", t.text)
                        } else {
                            t.text.to_string()
                        }
                    })
                    .collect();
                let quoted = format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""));
                result.push(PTok::new(TokenKind::String, &quoted, tok.space));
                continue;
            }
            if tok.is_punct("##") {
                let Some(rhs_tok) = body.get(index) else {
                    continue;
                };
                index = index.saturating_add(1);
                let mut rhs: Vec<PTok> = arg_of(rhs_tok)
                    .cloned()
                    .unwrap_or_else(|| vec![rhs_tok.clone()]);
                let lhs = result.pop();
                match (lhs, rhs.first().cloned()) {
                    (Some(lhs), Some(first)) => {
                        let joined = format!("{}{}", lhs.text, first.text);
                        let kind = tokenize(&joined)
                            .first()
                            .map_or(TokenKind::Other, |t| t.kind);
                        result.push(PTok::new(kind, &joined, lhs.space));
                        rhs.remove(0);
                        result.extend(rhs);
                    }
                    (Some(lhs), None) => result.push(lhs),
                    (None, _) => result.extend(rhs),
                }
                continue;
            }
            if let Some(arg) = arg_of(tok) {
                let pasted = body.get(index).is_some_and(|t| t.is_punct("##"));
                let mut replacement = if pasted {
                    arg.clone()
                } else {
                    self.expand(arg.clone(), ctx)?
                };
                if let Some(first) = replacement.first_mut() {
                    first.space = tok.space;
                }
                result.extend(replacement);
                continue;
            }
            result.push(tok.clone());
        }
        Ok(result)
    }
}

fn directive_error(message: impl Into<String>, location: SourceLocation) -> PreprocessError {
    PreprocessError::Directive {
        message: message.into(),
        location,
    }
}

/// Collects macro arguments after the opening `(`; `None` when the call is unterminated.
fn collect_args(input: &mut VecDeque<PTok>) -> Option<Vec<Vec<PTok>>> {
    let mut args = vec![Vec::new()];
    let mut depth = 0u32;
    let mut pending_space = false;
    while let Some(tok) = input.pop_front() {
        if tok.is_trivia() {
            pending_space = true;
            continue;
        }
        if tok.is_punct(")") && depth == 0 {
            return Some(args);
        }
        if tok.is_punct(",") && depth == 0 {
            args.push(Vec::new());
            pending_space = false;
            continue;
        }
        if tok.is_punct("(") {
            depth = depth.saturating_add(1);
        } else if tok.is_punct(")") {
            depth = depth.saturating_sub(1);
        }
        let current = args.last_mut()?;
        let mut tok = tok;
        tok.space = !current.is_empty() && (tok.space || pending_space);
        pending_space = false;
        current.push(tok);
    }
    None
}

/// Converts lexer tokens to preprocessing tokens. With `strip`, comments and whitespace are
/// folded into the `space` flag; otherwise comments are kept (they carry pack directives).
fn to_ptoks(tokens: &[Token], strip: bool) -> Vec<PTok> {
    let mut out = Vec::with_capacity(tokens.len());
    let mut space = false;
    for tok in tokens {
        let drop = match tok.kind {
            TokenKind::Whitespace | TokenKind::Newline => true,
            TokenKind::LineComment | TokenKind::BlockComment => strip,
            _ => false,
        };
        if drop {
            space = true;
            continue;
        }
        out.push(PTok::new(tok.kind, tok.text, space));
        space = false;
    }
    out
}

/// Whether two adjacent tokens would lex differently if printed without a space.
fn needs_separator(prev: &PTok, next: &PTok) -> bool {
    let word = |k: TokenKind| matches!(k, TokenKind::Ident | TokenKind::Number);
    if word(prev.kind) && word(next.kind) {
        return true;
    }
    if prev.kind == TokenKind::Punct && next.kind == TokenKind::Punct {
        let joined = format!("{}{}", prev.text, next.text);
        return tokenize(&joined).len() == 1 || joined.contains("//") || joined.contains("/*");
    }
    false
}

/// Joins backslash-continued lines, padding with newlines so later line numbers stay correct.
fn splice_lines(text: &str) -> String {
    if !text.contains("\\\n") {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut pending = 0usize;
    for line in text.split_inclusive('\n') {
        let body = line.strip_suffix('\n');
        if let Some(joined) = body.and_then(|b| b.strip_suffix('\\')) {
            out.push_str(joined);
            pending = pending.saturating_add(1);
            continue;
        }
        out.push_str(body.unwrap_or(line));
        if body.is_some() {
            out.push('\n');
        }
        for _ in 0..pending {
            out.push('\n');
        }
        pending = 0;
    }
    out
}

/// Groups tokens into lines (without the newline token), keyed by the starting line number. A
/// block comment spanning lines stays inside the line where it starts.
fn split_lines<'t, 'a>(tokens: &'t [Token<'a>]) -> Vec<(u32, &'t [Token<'a>])> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    for (i, tok) in tokens.iter().enumerate() {
        if tok.kind == TokenKind::Newline {
            let line = tokens.get(start).map_or(tok.line, |t| t.line);
            lines.push((line, tokens.get(start..i).unwrap_or(&[])));
            start = i.saturating_add(1);
        }
    }
    if let Some(rest) = tokens.get(start..)
        && let Some(first) = rest.first()
    {
        lines.push((first.line, rest));
    }
    lines
}

/// A value in a `#if` expression.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Value {
    Int(i64),
    Float(f64),
}

impl Value {
    fn truthy(self) -> bool {
        match self {
            Self::Int(v) => v != 0,
            Self::Float(v) => v != 0.0,
        }
    }

    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "#if arithmetic mixes ints and floats the way C does"
    )]
    const fn float(self) -> f64 {
        match self {
            Self::Int(v) => v as f64,
            Self::Float(v) => v,
        }
    }

    const fn bool(value: bool) -> Self {
        Self::Int(if value { 1 } else { 0 })
    }
}

fn eval_expression(tokens: &[PTok]) -> Result<Value, String> {
    let mut parser = ExprParser { tokens, pos: 0 };
    let value = parser.ternary()?;
    if let Some(tok) = parser.tokens.get(parser.pos) {
        return Err(format!("unexpected `{}`", tok.text));
    }
    Ok(value)
}

struct ExprParser<'a> {
    tokens: &'a [PTok],
    pos: usize,
}

const BINARY_LEVELS: [&[&str]; 10] = [
    &["||"],
    &["&&"],
    &["|"],
    &["^"],
    &["&"],
    &["==", "!="],
    &["<", ">", "<=", ">="],
    &["<<", ">>"],
    &["+", "-"],
    &["*", "/", "%"],
];

impl ExprParser<'_> {
    fn peek(&self) -> Option<&PTok> {
        self.tokens.get(self.pos)
    }

    fn bump(&mut self) -> Option<&PTok> {
        let tok = self.tokens.get(self.pos);
        self.pos = self.pos.saturating_add(1);
        tok
    }

    fn ternary(&mut self) -> Result<Value, String> {
        let cond = self.binary(0)?;
        if !self.peek().is_some_and(|t| t.is_punct("?")) {
            return Ok(cond);
        }
        self.bump();
        let a = self.ternary()?;
        if !self.bump().is_some_and(|t| t.is_punct(":")) {
            return Err("expected `:`".to_owned());
        }
        let b = self.ternary()?;
        Ok(if cond.truthy() { a } else { b })
    }

    fn binary(&mut self, level: usize) -> Result<Value, String> {
        let Some(ops) = BINARY_LEVELS.get(level) else {
            return self.unary();
        };
        let next = level.saturating_add(1);
        let mut lhs = self.binary(next)?;
        loop {
            let Some(op) = self
                .peek()
                .filter(|t| t.kind == TokenKind::Punct && ops.contains(&&*t.text))
                .map(|t| Rc::clone(&t.text))
            else {
                return Ok(lhs);
            };
            self.bump();
            let rhs = self.binary(next)?;
            lhs = apply_binary(&op, lhs, rhs)?;
        }
    }

    fn unary(&mut self) -> Result<Value, String> {
        let Some(tok) = self.bump().cloned() else {
            return Err("unexpected end of expression".to_owned());
        };
        match (tok.kind, &*tok.text) {
            (TokenKind::Punct, "(") => {
                let value = self.ternary()?;
                if !self.bump().is_some_and(|t| t.is_punct(")")) {
                    return Err("expected `)`".to_owned());
                }
                Ok(value)
            }
            (TokenKind::Punct, "!") => Ok(Value::bool(!self.unary()?.truthy())),
            (TokenKind::Punct, "-") => Ok(match self.unary()? {
                Value::Int(v) => Value::Int(v.wrapping_neg()),
                Value::Float(v) => Value::Float(-v),
            }),
            (TokenKind::Punct, "+") => self.unary(),
            (TokenKind::Punct, "~") => match self.unary()? {
                Value::Int(v) => Ok(Value::Int(!v)),
                Value::Float(_) => Err("`~` on a float".to_owned()),
            },
            (TokenKind::Number, text) => parse_number(text),
            (TokenKind::Ident, "true") => Ok(Value::Int(1)),
            // Undefined identifiers are 0, as in C.
            (TokenKind::Ident, _) => Ok(Value::Int(0)),
            (_, text) => Err(format!("unexpected `{text}`")),
        }
    }
}

fn apply_binary(op: &str, lhs: Value, rhs: Value) -> Result<Value, String> {
    if let (Value::Int(a), Value::Int(b)) = (lhs, rhs) {
        return Ok(match op {
            "||" => Value::bool(a != 0 || b != 0),
            "&&" => Value::bool(a != 0 && b != 0),
            "|" => Value::Int(a | b),
            "^" => Value::Int(a ^ b),
            "&" => Value::Int(a & b),
            "==" => Value::bool(a == b),
            "!=" => Value::bool(a != b),
            "<" => Value::bool(a < b),
            ">" => Value::bool(a > b),
            "<=" => Value::bool(a <= b),
            ">=" => Value::bool(a >= b),
            "<<" => Value::Int(a.wrapping_shl(u32::try_from(b).unwrap_or(0))),
            ">>" => Value::Int(a.wrapping_shr(u32::try_from(b).unwrap_or(0))),
            "+" => Value::Int(a.wrapping_add(b)),
            "-" => Value::Int(a.wrapping_sub(b)),
            "*" => Value::Int(a.wrapping_mul(b)),
            "/" => Value::Int(a.checked_div(b).ok_or("division by zero")?),
            "%" => Value::Int(a.checked_rem(b).ok_or("division by zero")?),
            _ => return Err(format!("unknown operator `{op}`")),
        });
    }
    let (a, b) = (lhs.float(), rhs.float());
    Ok(match op {
        "||" => Value::bool(lhs.truthy() || rhs.truthy()),
        "&&" => Value::bool(lhs.truthy() && rhs.truthy()),
        "==" => Value::bool((a - b).abs() < f64::EPSILON),
        "!=" => Value::bool((a - b).abs() >= f64::EPSILON),
        "<" => Value::bool(a < b),
        ">" => Value::bool(a > b),
        "<=" => Value::bool(a <= b),
        ">=" => Value::bool(a >= b),
        "+" => Value::Float(a + b),
        "-" => Value::Float(a - b),
        "*" => Value::Float(a * b),
        "/" => Value::Float(a / b),
        _ => return Err(format!("operator `{op}` needs integers")),
    })
}

fn parse_number(text: &str) -> Result<Value, String> {
    let lower = text.to_ascii_lowercase();
    let int_text = lower.trim_end_matches(['u', 'l']);
    let octal = int_text.len() > 1
        && int_text.starts_with('0')
        && int_text.bytes().all(|b| b.is_ascii_digit());
    let int = int_text.strip_prefix("0x").map_or_else(
        || {
            if octal {
                i64::from_str_radix(int_text.get(1..).unwrap_or("0"), 8).ok()
            } else {
                int_text.parse().ok()
            }
        },
        |hex| i64::from_str_radix(hex, 16).ok(),
    );
    if let Some(int) = int {
        return Ok(Value::Int(int));
    }
    lower
        .trim_end_matches(['f', 'l'])
        .parse()
        .map(Value::Float)
        .map_err(|_| format!("invalid number `{text}`"))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn files(entries: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = entries
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |path: &str| map.get(path).cloned()
    }

    fn code(pre: &Preprocessed) -> String {
        pre.body
            .lines()
            .filter(|l| !l.starts_with("#line") && !l.trim().is_empty())
            .map(str::trim)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn conditionals_and_macros() {
        let provider = files(&[(
            "a.fsh",
            "#version 120\n#define A 2\n#define SQ(x) ((x)*(x))\n#if A > 1 && defined(B)\nno\n#elif A == 2\nfloat y = SQ(A + 1);\n#else\nno2\n#endif\n#ifndef B\nyes\n#endif",
        )]);
        let pre = preprocess_glsl(&provider, "a.fsh", &Defines::new()).unwrap();
        assert_eq!(pre.version.as_ref().unwrap().number, 120);
        assert_eq!(code(&pre), "float y = ((2 + 1)*(2 + 1));\nyes");
    }

    #[test]
    fn environment_defines_and_float_comparisons() {
        let provider = files(&[(
            "a.fsh",
            "#if MC_VERSION >= 11300 && WATER > 0.5\nok\n#endif",
        )]);
        let defines = Defines::from([
            ("MC_VERSION".to_owned(), "12104".to_owned()),
            ("WATER".to_owned(), "0.7".to_owned()),
        ]);
        let pre = preprocess_glsl(&provider, "a.fsh", &defines).unwrap();
        assert_eq!(code(&pre), "ok");
    }

    #[test]
    fn self_referential_macros_terminate() {
        let provider = files(&[("a.fsh", "#define x x + 1\n#define f(a) f(a) * 2\nx; f(3);")]);
        let pre = preprocess_glsl(&provider, "a.fsh", &Defines::new()).unwrap();
        assert_eq!(code(&pre), "x + 1; f(3) * 2;");
    }

    #[test]
    fn macro_calls_spanning_lines_resync_line_numbers() {
        let provider = files(&[(
            "a.fsh",
            "#define ADD(a, b) a + b\nint x = ADD(1,\n  2);\nint y;",
        )]);
        let pre = preprocess_glsl(&provider, "a.fsh", &Defines::new()).unwrap();
        assert!(
            pre.body.contains("int x = 1 + 2;\n#line 4 0\nint y;"),
            "{}",
            pre.body
        );
    }

    #[test]
    fn token_pasting_and_stringizing() {
        let provider = files(&[(
            "a.fsh",
            "#define CAT(a, b) a ## b\n#define STR(a) #a\nCAT(color, tex0) STR(x y)",
        )]);
        let pre = preprocess_glsl(&provider, "a.fsh", &Defines::new()).unwrap();
        assert_eq!(code(&pre), "colortex0 \"x y\"");
    }

    #[test]
    fn includes_map_lines_back_to_files() {
        let provider = files(&[
            (
                "world0/a.fsh",
                "#version 120\n#include \"/lib/b.glsl\"\nvoid main() {}\n",
            ),
            ("lib/b.glsl", "// b\n#include \"c.glsl\"\nfloat b;\n"),
            ("lib/c.glsl", "float c;\n"),
        ]);
        let pre = preprocess_glsl(&provider, "world0/a.fsh", &Defines::new()).unwrap();
        assert_eq!(
            pre.source_map.files(),
            ["world0/a.fsh", "lib/b.glsl", "lib/c.glsl"]
        );
        // Find which source line each code line came from by replaying #line directives.
        let mut file = 0;
        let mut line = 1;
        let mut origin = HashMap::new();
        for text in pre.body.lines() {
            if let Some(rest) = text.strip_prefix("#line ") {
                let mut parts = rest.split(' ');
                line = parts.next().unwrap().parse().unwrap();
                file = parts.next().unwrap().parse().unwrap();
                continue;
            }
            origin.insert(text.to_owned(), (file, line));
            line += 1;
        }
        assert_eq!(origin["float c;"], (2, 1));
        assert_eq!(origin["float b;"], (1, 3));
        assert_eq!(origin["void main() {}"], (0, 3));
        let log = "0:3(7): error: foo\n1(3) : error C0000: bar\nERROR: 2:1: baz";
        assert_eq!(
            pre.source_map.map_log(log),
            "world0/a.fsh:3(7): error: foo\nlib/b.glsl:3 : error C0000: bar\nERROR: lib/c.glsl:1: baz"
        );
    }

    #[test]
    fn include_cycles_are_reported() {
        let provider = files(&[
            ("a.fsh", "#include \"b.glsl\"\n"),
            ("b.glsl", "#include \"c.glsl\"\n"),
            ("c.glsl", "#include \"/b.glsl\"\n"),
        ]);
        let error = preprocess_glsl(&provider, "a.fsh", &Defines::new()).unwrap_err();
        let PreprocessError::IncludeCycle { chain, location } = error else {
            panic!("expected a cycle, got {error}");
        };
        assert_eq!(chain, ["a.fsh", "b.glsl", "c.glsl", "b.glsl"]);
        assert_eq!(location, SourceLocation::new("c.glsl", 1));
    }

    #[test]
    fn guarded_double_includes_are_not_cycles() {
        let provider = files(&[
            ("a.fsh", "#include \"b.glsl\"\n#include \"b.glsl\"\n"),
            ("b.glsl", "#ifndef B\n#define B\nfloat b;\n#endif\n"),
        ]);
        let pre = preprocess_glsl(&provider, "a.fsh", &Defines::new()).unwrap();
        assert_eq!(code(&pre), "float b;");
    }

    #[test]
    fn missing_include_and_unbalanced_conditionals_fail() {
        let provider = files(&[("a.fsh", "#include \"nope.glsl\"\n"), ("b.fsh", "#if 1\n")]);
        assert!(matches!(
            preprocess_glsl(&provider, "a.fsh", &Defines::new()),
            Err(PreprocessError::IncludeNotFound { .. })
        ));
        assert!(matches!(
            preprocess_glsl(&provider, "b.fsh", &Defines::new()),
            Err(PreprocessError::Directive { .. })
        ));
    }

    #[test]
    fn comments_survive_in_active_code_only() {
        let provider = files(&[(
            "a.fsh",
            "#if 0\n/* DRAWBUFFERS:7 */\n#endif\n/* DRAWBUFFERS:01 */\n",
        )]);
        let pre = preprocess_glsl(&provider, "a.fsh", &Defines::new()).unwrap();
        assert_eq!(code(&pre), "/* DRAWBUFFERS:01 */");
    }

    #[test]
    fn properties_keep_line_numbers_and_comments() {
        let text = "# Comment\n#ifdef FOO\na=1\n#else\na=2\n#endif\n# if this is prose\nb=3";
        let defines = Defines::from([("FOO".to_owned(), String::new())]);
        let (out, _) = preprocess_properties(text, "shaders.properties", &defines).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 8);
        assert_eq!(lines[2], "a=1");
        assert_eq!(lines[4], "");
        assert_eq!(lines[7], "b=3");
    }
}
