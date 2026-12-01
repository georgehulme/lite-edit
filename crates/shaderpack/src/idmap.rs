//! Block, item and entity id maps (`block.properties`, `item.properties`, `entity.properties`).
//!
//! Each `<prefix>.<id> = name name:prop=value ...` entry assigns a numeric id (seen by shaders as
//! `mc_Entity.x`, `heldItemId`, `entityId`) to names with optional block-state filters.
//! `block.properties` may also contain `layer.<render layer> = ...` overrides.

use std::collections::BTreeMap;

use crate::diagnostics::{Diagnostic, Severity, SourceLocation};
use crate::properties::Property;

/// A required block-state property value (any of `values`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateFilter {
    /// Property name, e.g. `facing`.
    pub property: String,
    /// Accepted values, e.g. `["north", "south"]`.
    pub values: Vec<String>,
}

/// Matches a block, item or entity by name and optional states.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameMatcher {
    /// Namespace, `minecraft` when omitted.
    pub namespace: String,
    /// Path, e.g. `oak_log`.
    pub name: String,
    /// All filters must match.
    pub states: Vec<StateFilter>,
}

impl NameMatcher {
    /// Parses `name`, `ns:name`, `name:prop=v1,v2` or `ns:name:prop=v:prop2=v`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let mut names = Vec::new();
        let mut states = Vec::new();
        for part in text.split(':') {
            if let Some((property, values)) = part.split_once('=') {
                states.push(StateFilter {
                    property: property.to_owned(),
                    values: values.split(',').map(str::to_owned).collect(),
                });
            } else if states.is_empty() {
                names.push(part);
            } else {
                return None;
            }
        }
        let (namespace, name) = match names.as_slice() {
            [name] => ("minecraft", *name),
            [namespace, name] => (*namespace, *name),
            _ => return None,
        };
        if name.is_empty() || namespace.is_empty() {
            return None;
        }
        Some(Self {
            namespace: namespace.to_owned(),
            name: name.to_owned(),
            states,
        })
    }

    /// Whether this matcher accepts `namespace:name` with states given by `state`.
    #[must_use]
    pub fn matches(
        &self,
        namespace: &str,
        name: &str,
        state: &dyn Fn(&str) -> Option<String>,
    ) -> bool {
        self.namespace == namespace
            && self.name == name
            && self.states.iter().all(|filter| {
                state(&filter.property).is_some_and(|value| filter.values.contains(&value))
            })
    }
}

/// One `<prefix>.<id> = ...` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdEntry {
    /// The numeric id.
    pub id: u32,
    /// The names it applies to.
    pub matchers: Vec<NameMatcher>,
}

/// A parsed id map.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IdMap {
    /// Entries in file order.
    pub entries: Vec<IdEntry>,
    /// `layer.<name>` render-layer overrides (block.properties only).
    pub layers: BTreeMap<String, Vec<NameMatcher>>,
    /// Ignored entries (legacy numeric ids, malformed names, ...).
    pub diagnostics: Vec<Diagnostic>,
}

impl IdMap {
    /// Builds an id map from preprocessed properties, reading keys `<prefix>.<id>`.
    #[must_use]
    pub fn parse(properties: &[Property], prefix: &str, path: &str) -> Self {
        let mut map = Self::default();
        for property in properties {
            let location = SourceLocation::new(path, property.line);
            if let Some(layer) = property.key.strip_prefix("layer.") {
                let matchers = map.matchers(&property.value, &location);
                map.layers
                    .entry(layer.to_owned())
                    .or_default()
                    .extend(matchers);
                continue;
            }
            let Some(id) = property
                .key
                .strip_prefix(prefix)
                .and_then(|k| k.strip_prefix('.'))
            else {
                continue;
            };
            let Ok(id) = id.parse() else {
                map.diagnostics.push(
                    Diagnostic::new(
                        Severity::Warning,
                        format!("ignoring non-numeric id `{}`", property.key),
                    )
                    .at(location),
                );
                continue;
            };
            let matchers = map.matchers(&property.value, &location);
            map.entries.push(IdEntry { id, matchers });
        }
        map
    }

    fn matchers(&mut self, value: &str, location: &SourceLocation) -> Vec<NameMatcher> {
        value
            .split_whitespace()
            .filter_map(|word| {
                let parsed =
                    NameMatcher::parse(word).filter(|_| !word.bytes().all(|b| b.is_ascii_digit()));
                if parsed.is_none() {
                    self.diagnostics.push(
                        Diagnostic::new(
                            Severity::Warning,
                            format!("ignoring unsupported name `{word}`"),
                        )
                        .at(location.clone()),
                    );
                }
                parsed
            })
            .collect()
    }

    /// The id of the first entry matching `namespace:name` with the given states.
    #[must_use]
    pub fn lookup(
        &self,
        namespace: &str,
        name: &str,
        state: &dyn Fn(&str) -> Option<String>,
    ) -> Option<u32> {
        self.entries
            .iter()
            .find(|entry| {
                entry
                    .matchers
                    .iter()
                    .any(|m| m.matches(namespace, name, state))
            })
            .map(|entry| entry.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::properties::parse_properties;

    #[test]
    fn parses_names_states_and_layers() {
        let props = parse_properties(
            "block.10=oak_log:axis=y minecraft:stone mod:thing:facing=north,south:lit=true\nblock.11=oak_log\nblock.12=1 2\nblock.x=stone\nlayer.translucent=glass\nitem.5=stone\n",
        );
        let map = IdMap::parse(&props, "block", "block.properties");
        assert_eq!(map.entries.len(), 3);
        assert_eq!(map.layers["translucent"][0].name, "glass");
        assert_eq!(map.diagnostics.len(), 3, "{:?}", map.diagnostics);
        let thing = &map.entries[0].matchers[2];
        assert_eq!(thing.namespace, "mod");
        assert_eq!(thing.states[0].values, ["north", "south"]);

        let axis = |value: &'static str| move |p: &str| (p == "axis").then(|| value.to_owned());
        assert_eq!(map.lookup("minecraft", "oak_log", &axis("y")), Some(10));
        assert_eq!(map.lookup("minecraft", "oak_log", &axis("x")), Some(11));
        assert_eq!(map.lookup("minecraft", "stone", &|_| None), Some(10));
        assert_eq!(map.lookup("minecraft", "dirt", &|_| None), None);
    }
}
