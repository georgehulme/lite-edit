use std::fmt;

/// A namespaced resource identifier such as `minecraft:block/stone`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ResourceLocation {
    /// Namespace, `minecraft` when omitted.
    pub namespace: String,
    /// Path within the namespace, without kind directory or extension.
    pub path: String,
}

impl ResourceLocation {
    /// Parses `namespace:path` or `path` (defaulting to the `minecraft` namespace).
    #[must_use]
    pub fn parse(id: &str) -> Self {
        match id.split_once(':') {
            Some((ns, path)) if !ns.is_empty() => Self::new(ns, path),
            Some((_, path)) => Self::new("minecraft", path),
            None => Self::new("minecraft", id),
        }
    }

    /// Creates a location from its parts.
    #[must_use]
    pub fn new(namespace: &str, path: &str) -> Self {
        Self {
            namespace: namespace.to_owned(),
            path: path.to_owned(),
        }
    }

    /// The pack-relative file path for this location of the given kind, e.g.
    /// `asset_path("models", ".json")` → `assets/minecraft/models/block/stone.json`.
    #[must_use]
    pub fn asset_path(&self, kind: &str, extension: &str) -> String {
        format!("assets/{}/{kind}/{}{extension}", self.namespace, self.path)
    }

    /// Returns a location with `suffix` appended to the path.
    #[must_use]
    pub fn with_suffix(&self, suffix: &str) -> Self {
        Self {
            namespace: self.namespace.clone(),
            path: format!("{}{suffix}", self.path),
        }
    }
}

impl fmt::Display for ResourceLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.namespace, self.path)
    }
}
