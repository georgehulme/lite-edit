//! Block states and the interning palette.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

/// Namespaced id of air, always palette id 0.
pub const AIR: &str = "minecraft:air";

/// A block id plus its sorted property map, e.g. `minecraft:oak_stairs[facing=east,half=top]`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockState {
    name: Arc<str>,
    properties: Vec<(String, String)>,
}

impl BlockState {
    /// Creates a state; properties are sorted by key (a repeated key keeps its last value).
    #[must_use]
    pub fn new(name: impl Into<Arc<str>>, properties: Vec<(String, String)>) -> Self {
        let mut properties = properties;
        properties.reverse();
        properties.sort_by(|a, b| a.0.cmp(&b.0));
        properties.dedup_by(|a, b| a.0 == b.0);
        Self {
            name: name.into(),
            properties,
        }
    }

    /// A state without properties.
    #[must_use]
    pub fn simple(name: impl Into<Arc<str>>) -> Self {
        Self {
            name: name.into(),
            properties: Vec::new(),
        }
    }

    /// `minecraft:air`.
    #[must_use]
    pub fn air() -> Self {
        Self::simple(AIR)
    }

    /// Parses `name` or `name[key=value,...]`.
    ///
    /// Returns `None` for malformed brackets or properties without `=`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let Some((name, rest)) = text.split_once('[') else {
            return (!text.is_empty() && !text.contains(']')).then(|| Self::simple(text));
        };
        let body = rest.strip_suffix(']')?;
        if name.is_empty() {
            return None;
        }
        let mut properties = Vec::new();
        for part in body.split(',').filter(|p| !p.trim().is_empty()) {
            let (k, v) = part.split_once('=')?;
            properties.push((k.trim().to_owned(), v.trim().to_owned()));
        }
        Some(Self::new(name, properties))
    }

    /// The namespaced block id.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The shared name string (cheap to clone).
    #[must_use]
    pub const fn name_arc(&self) -> &Arc<str> {
        &self.name
    }

    /// Properties sorted by key.
    #[must_use]
    pub fn properties(&self) -> &[(String, String)] {
        &self.properties
    }

    /// Value of one property.
    #[must_use]
    pub fn property(&self, key: &str) -> Option<&str> {
        self.properties
            .binary_search_by(|(k, _)| k.as_str().cmp(key))
            .ok()
            .and_then(|i| self.properties.get(i))
            .map(|(_, v)| v.as_str())
    }

    /// Whether this is `minecraft:air` (properties are ignored).
    #[must_use]
    pub fn is_air(&self) -> bool {
        &*self.name == AIR
    }
}

impl fmt::Display for BlockState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)?;
        if !self.properties.is_empty() {
            f.write_str("[")?;
            for (i, (k, v)) in self.properties.iter().enumerate() {
                if i > 0 {
                    f.write_str(",")?;
                }
                write!(f, "{k}={v}")?;
            }
            f.write_str("]")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
struct PaletteInner {
    states: Vec<BlockState>,
    index: HashMap<BlockState, u32>,
}

/// An append-only table mapping [`BlockState`]s to dense `u32` ids. Id 0 is always air.
///
/// Cloning is O(1) (the table is shared copy-on-write).
#[derive(Debug, Clone)]
pub struct Palette {
    inner: Arc<PaletteInner>,
}

impl Default for Palette {
    fn default() -> Self {
        Self::new()
    }
}

impl PartialEq for Palette {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner) || self.inner.states == other.inner.states
    }
}

impl Palette {
    /// A palette containing only air (id 0).
    #[must_use]
    pub fn new() -> Self {
        let air = BlockState::air();
        Self {
            inner: Arc::new(PaletteInner {
                index: HashMap::from([(air.clone(), 0)]),
                states: vec![air],
            }),
        }
    }

    /// The id of `state`, adding it if new. Returns `None` only if the palette already holds
    /// `u32::MAX` states.
    pub fn intern(&mut self, state: &BlockState) -> Option<u32> {
        if let Some(&id) = self.inner.index.get(state) {
            return Some(id);
        }
        let id = u32::try_from(self.inner.states.len()).ok()?;
        let inner = Arc::make_mut(&mut self.inner);
        inner.states.push(state.clone());
        inner.index.insert(state.clone(), id);
        Some(id)
    }

    /// The id of `state`, if present.
    #[must_use]
    pub fn id_of(&self, state: &BlockState) -> Option<u32> {
        self.inner.index.get(state).copied()
    }

    /// The state with id `id`.
    #[must_use]
    pub fn get(&self, id: u32) -> Option<&BlockState> {
        self.inner.states.get(usize::try_from(id).ok()?)
    }

    /// Number of states (always at least 1).
    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.states.len()
    }

    /// Always `false`: the palette contains air.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        false
    }

    /// States in id order.
    #[must_use]
    pub fn states(&self) -> &[BlockState] {
        &self.inner.states
    }
}
