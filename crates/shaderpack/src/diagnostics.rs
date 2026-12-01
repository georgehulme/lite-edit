//! Diagnostics and source locations shared by every stage of pack loading.

use std::fmt;

/// A position inside a pack file, for messages.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceLocation {
    /// Path relative to the pack's `shaders/` directory, e.g. `world0/composite.fsh`.
    pub path: String,
    /// 1-based line number.
    pub line: u32,
}

impl SourceLocation {
    /// Creates a location.
    #[must_use]
    pub fn new(path: impl Into<String>, line: u32) -> Self {
        Self {
            path: path.into(),
            line,
        }
    }
}

impl fmt::Display for SourceLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.path, self.line)
    }
}

/// How serious a [`Diagnostic`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// Informational; the pack works as written.
    Info,
    /// Something was ignored or approximated.
    Warning,
    /// The pack uses a feature the target cannot provide (e.g. compute shaders on GL 4.1).
    Unsupported,
    /// Something is broken; the affected program will probably not compile.
    Error,
}

/// A non-fatal problem found while loading, preprocessing or patching a pack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// How serious it is.
    pub severity: Severity,
    /// Human-readable description.
    pub message: String,
    /// Where it was found, when known.
    pub location: Option<SourceLocation>,
}

impl Diagnostic {
    /// Creates a diagnostic without a location.
    #[must_use]
    pub fn new(severity: Severity, message: impl Into<String>) -> Self {
        Self {
            severity,
            message: message.into(),
            location: None,
        }
    }

    /// Attaches a location.
    #[must_use]
    pub fn at(mut self, location: SourceLocation) -> Self {
        self.location = Some(location);
        self
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let severity = match self.severity {
            Severity::Info => "info",
            Severity::Warning => "warning",
            Severity::Unsupported => "unsupported",
            Severity::Error => "error",
        };
        match &self.location {
            Some(location) => write!(f, "{location}: {severity}: {}", self.message),
            None => write!(f, "{severity}: {}", self.message),
        }
    }
}

/// Resolves an `#include` (or texture) path against the directory of the including file.
///
/// Paths starting with `/` are relative to the `shaders/` root. Returns `None` when the path
/// escapes the root through `..`.
#[must_use]
pub fn resolve_path(including_file: &str, target: &str) -> Option<String> {
    let target = target.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    if !target.starts_with('/') {
        let mut dir: Vec<&str> = including_file.split('/').collect();
        dir.pop();
        parts.extend(dir.into_iter().filter(|p| !p.is_empty()));
    }
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::resolve_path;

    #[test]
    fn resolves_absolute_relative_and_parent_paths() {
        assert_eq!(
            resolve_path("world0/a.fsh", "/lib/x.glsl").as_deref(),
            Some("lib/x.glsl")
        );
        assert_eq!(
            resolve_path("world0/a.fsh", "../lib/./x.glsl").as_deref(),
            Some("lib/x.glsl")
        );
        assert_eq!(resolve_path("a.fsh", "x.glsl").as_deref(), Some("x.glsl"));
        assert_eq!(resolve_path("a.fsh", "../../x.glsl"), None);
    }
}
