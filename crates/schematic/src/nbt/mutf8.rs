//! Java's "modified UTF-8": NUL is `C0 80` and supplementary characters are CESU-8 surrogate
//! pairs.

use super::NbtError;

/// Appends the modified UTF-8 encoding of `s` to `out`.
pub fn encode(s: &str, out: &mut Vec<u8>) {
    if s.bytes().all(|b| b != 0 && b < 0x80) {
        out.extend_from_slice(s.as_bytes());
        return;
    }
    let mut units = [0u16; 2];
    for ch in s.chars() {
        for &unit in ch.encode_utf16(&mut units).iter() {
            let [hi, lo] = unit.to_be_bytes();
            match unit {
                0x0001..=0x007F => out.push(lo),
                0x0000 | 0x0080..=0x07FF => {
                    // 110xxxxx 10xxxxxx over the low 11 bits.
                    out.push(0xC0 | ((hi & 0x07) << 2) | (lo >> 6));
                    out.push(0x80 | (lo & 0x3F));
                }
                _ => {
                    out.push(0xE0 | (hi >> 4));
                    out.push(0x80 | ((hi & 0x0F) << 2) | (lo >> 6));
                    out.push(0x80 | (lo & 0x3F));
                }
            }
        }
    }
}

/// Decodes modified UTF-8 (standard UTF-8 without 4-byte sequences is accepted as well).
pub fn decode(bytes: &[u8]) -> Result<String, NbtError> {
    if bytes.is_ascii() {
        return std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| NbtError::InvalidString);
    }
    let mut units: Vec<u16> = Vec::with_capacity(bytes.len());
    let mut iter = bytes.iter().copied();
    let cont = |b: Option<u8>| -> Result<u16, NbtError> {
        match b {
            Some(b) if b & 0xC0 == 0x80 => Ok(u16::from(b & 0x3F)),
            _ => Err(NbtError::InvalidString),
        }
    };
    while let Some(b) = iter.next() {
        let unit = if b < 0x80 {
            u16::from(b)
        } else if b & 0xE0 == 0xC0 {
            (u16::from(b & 0x1F) << 6) | cont(iter.next())?
        } else if b & 0xF0 == 0xE0 {
            let c1 = cont(iter.next())?;
            let c2 = cont(iter.next())?;
            (u16::from(b & 0x0F) << 12) | (c1 << 6) | c2
        } else {
            return Err(NbtError::InvalidString);
        };
        units.push(unit);
    }
    String::from_utf16(&units).map_err(|_| NbtError::InvalidString)
}
