//! Shader pack options: discovery in GLSL source, profiles, screens, and applying user values.
//!
//! Options follow the Iris/OptiFine conventions:
//! - `#define NAME` / `//#define NAME` is a toggle (on/off), but only when `NAME` is tested with
//!   `#ifdef`, `#ifndef` or `defined` somewhere in the pack.
//! - `#define NAME value // [a b c] description` is a value option; a value define needs a
//!   trailing comment, and the allowed values come from the `[...]` list (or just the default).
//! - `const int|float|bool name = value; // [...]` is an option for the engine constants Iris
//!   allows (`shadowMapResolution`, `sunPathRotation`, ...). `const bool` ones are toggles.
//!
//! Values are applied by rewriting the option's lines in the source text, before preprocessing.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crate::diagnostics::{Diagnostic, Severity, SourceLocation};
use crate::lexer::{TokenKind, is_identifier, tokenize};
use crate::preprocess::Defines;
use crate::properties::Property;
use crate::source::PackFiles;

/// The engine constants Iris accepts as `const` options.
pub const CONST_OPTION_NAMES: [&str; 37] = [
    "shadowMapResolution",
    "shadowDistance",
    "shadowDistanceRenderMul",
    "entityShadowDistanceMul",
    "shadowIntervalSize",
    "generateShadowMipmap",
    "generateShadowColorMipmap",
    "shadowHardwareFiltering",
    "shadowHardwareFiltering0",
    "shadowHardwareFiltering1",
    "shadowtex0Mipmap",
    "shadowtexMipmap",
    "shadowtex1Mipmap",
    "shadowcolor0Mipmap",
    "shadowColor0Mipmap",
    "shadowcolor1Mipmap",
    "shadowColor1Mipmap",
    "shadowtex0Nearest",
    "shadowtexNearest",
    "shadow0MinMagNearest",
    "shadowtex1Nearest",
    "shadow1MinMagNearest",
    "shadowcolor0Nearest",
    "shadowColor0Nearest",
    "shadowColor0MinMagNearest",
    "shadowcolor1Nearest",
    "shadowColor1Nearest",
    "shadowColor1MinMagNearest",
    "wetnessHalflife",
    "drynessHalflife",
    "eyeBrightnessHalflife",
    "centerDepthHalflife",
    "sunPathRotation",
    "ambientOcclusionLevel",
    "superSamplingLevel",
    "noiseTextureResolution",
    "handDepth",
];

/// File extensions scanned for options.
const SOURCE_EXTENSIONS: [&str; 10] = [
    "vsh", "fsh", "gsh", "csh", "tcs", "tes", "glsl", "inc", "h", "hlsl",
];

/// What kind of value an option holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OptionKind {
    /// On or off.
    Toggle {
        /// The pack's default.
        default: bool,
    },
    /// One of a list of values.
    Value {
        /// The pack's default, as written in the source.
        default: String,
        /// The allowed values in order (contains at least the default).
        allowed: Vec<String>,
    },
}

/// Where an option is declared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionOrigin {
    /// A `#define`.
    Define,
    /// A `const` declaration.
    Const,
}

/// A user-configurable pack option.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderOption {
    /// The macro or constant name.
    pub name: String,
    /// Toggle or value list.
    pub kind: OptionKind,
    /// `#define` or `const`.
    pub origin: OptionOrigin,
    /// The trailing comment without the value list, if any.
    pub comment: Option<String>,
    /// The first declaration.
    pub location: SourceLocation,
}

impl ShaderOption {
    /// The default as a string (`true`/`false` for toggles).
    #[must_use]
    pub fn default_value(&self) -> String {
        match &self.kind {
            OptionKind::Toggle { default } => default.to_string(),
            OptionKind::Value { default, .. } => default.clone(),
        }
    }
}

/// All options found in a pack's source files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OptionSet {
    /// Options by name.
    pub options: BTreeMap<String, ShaderOption>,
    /// Conflicting declarations and the like.
    pub diagnostics: Vec<Diagnostic>,
}

/// A parsed option-like line.
#[derive(Clone, Debug, PartialEq, Eq)]
enum OptionLine<'a> {
    Define {
        commented: bool,
        name: &'a str,
        value: Option<&'a str>,
        comment: Option<&'a str>,
    },
    Const {
        ty: &'a str,
        name: &'a str,
        value: &'a str,
        comment: Option<&'a str>,
    },
}

impl<'a> OptionLine<'a> {
    const fn name(&self) -> &'a str {
        match self {
            Self::Define { name, .. } | Self::Const { name, .. } => name,
        }
    }
}

fn split_comment(text: &str) -> (&str, Option<&str>) {
    text.find("//").map_or((text, None), |at| {
        (
            text.get(..at).unwrap_or(""),
            text.get(at.saturating_add(2)..).map(str::trim),
        )
    })
}

fn parse_option_line(line: &str) -> Option<OptionLine<'_>> {
    let trimmed = line.trim();
    let (commented, rest) = trimmed
        .strip_prefix("//")
        .map_or((false, trimmed), |rest| (true, rest.trim_start()));
    if let Some(rest) = rest.strip_prefix('#') {
        let rest = rest.trim_start().strip_prefix("define")?;
        if !rest.starts_with([' ', '\t']) {
            return None;
        }
        let (code, comment) = split_comment(rest);
        let mut words = code.split_whitespace();
        let name = words.next().filter(|n| is_identifier(n))?;
        let value = words.next();
        if words.next().is_some() {
            return None;
        }
        return Some(OptionLine::Define {
            commented,
            name,
            value,
            comment,
        });
    }
    if commented {
        return None;
    }
    let rest = rest.strip_prefix("const")?;
    let (code, comment) = split_comment(rest);
    let code = code.trim().strip_suffix(';')?;
    let (decl, value) = code.split_once('=')?;
    let mut words = decl.split_whitespace();
    let ty = words
        .next()
        .filter(|t| matches!(*t, "int" | "float" | "bool"))?;
    let name = words.next().filter(|n| is_identifier(n))?;
    if words.next().is_some() {
        return None;
    }
    let value = value.trim();
    if value.is_empty() || value.contains(char::is_whitespace) {
        return None;
    }
    Some(OptionLine::Const {
        ty,
        name,
        value,
        comment,
    })
}

/// Splits an option comment into its allowed values and its description.
fn parse_values_comment(comment: Option<&str>) -> (Vec<String>, Option<String>) {
    let Some(comment) = comment else {
        return (Vec::new(), None);
    };
    let (values, description) = match (comment.find('['), comment.find(']')) {
        (Some(open), Some(close)) if open < close => {
            let list = comment.get(open.saturating_add(1)..close).unwrap_or("");
            let description = format!(
                "{}{}",
                comment.get(..open).unwrap_or(""),
                comment.get(close.saturating_add(1)..).unwrap_or("")
            );
            (
                list.split_whitespace().map(str::to_owned).collect(),
                description,
            )
        }
        _ => (Vec::new(), comment.to_owned()),
    };
    let description = description.trim().to_owned();
    (values, (!description.is_empty()).then_some(description))
}

fn is_source_file(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| SOURCE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

/// Names tested by `#ifdef`, `#ifndef` or `defined` in `text`.
fn referenced_names(text: &str, out: &mut BTreeSet<String>) {
    for line in text.lines() {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix('#') else {
            continue;
        };
        let rest = rest.trim_start();
        let tokens: Vec<_> = tokenize(rest)
            .into_iter()
            .filter(|t| !t.is_trivia())
            .collect();
        match tokens.first().map(|t| t.text) {
            Some("ifdef" | "ifndef") => {
                if let Some(name) = tokens.get(1) {
                    out.insert(name.text.to_owned());
                }
            }
            Some("if" | "elif") => {
                for (i, tok) in tokens.iter().enumerate() {
                    if tok.is_ident("defined") {
                        let next = tokens.get(i.saturating_add(1));
                        let name = if next.is_some_and(|t| t.is_punct("(")) {
                            tokens.get(i.saturating_add(2))
                        } else {
                            next
                        };
                        if let Some(name) = name.filter(|t| t.kind == TokenKind::Ident) {
                            out.insert(name.text.to_owned());
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

impl OptionSet {
    /// Scans every GLSL source file in the pack for options.
    #[must_use]
    pub fn discover(files: &PackFiles) -> Self {
        let sources: Vec<(String, String)> = files
            .list()
            .into_iter()
            .filter(|p| is_source_file(p))
            .filter_map(|p| files.read_text(&p).map(|text| (p, text)))
            .collect();
        Self::discover_in(&sources)
    }

    /// Scans the given `(path, text)` sources for options.
    #[must_use]
    pub fn discover_in(sources: &[(String, String)]) -> Self {
        let mut referenced = BTreeSet::new();
        for (_, text) in sources {
            referenced_names(text, &mut referenced);
        }
        let mut set = Self::default();
        for (path, text) in sources {
            for (index, line) in text.lines().enumerate() {
                let Some(parsed) = parse_option_line(line) else {
                    continue;
                };
                let location =
                    SourceLocation::new(path, u32::try_from(index.saturating_add(1)).unwrap_or(0));
                if let Some(option) = option_from_line(&parsed, &referenced, location) {
                    set.insert(option);
                }
            }
        }
        set
    }

    fn insert(&mut self, option: ShaderOption) {
        match self.options.get(&option.name) {
            None => {
                self.options.insert(option.name.clone(), option);
            }
            Some(existing) if existing.default_value() != option.default_value() => {
                self.diagnostics.push(
                    Diagnostic::new(
                        Severity::Warning,
                        format!(
                            "option `{}` is declared with different defaults ({} at {}); using `{}`",
                            option.name,
                            option.default_value(),
                            option.location,
                            existing.default_value()
                        ),
                    )
                    .at(existing.location.clone()),
                );
            }
            Some(_) => {}
        }
    }
}

fn option_from_line(
    line: &OptionLine,
    referenced: &BTreeSet<String>,
    location: SourceLocation,
) -> Option<ShaderOption> {
    let (kind, origin, comment) = match *line {
        OptionLine::Define {
            commented,
            name,
            value: None,
            comment,
        } => {
            if !referenced.contains(name) {
                return None;
            }
            let (_, description) = parse_values_comment(comment);
            (
                OptionKind::Toggle {
                    default: !commented,
                },
                OptionOrigin::Define,
                description,
            )
        }
        OptionLine::Define {
            commented: false,
            value: Some(value),
            comment: Some(comment),
            ..
        } => {
            let (allowed, description) = parse_values_comment(Some(comment));
            (
                value_kind(value, allowed),
                OptionOrigin::Define,
                description,
            )
        }
        OptionLine::Define { .. } => return None,
        OptionLine::Const {
            ty,
            name,
            value,
            comment,
        } => {
            if !CONST_OPTION_NAMES.contains(&name) {
                return None;
            }
            let (allowed, description) = parse_values_comment(comment);
            if ty == "bool" {
                let default = match value {
                    "true" => true,
                    "false" => false,
                    _ => return None,
                };
                (
                    OptionKind::Toggle { default },
                    OptionOrigin::Const,
                    description,
                )
            } else {
                comment?;
                (value_kind(value, allowed), OptionOrigin::Const, description)
            }
        }
    };
    Some(ShaderOption {
        name: line.name().to_owned(),
        kind,
        origin,
        comment,
        location,
    })
}

fn value_kind(default: &str, mut allowed: Vec<String>) -> OptionKind {
    if !allowed.iter().any(|v| v == default) {
        allowed.insert(0, default.to_owned());
    }
    OptionKind::Value {
        default: default.to_owned(),
        allowed,
    }
}

/// One setting inside a `profile.<NAME>` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileSetting {
    /// `NAME=value`
    Set {
        /// Option name.
        name: String,
        /// Value.
        value: String,
    },
    /// `NAME` (toggle on).
    Enable(String),
    /// `!NAME` (toggle off).
    Disable(String),
    /// `profile.OTHER`: everything from another profile.
    Inherit(String),
}

/// A named preset of option values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    /// The profile name (after `profile.`).
    pub name: String,
    /// Settings in declaration order.
    pub settings: Vec<ProfileSetting>,
}

/// An entry on an option screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScreenEntry {
    /// An option by name.
    Option(String),
    /// `[NAME]`: a link to a sub-screen.
    Screen(String),
    /// `<empty>`: a blank cell.
    Empty,
    /// `<profile>`: the profile selector.
    Profile,
    /// `*`: every option not placed elsewhere.
    Rest,
}

/// One option screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Screen {
    /// `screen[.NAME].columns`, when given.
    pub columns: Option<u32>,
    /// The cells in order.
    pub entries: Vec<ScreenEntry>,
}

/// The option UI described by `shaders.properties`, plus the discovered options.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OptionsModel {
    /// Discovered options.
    pub options: OptionSet,
    /// Profiles in declaration order.
    pub profiles: Vec<Profile>,
    /// The main screen (`screen=`).
    pub main_screen: Option<Screen>,
    /// Sub-screens by name.
    pub screens: BTreeMap<String, Screen>,
    /// Options shown as sliders.
    pub sliders: BTreeSet<String>,
}

impl OptionsModel {
    /// Builds the model from discovered options and (preprocessed) `shaders.properties` entries.
    #[must_use]
    pub fn new(options: OptionSet, properties: &[Property]) -> Self {
        let mut model = Self {
            options,
            ..Self::default()
        };
        let mut columns: BTreeMap<String, u32> = BTreeMap::new();
        let mut main_columns = None;
        for property in properties {
            let key = property.key.as_str();
            if let Some(name) = key.strip_prefix("profile.") {
                let settings = property
                    .value
                    .split_whitespace()
                    .map(parse_profile_setting)
                    .collect();
                model.profiles.retain(|p| p.name != name);
                model.profiles.push(Profile {
                    name: name.to_owned(),
                    settings,
                });
            } else if key == "sliders" {
                model
                    .sliders
                    .extend(property.value.split_whitespace().map(str::to_owned));
            } else if key == "screen.columns" {
                main_columns = property.value.parse().ok();
            } else if key == "screen" {
                model.main_screen = Some(Screen {
                    columns: None,
                    entries: parse_screen(&property.value),
                });
            } else if let Some(name) = key.strip_prefix("screen.") {
                if let Some(name) = name.strip_suffix(".columns") {
                    if let Ok(value) = property.value.parse() {
                        columns.insert(name.to_owned(), value);
                    }
                } else {
                    model.screens.insert(
                        name.to_owned(),
                        Screen {
                            columns: None,
                            entries: parse_screen(&property.value),
                        },
                    );
                }
            }
        }
        if let Some(main) = &mut model.main_screen {
            main.columns = main_columns;
        }
        for (name, value) in columns {
            if let Some(screen) = model.screens.get_mut(&name) {
                screen.columns = Some(value);
            }
        }
        model
    }

    /// The option values a profile sets, including inherited profiles (later settings win).
    #[must_use]
    pub fn profile_values(&self, name: &str) -> BTreeMap<String, String> {
        let mut values = BTreeMap::new();
        let mut visiting = BTreeSet::new();
        self.collect_profile(name, &mut values, &mut visiting);
        values
    }

    fn collect_profile<'a>(
        &'a self,
        name: &'a str,
        values: &mut BTreeMap<String, String>,
        visiting: &mut BTreeSet<&'a str>,
    ) {
        if !visiting.insert(name) {
            return;
        }
        let Some(profile) = self.profiles.iter().find(|p| p.name == name) else {
            return;
        };
        for setting in &profile.settings {
            match setting {
                ProfileSetting::Set { name, value } => {
                    values.insert(name.clone(), value.clone());
                }
                ProfileSetting::Enable(name) => {
                    values.insert(name.clone(), "true".to_owned());
                }
                ProfileSetting::Disable(name) => {
                    values.insert(name.clone(), "false".to_owned());
                }
                ProfileSetting::Inherit(other) => self.collect_profile(other, values, visiting),
            }
        }
        visiting.remove(name);
    }

    /// Computes effective option values: defaults, then the profile, then user values. Unknown
    /// option names and invalid toggle values are reported and ignored.
    #[must_use]
    pub fn resolve(
        &self,
        profile: Option<&str>,
        user: &BTreeMap<String, String>,
    ) -> ResolvedOptions {
        let mut values: BTreeMap<String, String> = self
            .options
            .options
            .values()
            .map(|o| (o.name.clone(), o.default_value()))
            .collect();
        let mut diagnostics = Vec::new();
        let profile_values = profile.map_or_else(BTreeMap::new, |p| self.profile_values(p));
        for (name, value) in profile_values.iter().chain(user) {
            let Some(option) = self.options.options.get(name) else {
                diagnostics.push(Diagnostic::new(
                    Severity::Warning,
                    format!("ignoring value for unknown option `{name}`"),
                ));
                continue;
            };
            if matches!(option.kind, OptionKind::Toggle { .. })
                && value != "true"
                && value != "false"
            {
                diagnostics.push(Diagnostic::new(
                    Severity::Warning,
                    format!("ignoring non-boolean value `{value}` for toggle `{name}`"),
                ));
                continue;
            }
            values.insert(name.clone(), value.clone());
        }
        let changed = values
            .iter()
            .filter(|(name, value)| {
                self.options
                    .options
                    .get(*name)
                    .is_some_and(|o| o.default_value() != **value)
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        ResolvedOptions {
            values,
            changed,
            diagnostics,
        }
    }

    /// The first profile whose settings all match `resolved`, like the profile selector shows.
    #[must_use]
    pub fn matching_profile(&self, resolved: &ResolvedOptions) -> Option<&str> {
        self.profiles
            .iter()
            .find(|p| {
                self.profile_values(&p.name)
                    .iter()
                    .all(|(name, value)| resolved.get(name).is_none_or(|v| v == value))
            })
            .map(|p| p.name.as_str())
    }
}

fn parse_profile_setting(word: &str) -> ProfileSetting {
    if let Some(name) = word.strip_prefix("profile.") {
        return ProfileSetting::Inherit(name.to_owned());
    }
    if let Some(name) = word.strip_prefix('!') {
        return ProfileSetting::Disable(name.to_owned());
    }
    match word.split_once(['=', ':']) {
        Some((name, value)) => ProfileSetting::Set {
            name: name.to_owned(),
            value: value.to_owned(),
        },
        None => ProfileSetting::Enable(word.to_owned()),
    }
}

fn parse_screen(value: &str) -> Vec<ScreenEntry> {
    value
        .split_whitespace()
        .map(|word| match word {
            "<empty>" => ScreenEntry::Empty,
            "<profile>" => ScreenEntry::Profile,
            "*" => ScreenEntry::Rest,
            other => other
                .strip_prefix('[')
                .and_then(|w| w.strip_suffix(']'))
                .map_or_else(
                    || ScreenEntry::Option(other.to_owned()),
                    |name| ScreenEntry::Screen(name.to_owned()),
                ),
        })
        .collect()
}

/// Effective option values, ready to apply to source text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResolvedOptions {
    values: BTreeMap<String, String>,
    changed: BTreeMap<String, String>,
    /// Ignored user or profile values.
    pub diagnostics: Vec<Diagnostic>,
}

impl ResolvedOptions {
    /// The effective value of an option (`true`/`false` for toggles).
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    /// Every option's effective value.
    #[must_use]
    pub const fn values(&self) -> &BTreeMap<String, String> {
        &self.values
    }

    /// Options whose value differs from the pack default.
    #[must_use]
    pub const fn changed(&self) -> &BTreeMap<String, String> {
        &self.changed
    }

    /// Macros for preprocessing `.properties` files: enabled toggles as flags, value options as
    /// their values.
    #[must_use]
    pub fn defines(&self, set: &OptionSet) -> Defines {
        self.values
            .iter()
            .filter_map(|(name, value)| {
                let option = set.options.get(name)?;
                match option.kind {
                    OptionKind::Toggle { .. } => {
                        (value == "true").then(|| (name.clone(), String::new()))
                    }
                    OptionKind::Value { .. } => Some((name.clone(), value.clone())),
                }
            })
            .collect()
    }

    /// Rewrites option declarations in `text` to the effective values.
    #[must_use]
    pub fn apply_to_source<'t>(&self, text: &'t str) -> Cow<'t, str> {
        if self.changed.is_empty() || !self.changed.keys().any(|name| text.contains(name.as_str()))
        {
            return Cow::Borrowed(text);
        }
        let mut out = String::with_capacity(text.len());
        let mut modified = false;
        for line in text.split_inclusive('\n') {
            let (body, newline) = line
                .strip_suffix('\n')
                .map_or((line, ""), |body| (body, "\n"));
            match self.rewrite_line(body) {
                Some(rewritten) => {
                    out.push_str(&rewritten);
                    modified = true;
                }
                None => out.push_str(body),
            }
            out.push_str(newline);
        }
        if modified {
            Cow::Owned(out)
        } else {
            Cow::Borrowed(text)
        }
    }

    fn rewrite_line(&self, line: &str) -> Option<String> {
        let parsed = parse_option_line(line)?;
        let value = self.changed.get(parsed.name())?;
        let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
        let comment = |c: Option<&str>| c.map_or_else(String::new, |c| format!(" // {c}"));
        Some(match parsed {
            OptionLine::Define {
                name,
                value: None,
                comment: c,
                ..
            } => match value.as_str() {
                "true" => format!("{indent}#define {name}{}", comment(c)),
                "false" => format!("{indent}//#define {name}{}", comment(c)),
                _ => return None,
            },
            OptionLine::Define {
                commented: false,
                name,
                value: Some(_),
                comment: c,
            } => format!("{indent}#define {name} {value}{}", comment(c)),
            OptionLine::Define { .. } => return None,
            OptionLine::Const {
                ty,
                name,
                comment: c,
                ..
            } => format!("{indent}const {ty} {name} = {value};{}", comment(c)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::properties::parse_properties;

    fn discover(text: &str) -> OptionSet {
        OptionSet::discover_in(&[("a.glsl".to_owned(), text.to_owned())])
    }

    const SOURCE: &str = "#define SHADOWS // Enables shadows\n//#define BLOOM\n#define UNUSED\n#define QUALITY 2 // [1 2 4] Sample count\n#define NO_COMMENT 3\n#define EXPR (1 + 2) // [1]\n//#define COMMENTED_VALUE 2 // [1 2]\nconst int shadowMapResolution = 1024; // [512 1024 2048]\nconst float shadowDistanceRenderMul = 1.0;\nconst bool generateShadowMipmap = true;\nconst int myConst = 2; // [1 2]\n#ifdef SHADOWS\n#endif\n#if defined(BLOOM) || defined UNUSED_TOO\n#endif\n";

    #[test]
    fn discovers_iris_style_options() {
        let set = discover(SOURCE);
        let names: Vec<&str> = set.options.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            [
                "BLOOM",
                "QUALITY",
                "SHADOWS",
                "generateShadowMipmap",
                "shadowMapResolution"
            ]
        );
        let quality = &set.options["QUALITY"];
        assert_eq!(
            quality.kind,
            OptionKind::Value {
                default: "2".to_owned(),
                allowed: vec!["1".to_owned(), "2".to_owned(), "4".to_owned()]
            }
        );
        assert_eq!(quality.comment.as_deref(), Some("Sample count"));
        assert_eq!(
            set.options["BLOOM"].kind,
            OptionKind::Toggle { default: false }
        );
        assert_eq!(
            set.options["SHADOWS"].comment.as_deref(),
            Some("Enables shadows")
        );
        assert_eq!(
            set.options["shadowMapResolution"].origin,
            OptionOrigin::Const
        );
        assert_eq!(
            set.options["SHADOWS"].location,
            SourceLocation::new("a.glsl", 1)
        );
    }

    #[test]
    fn conflicting_defaults_are_reported() {
        let set = OptionSet::discover_in(&[
            ("a.glsl".to_owned(), "#define Q 1 // [1 2]\n".to_owned()),
            ("b.glsl".to_owned(), "#define Q 2 // [1 2]\n".to_owned()),
        ]);
        assert_eq!(set.options["Q"].default_value(), "1");
        assert_eq!(set.diagnostics.len(), 1);
    }

    #[test]
    fn profiles_and_user_values_apply_to_source() {
        let props = parse_properties(
            "profile.LOW=!SHADOWS QUALITY=1\nprofile.HIGH=profile.LOW SHADOWS BLOOM QUALITY=4 shadowMapResolution=2048\nscreen=<profile> [MORE] <empty> *\nscreen.MORE=QUALITY\nscreen.MORE.columns=1\nsliders=QUALITY\n",
        );
        let model = OptionsModel::new(discover(SOURCE), &props);
        assert_eq!(
            model.main_screen.as_ref().unwrap().entries,
            [
                ScreenEntry::Profile,
                ScreenEntry::Screen("MORE".to_owned()),
                ScreenEntry::Empty,
                ScreenEntry::Rest
            ]
        );
        assert_eq!(model.screens["MORE"].columns, Some(1));
        assert!(model.sliders.contains("QUALITY"));

        let user = BTreeMap::from([("QUALITY".to_owned(), "2".to_owned())]);
        let resolved = model.resolve(Some("HIGH"), &user);
        assert_eq!(resolved.get("SHADOWS"), Some("true"));
        assert_eq!(resolved.get("BLOOM"), Some("true"));
        assert_eq!(resolved.get("QUALITY"), Some("2"));
        let patched = resolved.apply_to_source(SOURCE);
        assert!(patched.contains("\n#define BLOOM\n"));
        assert!(patched.contains("const int shadowMapResolution = 2048; // [512 1024 2048]"));
        assert!(patched.contains("#define QUALITY 2 // [1 2 4] Sample count"));
        assert_eq!(model.matching_profile(&resolved), None);

        let low = model.resolve(Some("LOW"), &BTreeMap::new());
        assert!(
            low.apply_to_source(SOURCE)
                .starts_with("//#define SHADOWS // Enables shadows\n")
        );
        assert_eq!(model.matching_profile(&low), Some("LOW"));
        let defines = low.defines(&model.options);
        assert_eq!(defines.get("QUALITY").map(String::as_str), Some("1"));
        assert!(!defines.contains_key("SHADOWS"));
    }

    #[test]
    fn invalid_values_are_reported_not_applied() {
        let model = OptionsModel::new(discover(SOURCE), &[]);
        let user = BTreeMap::from([
            ("SHADOWS".to_owned(), "maybe".to_owned()),
            ("NOPE".to_owned(), "1".to_owned()),
        ]);
        let resolved = model.resolve(None, &user);
        assert_eq!(resolved.diagnostics.len(), 2);
        assert!(resolved.changed().is_empty());
    }
}
