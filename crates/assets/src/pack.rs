//! `pack.mcmeta` parsing and the ordered [`PackStack`] with overlay and filter support.

use std::collections::BTreeSet;
use std::path::Path;

use regex::Regex;
use serde_json::Value;

use crate::diagnostic::Diagnostic;
use crate::location::ResourceLocation;
use crate::source::{AssetSource, FolderSource, SourceError, ZipSource};

/// An inclusive range of pack formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatRange {
    /// Lowest supported format.
    pub min: u32,
    /// Highest supported format.
    pub max: u32,
}

impl FormatRange {
    /// Whether `format` lies within the range.
    #[must_use]
    pub const fn contains(&self, format: u32) -> bool {
        self.min <= format && format <= self.max
    }
}

/// An `overlays.entries` item: a sub-directory applied when the active format matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayEntry {
    /// Directory at the pack root containing the overlay's files.
    pub directory: String,
    /// Formats for which the overlay is active.
    pub formats: FormatRange,
}

/// A `filter.block` entry hiding matching files of lower-priority packs.
#[derive(Debug, Clone)]
pub struct FilterPattern {
    namespace: Option<Regex>,
    path: Option<Regex>,
}

impl FilterPattern {
    /// Whether a file in `namespace` at `path` (relative to the namespace folder) is hidden.
    #[must_use]
    pub fn matches(&self, namespace: &str, path: &str) -> bool {
        self.namespace
            .as_ref()
            .is_none_or(|r| r.is_match(namespace))
            && self.path.as_ref().is_none_or(|r| r.is_match(path))
    }
}

/// Parsed contents of `pack.mcmeta`.
#[derive(Debug, Clone, Default)]
pub struct PackMeta {
    /// `pack.pack_format` (or `min_format` for 1.21.9+ packs).
    pub pack_format: Option<u32>,
    /// Supported formats (`supported_formats`, `min_format`/`max_format`, or just `pack_format`).
    pub supported: Option<FormatRange>,
    /// Plain-text description, if it was a string.
    pub description: Option<String>,
    /// Overlay directories in declaration order (later entries take priority).
    pub overlays: Vec<OverlayEntry>,
    /// Filters hiding files from packs below this one.
    pub filter: Vec<FilterPattern>,
}

impl PackMeta {
    /// Parses `pack.mcmeta`. Problems are pushed to `diagnostics`; `None` means unusable JSON.
    pub fn parse(bytes: &[u8], subject: &str, diagnostics: &mut Vec<Diagnostic>) -> Option<Self> {
        let root = match crate::parse_json(bytes) {
            Ok(v) => v,
            Err(e) => {
                diagnostics.push(Diagnostic::error(
                    subject,
                    format!("pack.mcmeta is not valid JSON: {e}"),
                ));
                return None;
            }
        };
        let mut meta = Self::default();
        if let Some(pack) = root.get("pack") {
            meta.pack_format = pack.get("pack_format").and_then(format_number);
            let min_max = match (
                pack.get("min_format").and_then(format_number),
                pack.get("max_format").and_then(format_number),
            ) {
                (Some(min), Some(max)) => Some(FormatRange { min, max }),
                _ => None,
            };
            meta.pack_format = meta.pack_format.or_else(|| min_max.map(|r| r.min));
            meta.supported = pack
                .get("supported_formats")
                .and_then(format_range)
                .or(min_max)
                .or_else(|| meta.pack_format.map(|f| FormatRange { min: f, max: f }));
            meta.description = pack
                .get("description")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if meta.pack_format.is_none() {
                diagnostics.push(Diagnostic::warning(
                    subject,
                    "pack.mcmeta has no pack_format",
                ));
            }
        } else {
            diagnostics.push(Diagnostic::warning(
                subject,
                "pack.mcmeta has no \"pack\" section",
            ));
        }
        if let Some(entries) = root
            .get("overlays")
            .and_then(|o| o.get("entries"))
            .and_then(Value::as_array)
        {
            for entry in entries {
                match parse_overlay(entry) {
                    Some(overlay) => meta.overlays.push(overlay),
                    None => diagnostics.push(Diagnostic::warning(
                        subject,
                        format!("ignoring malformed overlay entry {entry}"),
                    )),
                }
            }
        }
        if let Some(block) = root
            .get("filter")
            .and_then(|f| f.get("block"))
            .and_then(Value::as_array)
        {
            for entry in block {
                match parse_filter(entry) {
                    Ok(f) => meta.filter.push(f),
                    Err(msg) => diagnostics.push(Diagnostic::warning(
                        subject,
                        format!("ignoring filter entry {entry}: {msg}"),
                    )),
                }
            }
        }
        Some(meta)
    }
}

fn format_number(v: &Value) -> Option<u32> {
    match v {
        Value::Number(n) => n.as_u64().and_then(|n| u32::try_from(n).ok()),
        // 1.21.9+ `[major, minor]` form: only the major version matters for resolution.
        Value::Array(a) => a.first().and_then(format_number),
        _ => None,
    }
}

fn format_range(v: &Value) -> Option<FormatRange> {
    match v {
        Value::Number(_) => format_number(v).map(|f| FormatRange { min: f, max: f }),
        Value::Array(a) => match a.as_slice() {
            [single] => format_number(single).map(|f| FormatRange { min: f, max: f }),
            [min, max] => Some(FormatRange {
                min: format_number(min)?,
                max: format_number(max)?,
            }),
            _ => None,
        },
        Value::Object(o) => Some(FormatRange {
            min: o.get("min_inclusive").and_then(format_number)?,
            max: o.get("max_inclusive").and_then(format_number)?,
        }),
        _ => None,
    }
}

fn parse_overlay(entry: &Value) -> Option<OverlayEntry> {
    let directory = entry.get("directory")?.as_str()?;
    let valid = !directory.is_empty()
        && directory
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    if !valid {
        return None;
    }
    let formats = entry.get("formats").and_then(format_range).or_else(|| {
        Some(FormatRange {
            min: entry.get("min_format").and_then(format_number)?,
            max: entry.get("max_format").and_then(format_number)?,
        })
    })?;
    Some(OverlayEntry {
        directory: directory.to_owned(),
        formats,
    })
}

fn parse_filter(entry: &Value) -> Result<FilterPattern, String> {
    let compile = |key: &str| -> Result<Option<Regex>, String> {
        match entry.get(key) {
            None => Ok(None),
            Some(Value::String(s)) => Regex::new(&format!("^(?:{s})$"))
                .map(Some)
                .map_err(|e| e.to_string()),
            Some(_) => Err(format!("\"{key}\" is not a string")),
        }
    };
    Ok(FilterPattern {
        namespace: compile("namespace")?,
        path: compile("path")?,
    })
}

/// Whether a pack is the vanilla client jar (which needs no `pack.mcmeta`) or a resource pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackKind {
    /// The game's client jar.
    Vanilla,
    /// A user resource pack.
    ResourcePack,
}

/// One pack in a [`PackStack`].
pub struct Pack {
    source: Box<dyn AssetSource>,
    meta: Option<PackMeta>,
    /// Active overlay directories, highest priority first.
    active_overlays: Vec<String>,
}

impl Pack {
    /// The pack's display name.
    #[must_use]
    pub fn name(&self) -> &str {
        self.source.name()
    }

    /// Parsed `pack.mcmeta`, if present and valid.
    #[must_use]
    pub const fn meta(&self) -> Option<&PackMeta> {
        self.meta.as_ref()
    }

    /// Overlay directories active for the stack's pack format, highest priority first.
    #[must_use]
    pub fn active_overlays(&self) -> &[String] {
        &self.active_overlays
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.active_overlays
            .iter()
            .find_map(|dir| self.source.read_file(&format!("{dir}/{path}")))
            .or_else(|| self.source.read_file(path))
    }

    fn list(&self, prefix: &str) -> BTreeSet<String> {
        let mut out: BTreeSet<String> = self.source.list(prefix).into_iter().collect();
        for dir in &self.active_overlays {
            let overlay_prefix = format!("{dir}/");
            for file in self.source.list(&format!("{overlay_prefix}{prefix}")) {
                if let Some(rest) = file.strip_prefix(&overlay_prefix) {
                    out.insert(rest.to_owned());
                }
            }
        }
        out
    }

    fn hides(&self, path: &str) -> bool {
        let Some(meta) = &self.meta else { return false };
        if meta.filter.is_empty() {
            return false;
        }
        let Some((namespace, rest)) = path.strip_prefix("assets/").and_then(|p| p.split_once('/'))
        else {
            return false;
        };
        meta.filter.iter().any(|f| f.matches(namespace, rest))
    }
}

/// An ordered list of packs; the last pack has the highest priority, as in Minecraft.
pub struct PackStack {
    pack_format: u32,
    packs: Vec<Pack>,
    diagnostics: Vec<Diagnostic>,
}

impl PackStack {
    /// Creates an empty stack resolving overlays for `pack_format`.
    #[must_use]
    pub const fn new(pack_format: u32) -> Self {
        Self {
            pack_format,
            packs: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    /// The active resource pack format.
    #[must_use]
    pub const fn pack_format(&self) -> u32 {
        self.pack_format
    }

    /// Adds a pack on top of the stack (highest priority so far).
    pub fn push(&mut self, source: Box<dyn AssetSource>, kind: PackKind) {
        let name = source.name().to_owned();
        let meta = if let Some(bytes) = source.read_file("pack.mcmeta") {
            PackMeta::parse(&bytes, &name, &mut self.diagnostics)
        } else {
            if kind == PackKind::ResourcePack {
                self.diagnostics.push(Diagnostic::warning(
                    &name,
                    "missing pack.mcmeta; using pack anyway",
                ));
            }
            None
        };
        if let Some(range) = meta.as_ref().and_then(|m| m.supported)
            && kind == PackKind::ResourcePack
            && !range.contains(self.pack_format)
        {
            self.diagnostics.push(Diagnostic::warning(
                &name,
                format!(
                    "made for pack formats {}..={}, active format is {}",
                    range.min, range.max, self.pack_format
                ),
            ));
        }
        let active_overlays = meta.as_ref().map_or_else(Vec::new, |m| {
            m.overlays
                .iter()
                .rev()
                .filter(|o| o.formats.contains(self.pack_format))
                .map(|o| o.directory.clone())
                .collect()
        });
        self.packs.push(Pack {
            source,
            meta,
            active_overlays,
        });
    }

    /// Opens a pack from disk (folder, `.zip` or `.jar`) and pushes it on top.
    ///
    /// # Errors
    /// Returns an error if the path cannot be opened; the stack is unchanged.
    pub fn push_path(&mut self, path: &Path, kind: PackKind) -> Result<(), SourceError> {
        let source: Box<dyn AssetSource> = if path.is_dir() {
            Box::new(FolderSource::open(path)?)
        } else {
            Box::new(ZipSource::open(path)?)
        };
        self.push(source, kind);
        Ok(())
    }

    /// Packs from lowest to highest priority.
    #[must_use]
    pub fn packs(&self) -> &[Pack] {
        &self.packs
    }

    /// Problems found while adding packs.
    #[must_use]
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Reads a pack-relative file from the highest-priority pack providing it.
    #[must_use]
    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        for pack in self.packs.iter().rev() {
            if let Some(bytes) = pack.read(path) {
                return Some(bytes);
            }
            if pack.hides(path) {
                return None;
            }
        }
        None
    }

    /// Reads `assets/<ns>/<kind>/<path><extension>` for a resource location.
    #[must_use]
    pub fn read_resource(
        &self,
        location: &ResourceLocation,
        kind: &str,
        extension: &str,
    ) -> Option<Vec<u8>> {
        self.read(&location.asset_path(kind, extension))
    }

    /// Lists all visible pack-relative files starting with `prefix` across the stack.
    #[must_use]
    pub fn list(&self, prefix: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut hidden_by: Vec<&Pack> = Vec::new();
        for pack in self.packs.iter().rev() {
            for file in pack.list(prefix) {
                if !hidden_by.iter().any(|p| p.hides(&file)) {
                    out.insert(file);
                }
            }
            hidden_by.push(pack);
        }
        out
    }

    /// Lists resource locations of a kind, e.g. `list_resources("blockstates", ".json")`.
    #[must_use]
    pub fn list_resources(&self, kind: &str, extension: &str) -> Vec<ResourceLocation> {
        self.list("assets/")
            .iter()
            .filter_map(|file| {
                let (namespace, rest) = file.strip_prefix("assets/")?.split_once('/')?;
                let path = rest
                    .strip_prefix(kind)?
                    .strip_prefix('/')?
                    .strip_suffix(extension)?;
                Some(ResourceLocation::new(namespace, path))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::MemorySource;

    fn mcmeta(extra: &str) -> String {
        format!(r#"{{"pack": {{"pack_format": 15, "description": "t"}}{extra}}}"#)
    }

    #[test]
    fn later_packs_override_earlier_ones() {
        let mut stack = PackStack::new(15);
        let base = MemorySource::new("base")
            .with("assets/minecraft/a.txt", "base")
            .with("assets/minecraft/b.txt", "base");
        let top = MemorySource::new("top")
            .with("pack.mcmeta", mcmeta(""))
            .with("assets/minecraft/a.txt", "top");
        stack.push(Box::new(base), PackKind::Vanilla);
        stack.push(Box::new(top), PackKind::ResourcePack);
        assert_eq!(stack.read("assets/minecraft/a.txt").unwrap(), b"top");
        assert_eq!(stack.read("assets/minecraft/b.txt").unwrap(), b"base");
        assert_eq!(stack.diagnostics(), &[]);
        assert_eq!(stack.list("assets/").len(), 2);
    }

    #[test]
    fn overlays_apply_only_for_matching_formats() {
        let meta = mcmeta(
            r#", "overlays": {"entries": [
                {"directory": "old", "formats": [1, 10]},
                {"directory": "new_a", "formats": {"min_inclusive": 12, "max_inclusive": 20}},
                {"directory": "new_b", "formats": 15},
                {"directory": "Bad Dir", "formats": 15}
            ]}"#,
        );
        let pack = MemorySource::new("p")
            .with("pack.mcmeta", meta)
            .with("assets/minecraft/x.txt", "root")
            .with("old/assets/minecraft/x.txt", "old")
            .with("new_a/assets/minecraft/x.txt", "a")
            .with("new_a/assets/minecraft/y.txt", "a")
            .with("new_b/assets/minecraft/x.txt", "b");
        let mut stack = PackStack::new(15);
        stack.push(Box::new(pack.clone()), PackKind::ResourcePack);
        assert_eq!(stack.read("assets/minecraft/x.txt").unwrap(), b"b");
        assert_eq!(stack.read("assets/minecraft/y.txt").unwrap(), b"a");
        assert!(stack.list("assets/").contains("assets/minecraft/y.txt"));
        assert_eq!(
            stack.diagnostics().len(),
            1,
            "bad overlay directory reported"
        );

        let mut old = PackStack::new(5);
        old.push(Box::new(pack), PackKind::ResourcePack);
        assert_eq!(old.read("assets/minecraft/x.txt").unwrap(), b"old");
        assert!(old.read("assets/minecraft/y.txt").is_none());
        assert!(
            old.diagnostics()
                .iter()
                .any(|d| d.message.contains("active format is 5"))
        );
    }

    #[test]
    fn filter_hides_lower_packs_only() {
        let base = MemorySource::new("base")
            .with("assets/minecraft/textures/block/a.png", "base")
            .with("assets/minecraft/models/m.json", "base");
        let top = MemorySource::new("top")
            .with(
                "pack.mcmeta",
                mcmeta(
                    r#", "filter": {"block": [{"namespace": "minecraft", "path": "textures/.*"}]}"#,
                ),
            )
            .with("assets/minecraft/textures/block/b.png", "top");
        let mut stack = PackStack::new(15);
        stack.push(Box::new(base), PackKind::Vanilla);
        stack.push(Box::new(top), PackKind::ResourcePack);
        assert!(
            stack
                .read("assets/minecraft/textures/block/a.png")
                .is_none()
        );
        assert!(
            stack
                .read("assets/minecraft/textures/block/b.png")
                .is_some()
        );
        assert!(stack.read("assets/minecraft/models/m.json").is_some());
        let listed = stack.list("assets/");
        assert!(!listed.contains("assets/minecraft/textures/block/a.png"));
        assert!(listed.contains("assets/minecraft/textures/block/b.png"));
    }

    #[test]
    fn malformed_meta_is_diagnosed_not_fatal() {
        let mut stack = PackStack::new(15);
        stack.push(
            Box::new(
                MemorySource::new("broken")
                    .with("pack.mcmeta", "{nope")
                    .with("assets/minecraft/a", "x"),
            ),
            PackKind::ResourcePack,
        );
        stack.push(
            Box::new(MemorySource::new("nometa")),
            PackKind::ResourcePack,
        );
        stack.push(
            Box::new(MemorySource::new("weird").with(
                "pack.mcmeta",
                r#"{"pack": {"pack_format": "x"}, "filter": {"block": [{"path": "("}]}}"#,
            )),
            PackKind::ResourcePack,
        );
        assert!(stack.read("assets/minecraft/a").is_some());
        assert_eq!(stack.diagnostics().len(), 4, "{:?}", stack.diagnostics());
    }

    #[test]
    fn new_style_min_max_format_parses() {
        let mut d = Vec::new();
        let meta = PackMeta::parse(
            br#"{"pack": {"min_format": [69, 0], "max_format": 70}}"#,
            "p",
            &mut d,
        )
        .unwrap();
        assert_eq!(meta.supported, Some(FormatRange { min: 69, max: 70 }));
        assert_eq!(meta.pack_format, Some(69));
        assert_eq!(d, Vec::new());
    }
}
