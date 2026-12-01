//! Java Edition NBT: an in-memory tag tree plus binary and SNBT codecs.
//!
//! Compounds keep their key order ([`Compound`] is an [`IndexMap`]) and lists keep their element
//! type even when empty, so reading and re-writing binary NBT is byte-for-byte lossless (except
//! for compression framing).

mod binary;
mod mutf8;
mod snbt;

use indexmap::IndexMap;

pub use binary::{Compression, DEFAULT_MAX_DECOMPRESSED, read, read_with_limit, write};
pub use snbt::{parse_snbt, to_snbt};

/// Maximum nesting depth of compounds and lists accepted by the readers.
pub const MAX_DEPTH: usize = 512;

/// An ordered compound tag: key order is preserved on read and write.
pub type Compound = IndexMap<String, Tag>;

/// Errors produced while reading, writing, or parsing NBT.
#[derive(Debug, thiserror::Error)]
pub enum NbtError {
    /// The input ended before a complete tag was read.
    #[error("unexpected end of NBT input")]
    UnexpectedEof,
    /// A tag type byte outside `0..=12`.
    #[error("invalid NBT tag type {0}")]
    InvalidTagType(u8),
    /// The root tag is not a compound.
    #[error("NBT root tag is not a compound (type {0})")]
    RootNotCompound(u8),
    /// A negative array or list length.
    #[error("negative NBT length {0}")]
    NegativeLength(i32),
    /// A length that cannot possibly fit in the remaining input.
    #[error("NBT length {0} exceeds the remaining input")]
    LengthTooLarge(usize),
    /// Nesting deeper than [`MAX_DEPTH`].
    #[error("NBT nesting exceeds the depth limit of {MAX_DEPTH}")]
    TooDeep,
    /// A string that is not valid (modified) UTF-8.
    #[error("invalid modified UTF-8 string in NBT")]
    InvalidString,
    /// A string whose encoding is longer than 65535 bytes.
    #[error("NBT string is too long to encode ({0} bytes)")]
    StringTooLong(usize),
    /// A list or array with more than `i32::MAX` elements.
    #[error("NBT list or array is too long to encode ({0} elements)")]
    ListTooLong(usize),
    /// A list containing elements of different types.
    #[error("NBT list of type {expected:?} cannot contain a {found:?}")]
    ListTypeMismatch {
        /// Element type of the list.
        expected: TagType,
        /// Type of the offending element.
        found: TagType,
    },
    /// The decompressed input exceeds the configured size limit.
    #[error("decompressed NBT exceeds the limit of {0} bytes")]
    DecompressedTooLarge(usize),
    /// An I/O error from (de)compression.
    #[error("NBT I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// A syntax error in SNBT text.
    #[error("SNBT syntax error at byte {position}: {message}")]
    Snbt {
        /// Byte offset of the error in the input text.
        position: usize,
        /// Description of the problem.
        message: String,
    },
}

/// The type of an NBT tag, with its wire id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TagType {
    /// `TAG_End` (0); only valid as the element type of an empty list.
    End,
    /// `TAG_Byte` (1).
    Byte,
    /// `TAG_Short` (2).
    Short,
    /// `TAG_Int` (3).
    Int,
    /// `TAG_Long` (4).
    Long,
    /// `TAG_Float` (5).
    Float,
    /// `TAG_Double` (6).
    Double,
    /// `TAG_Byte_Array` (7).
    ByteArray,
    /// `TAG_String` (8).
    String,
    /// `TAG_List` (9).
    List,
    /// `TAG_Compound` (10).
    Compound,
    /// `TAG_Int_Array` (11).
    IntArray,
    /// `TAG_Long_Array` (12).
    LongArray,
}

impl TagType {
    /// The wire id of this tag type.
    #[must_use]
    pub const fn id(self) -> u8 {
        match self {
            Self::End => 0,
            Self::Byte => 1,
            Self::Short => 2,
            Self::Int => 3,
            Self::Long => 4,
            Self::Float => 5,
            Self::Double => 6,
            Self::ByteArray => 7,
            Self::String => 8,
            Self::List => 9,
            Self::Compound => 10,
            Self::IntArray => 11,
            Self::LongArray => 12,
        }
    }

    /// Decodes a wire id.
    ///
    /// # Errors
    /// [`NbtError::InvalidTagType`] for ids above 12.
    pub const fn from_id(id: u8) -> Result<Self, NbtError> {
        Ok(match id {
            0 => Self::End,
            1 => Self::Byte,
            2 => Self::Short,
            3 => Self::Int,
            4 => Self::Long,
            5 => Self::Float,
            6 => Self::Double,
            7 => Self::ByteArray,
            8 => Self::String,
            9 => Self::List,
            10 => Self::Compound,
            11 => Self::IntArray,
            12 => Self::LongArray,
            other => return Err(NbtError::InvalidTagType(other)),
        })
    }
}

/// A single NBT value.
#[derive(Debug, Clone, PartialEq)]
pub enum Tag {
    /// Signed 8-bit integer.
    Byte(i8),
    /// Signed 16-bit integer.
    Short(i16),
    /// Signed 32-bit integer.
    Int(i32),
    /// Signed 64-bit integer.
    Long(i64),
    /// 32-bit float.
    Float(f32),
    /// 64-bit float.
    Double(f64),
    /// Array of signed bytes.
    ByteArray(Vec<i8>),
    /// UTF-8 string (modified UTF-8 on the wire).
    String(String),
    /// Homogeneous list.
    List(List),
    /// Ordered compound.
    Compound(Compound),
    /// Array of 32-bit integers.
    IntArray(Vec<i32>),
    /// Array of 64-bit integers.
    LongArray(Vec<i64>),
}

impl Tag {
    /// The type of this tag.
    #[must_use]
    pub const fn tag_type(&self) -> TagType {
        match self {
            Self::Byte(_) => TagType::Byte,
            Self::Short(_) => TagType::Short,
            Self::Int(_) => TagType::Int,
            Self::Long(_) => TagType::Long,
            Self::Float(_) => TagType::Float,
            Self::Double(_) => TagType::Double,
            Self::ByteArray(_) => TagType::ByteArray,
            Self::String(_) => TagType::String,
            Self::List(_) => TagType::List,
            Self::Compound(_) => TagType::Compound,
            Self::IntArray(_) => TagType::IntArray,
            Self::LongArray(_) => TagType::LongArray,
        }
    }

    /// Any integer tag (byte, short, int, long) widened to `i64`.
    #[must_use]
    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Self::Byte(v) => Some(i64::from(v)),
            Self::Short(v) => Some(i64::from(v)),
            Self::Int(v) => Some(i64::from(v)),
            Self::Long(v) => Some(v),
            _ => None,
        }
    }

    /// Any integer tag that fits in `i32`.
    #[must_use]
    pub fn as_i32(&self) -> Option<i32> {
        self.as_i64().and_then(|v| i32::try_from(v).ok())
    }

    /// Any numeric tag as `f64`.
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        match *self {
            Self::Float(v) => Some(f64::from(v)),
            Self::Double(v) => Some(v),
            Self::Byte(v) => Some(f64::from(v)),
            Self::Short(v) => Some(f64::from(v)),
            Self::Int(v) => Some(f64::from(v)),
            _ => None,
        }
    }

    /// The string, if this is a string tag.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            _ => None,
        }
    }

    /// The compound, if this is a compound tag.
    #[must_use]
    pub const fn as_compound(&self) -> Option<&Compound> {
        match self {
            Self::Compound(c) => Some(c),
            _ => None,
        }
    }

    /// The list, if this is a list tag.
    #[must_use]
    pub const fn as_list(&self) -> Option<&List> {
        match self {
            Self::List(l) => Some(l),
            _ => None,
        }
    }
}

impl From<Compound> for Tag {
    fn from(value: Compound) -> Self {
        Self::Compound(value)
    }
}

impl From<List> for Tag {
    fn from(value: List) -> Self {
        Self::List(value)
    }
}

impl From<String> for Tag {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<&str> for Tag {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

/// A homogeneous NBT list that remembers its element type even when empty.
#[derive(Debug, Clone, PartialEq)]
pub struct List {
    element: TagType,
    items: Vec<Tag>,
}

impl Default for List {
    fn default() -> Self {
        Self::empty(TagType::End)
    }
}

impl List {
    /// An empty list declared with the given element type.
    #[must_use]
    pub const fn empty(element: TagType) -> Self {
        Self {
            element,
            items: Vec::new(),
        }
    }

    /// Builds a list, inferring the element type from the first item (`End` when empty).
    ///
    /// # Errors
    /// [`NbtError::ListTypeMismatch`] if the items have different types.
    pub fn from_tags(items: Vec<Tag>) -> Result<Self, NbtError> {
        let element = items.first().map_or(TagType::End, Tag::tag_type);
        Self::check(element, &items)?;
        Ok(Self { element, items })
    }

    /// Builds a list with an explicit element type.
    ///
    /// # Errors
    /// [`NbtError::ListTypeMismatch`] if any item does not match `element`.
    pub fn with_type(element: TagType, items: Vec<Tag>) -> Result<Self, NbtError> {
        Self::check(element, &items)?;
        Ok(Self { element, items })
    }

    /// A list of compounds. Like Java's `NbtList`, an empty result has element type `End`.
    #[must_use]
    pub fn of_compounds(items: impl IntoIterator<Item = Compound>) -> Self {
        Self::typed(
            TagType::Compound,
            items.into_iter().map(Tag::Compound).collect(),
        )
    }

    const fn typed(element: TagType, items: Vec<Tag>) -> Self {
        let element = if items.is_empty() {
            TagType::End
        } else {
            element
        };
        Self { element, items }
    }

    /// A list of ints (element type `End` when empty).
    #[must_use]
    pub fn of_ints(items: impl IntoIterator<Item = i32>) -> Self {
        Self::typed(TagType::Int, items.into_iter().map(Tag::Int).collect())
    }

    /// A list of doubles (element type `End` when empty).
    #[must_use]
    pub fn of_doubles(items: impl IntoIterator<Item = f64>) -> Self {
        Self::typed(
            TagType::Double,
            items.into_iter().map(Tag::Double).collect(),
        )
    }

    fn check(element: TagType, items: &[Tag]) -> Result<(), NbtError> {
        if let Some(bad) = items.iter().find(|t| t.tag_type() != element) {
            return Err(NbtError::ListTypeMismatch {
                expected: element,
                found: bad.tag_type(),
            });
        }
        Ok(())
    }

    /// Appends an item. An empty `End`-typed list adopts the item's type.
    ///
    /// # Errors
    /// [`NbtError::ListTypeMismatch`] if the item's type differs from the list's.
    pub fn push(&mut self, tag: Tag) -> Result<(), NbtError> {
        if self.items.is_empty() && self.element == TagType::End {
            self.element = tag.tag_type();
        }
        Self::check(self.element, std::slice::from_ref(&tag))?;
        self.items.push(tag);
        Ok(())
    }

    /// Declared element type.
    #[must_use]
    pub const fn element_type(&self) -> TagType {
        self.element
    }

    /// Number of items.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the list has no items.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The items.
    #[must_use]
    pub fn items(&self) -> &[Tag] {
        &self.items
    }

    /// Iterates the items.
    pub fn iter(&self) -> std::slice::Iter<'_, Tag> {
        self.items.iter()
    }

    /// Iterates the compound items, skipping anything else.
    pub fn compounds(&self) -> impl Iterator<Item = &Compound> {
        self.items.iter().filter_map(Tag::as_compound)
    }

    /// Consumes the list, returning its items.
    #[must_use]
    pub fn into_items(self) -> Vec<Tag> {
        self.items
    }
}

impl<'a> IntoIterator for &'a List {
    type Item = &'a Tag;
    type IntoIter = std::slice::Iter<'a, Tag>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}
