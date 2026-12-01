//! Litematica's packed bit array (`LitematicaBitArray`).
//!
//! Entries are `bits` wide and packed little-endian into 64-bit words. Unlike the vanilla 1.16+
//! chunk format, an entry may span two adjacent words.

/// Bits per entry Litematica uses for a palette of `palette_len` states:
/// `max(2, ceil(log2(palette_len)))`.
#[must_use]
pub fn bits_for_palette(palette_len: usize) -> u32 {
    let max_index = palette_len.saturating_sub(1);
    let needed = usize::BITS.saturating_sub(max_index.leading_zeros());
    needed.max(2)
}

/// Number of 64-bit words needed for `len` entries of `bits` bits, or `None` on overflow.
#[must_use]
pub fn words_needed(bits: u32, len: u64) -> Option<usize> {
    let total = len.checked_mul(u64::from(bits))?;
    usize::try_from(total.div_ceil(64)).ok()
}

/// A fixed-length array of `bits`-wide unsigned entries packed into `u64` words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedArray {
    bits: u32,
    len: u64,
    mask: u64,
    words: Vec<u64>,
}

impl PackedArray {
    /// A zeroed array. Returns `None` if `bits` is not in `1..=32` or the size overflows.
    #[must_use]
    pub fn new(bits: u32, len: u64) -> Option<Self> {
        let words = words_needed(bits, len)?;
        Self::from_words(bits, len, vec![0; words])
    }

    /// Wraps existing words (extra trailing words are kept). Returns `None` if `bits` is not in
    /// `1..=32` or `words` is too short for `len` entries.
    #[must_use]
    pub fn from_words(bits: u32, len: u64, words: Vec<u64>) -> Option<Self> {
        if !(1..=32).contains(&bits) || words.len() < words_needed(bits, len)? {
            return None;
        }
        let mask = u64::MAX.checked_shr(64_u32.saturating_sub(bits))?;
        Some(Self {
            bits,
            len,
            mask,
            words,
        })
    }

    /// Wraps NBT long-array data; see [`PackedArray::from_words`].
    #[must_use]
    pub fn from_longs(bits: u32, len: u64, longs: &[i64]) -> Option<Self> {
        let words = longs
            .iter()
            .map(|&l| u64::from_ne_bytes(l.to_ne_bytes()))
            .collect();
        Self::from_words(bits, len, words)
    }

    /// The words as NBT longs.
    #[must_use]
    pub fn to_longs(&self) -> Vec<i64> {
        self.words
            .iter()
            .map(|&w| i64::from_ne_bytes(w.to_ne_bytes()))
            .collect()
    }

    /// Bits per entry.
    #[must_use]
    pub const fn bits(&self) -> u32 {
        self.bits
    }

    /// Number of entries.
    #[must_use]
    pub const fn len(&self) -> u64 {
        self.len
    }

    /// Whether the array has no entries.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Word index, bit offset, and whether the entry spills into the next word.
    fn locate(&self, index: u64) -> Option<(usize, u32, bool)> {
        if index >= self.len {
            return None;
        }
        let start = index.checked_mul(u64::from(self.bits))?;
        let word = usize::try_from(start.checked_shr(6)?).ok()?;
        let offset = u32::try_from(start & 63).ok()?;
        let spans = offset.checked_add(self.bits)? > 64;
        Some((word, offset, spans))
    }

    /// The entry at `index`, or `None` if out of range.
    #[must_use]
    pub fn get(&self, index: u64) -> Option<u32> {
        let (word, offset, spans) = self.locate(index)?;
        let mut value = self.words.get(word)?.wrapping_shr(offset);
        if spans {
            let next = *self.words.get(word.checked_add(1)?)?;
            value |= next.wrapping_shl(64_u32.saturating_sub(offset));
        }
        u32::try_from(value & self.mask).ok()
    }

    /// Stores `value` (truncated to `bits`) at `index`. Returns `None` if out of range.
    pub fn set(&mut self, index: u64, value: u32) -> Option<()> {
        let (word, offset, spans) = self.locate(index)?;
        let value = u64::from(value) & self.mask;
        let first = self.words.get_mut(word)?;
        *first = (*first & !self.mask.wrapping_shl(offset)) | value.wrapping_shl(offset);
        if spans {
            let shift = 64_u32.saturating_sub(offset);
            let next = self.words.get_mut(word.checked_add(1)?)?;
            *next = (*next & !self.mask.wrapping_shr(shift)) | value.wrapping_shr(shift);
        }
        Some(())
    }
}
