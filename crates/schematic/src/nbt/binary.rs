//! Big-endian Java NBT binary encoding, optionally gzip-compressed.

use std::io::{Read, Write};

use flate2::Compression as GzLevel;
use flate2::read::MultiGzDecoder;
use flate2::write::GzEncoder;

use super::{Compound, List, MAX_DEPTH, NbtError, Tag, TagType, mutf8};

/// Default cap on the decompressed size of gzip input (1 GiB).
pub const DEFAULT_MAX_DECOMPRESSED: usize = 1 << 30;

/// Compression framing of binary NBT.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Compression {
    /// Raw NBT.
    None,
    /// Gzip, as used by `.litematic`, `.schem` and structure `.nbt` files.
    #[default]
    Gzip,
}

/// Reads a binary NBT document, auto-detecting gzip compression.
///
/// Returns the root tag's name, its compound, and the detected compression. Bytes after the root
/// compound are ignored.
///
/// # Errors
/// Any [`NbtError`] for malformed, truncated, or oversized input.
pub fn read(bytes: &[u8]) -> Result<(String, Compound, Compression), NbtError> {
    read_with_limit(bytes, DEFAULT_MAX_DECOMPRESSED)
}

/// Like [`read`], with an explicit cap on the decompressed size.
///
/// # Errors
/// Any [`NbtError`] for malformed, truncated, or oversized input.
pub fn read_with_limit(
    bytes: &[u8],
    max_decompressed: usize,
) -> Result<(String, Compound, Compression), NbtError> {
    if bytes.starts_with(&[0x1F, 0x8B]) {
        let mut out = Vec::new();
        let limit = u64::try_from(max_decompressed)
            .unwrap_or(u64::MAX)
            .saturating_add(1);
        MultiGzDecoder::new(bytes)
            .take(limit)
            .read_to_end(&mut out)?;
        if out.len() > max_decompressed {
            return Err(NbtError::DecompressedTooLarge(max_decompressed));
        }
        let (name, root) = read_raw(&out)?;
        Ok((name, root, Compression::Gzip))
    } else {
        let (name, root) = read_raw(bytes)?;
        Ok((name, root, Compression::None))
    }
}

/// Writes a binary NBT document with the given root name and compression.
///
/// # Errors
/// Strings over 65535 encoded bytes, lists over `i32::MAX` items, mistyped lists, nesting deeper
/// than [`MAX_DEPTH`], or I/O errors from the compressor.
pub fn write(name: &str, root: &Compound, compression: Compression) -> Result<Vec<u8>, NbtError> {
    let mut raw = Vec::new();
    raw.push(TagType::Compound.id());
    write_string(&mut raw, name)?;
    write_compound(&mut raw, root, 0)?;
    match compression {
        Compression::None => Ok(raw),
        Compression::Gzip => {
            let mut enc = GzEncoder::new(Vec::new(), GzLevel::default());
            enc.write_all(&raw)?;
            Ok(enc.finish()?)
        }
    }
}

fn read_raw(bytes: &[u8]) -> Result<(String, Compound), NbtError> {
    let mut r = Reader { bytes, pos: 0 };
    let ty = r.u8()?;
    if ty != TagType::Compound.id() {
        return Err(NbtError::RootNotCompound(ty));
    }
    let name = r.string()?;
    let root = r.compound(0)?;
    Ok((name, root))
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    const fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], NbtError> {
        let end = self.pos.checked_add(n).ok_or(NbtError::UnexpectedEof)?;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or(NbtError::UnexpectedEof)?;
        self.pos = end;
        Ok(slice)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], NbtError> {
        let slice = self.take(N)?;
        <[u8; N]>::try_from(slice).map_err(|_| NbtError::UnexpectedEof)
    }

    fn u8(&mut self) -> Result<u8, NbtError> {
        Ok(u8::from_be_bytes(self.array()?))
    }

    fn i32(&mut self) -> Result<i32, NbtError> {
        Ok(i32::from_be_bytes(self.array()?))
    }

    /// Reads an `i32` length and checks that `len * min_elem_size` bytes remain.
    fn len(&mut self, min_elem_size: usize) -> Result<usize, NbtError> {
        let raw = self.i32()?;
        let len = usize::try_from(raw).map_err(|_| NbtError::NegativeLength(raw))?;
        let needed = len
            .checked_mul(min_elem_size)
            .ok_or(NbtError::LengthTooLarge(len))?;
        if needed > self.remaining() {
            return Err(NbtError::LengthTooLarge(len));
        }
        Ok(len)
    }

    fn string(&mut self) -> Result<String, NbtError> {
        let len = u16::from_be_bytes(self.array()?);
        let bytes = self.take(usize::from(len))?;
        mutf8::decode(bytes)
    }

    fn compound(&mut self, depth: usize) -> Result<Compound, NbtError> {
        if depth >= MAX_DEPTH {
            return Err(NbtError::TooDeep);
        }
        let mut map = Compound::new();
        loop {
            let ty = TagType::from_id(self.u8()?)?;
            if ty == TagType::End {
                return Ok(map);
            }
            let name = self.string()?;
            let tag = self.payload(ty, depth)?;
            map.insert(name, tag);
        }
    }

    fn payload(&mut self, ty: TagType, depth: usize) -> Result<Tag, NbtError> {
        Ok(match ty {
            TagType::End => return Err(NbtError::InvalidTagType(0)),
            TagType::Byte => Tag::Byte(i8::from_be_bytes(self.array()?)),
            TagType::Short => Tag::Short(i16::from_be_bytes(self.array()?)),
            TagType::Int => Tag::Int(self.i32()?),
            TagType::Long => Tag::Long(i64::from_be_bytes(self.array()?)),
            TagType::Float => Tag::Float(f32::from_be_bytes(self.array()?)),
            TagType::Double => Tag::Double(f64::from_be_bytes(self.array()?)),
            TagType::ByteArray => {
                let len = self.len(1)?;
                Tag::ByteArray(
                    self.take(len)?
                        .iter()
                        .map(|&b| i8::from_be_bytes([b]))
                        .collect(),
                )
            }
            TagType::String => Tag::String(self.string()?),
            TagType::List => Tag::List(self.list(depth)?),
            TagType::Compound => Tag::Compound(self.compound(depth.saturating_add(1))?),
            TagType::IntArray => {
                let len = self.len(4)?;
                let bytes = self.take(len.saturating_mul(4))?;
                Tag::IntArray(
                    bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|c| i32::from_be_bytes(*c))
                        .collect(),
                )
            }
            TagType::LongArray => {
                let len = self.len(8)?;
                let bytes = self.take(len.saturating_mul(8))?;
                Tag::LongArray(
                    bytes
                        .as_chunks::<8>()
                        .0
                        .iter()
                        .map(|c| i64::from_be_bytes(*c))
                        .collect(),
                )
            }
        })
    }

    fn list(&mut self, depth: usize) -> Result<List, NbtError> {
        if depth.saturating_add(1) >= MAX_DEPTH {
            return Err(NbtError::TooDeep);
        }
        let elem = TagType::from_id(self.u8()?)?;
        let min_size = match elem {
            TagType::End | TagType::Byte | TagType::Compound => 1,
            TagType::Short | TagType::String => 2,
            TagType::Int
            | TagType::Float
            | TagType::ByteArray
            | TagType::IntArray
            | TagType::LongArray => 4,
            TagType::List => 5,
            TagType::Long | TagType::Double => 8,
        };
        let len = self.len(min_size)?;
        if elem == TagType::End && len > 0 {
            return Err(NbtError::InvalidTagType(0));
        }
        let mut items = Vec::with_capacity(len);
        for _ in 0..len {
            items.push(self.payload(elem, depth.saturating_add(1))?);
        }
        List::with_type(elem, items)
    }
}

fn write_string(out: &mut Vec<u8>, s: &str) -> Result<(), NbtError> {
    let start = out.len();
    out.extend_from_slice(&[0, 0]);
    mutf8::encode(s, out);
    let len = out.len().saturating_sub(start).saturating_sub(2);
    let len16 = u16::try_from(len).map_err(|_| NbtError::StringTooLong(len))?;
    if let Some(slot) = out.get_mut(start..start.saturating_add(2)) {
        slot.copy_from_slice(&len16.to_be_bytes());
    }
    Ok(())
}

fn write_len(out: &mut Vec<u8>, len: usize) -> Result<(), NbtError> {
    let len32 = i32::try_from(len).map_err(|_| NbtError::ListTooLong(len))?;
    out.extend_from_slice(&len32.to_be_bytes());
    Ok(())
}

fn write_compound(out: &mut Vec<u8>, map: &Compound, depth: usize) -> Result<(), NbtError> {
    if depth >= MAX_DEPTH {
        return Err(NbtError::TooDeep);
    }
    for (key, tag) in map {
        out.push(tag.tag_type().id());
        write_string(out, key)?;
        write_payload(out, tag, depth)?;
    }
    out.push(TagType::End.id());
    Ok(())
}

fn write_payload(out: &mut Vec<u8>, tag: &Tag, depth: usize) -> Result<(), NbtError> {
    match tag {
        Tag::Byte(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Short(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Int(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Long(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Float(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Double(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::ByteArray(v) => {
            write_len(out, v.len())?;
            out.extend(v.iter().flat_map(|b| b.to_be_bytes()));
        }
        Tag::String(s) => write_string(out, s)?,
        Tag::List(list) => {
            if depth.saturating_add(1) >= MAX_DEPTH {
                return Err(NbtError::TooDeep);
            }
            let elem = list.element_type();
            out.push(elem.id());
            write_len(out, list.len())?;
            for item in list {
                if item.tag_type() != elem {
                    return Err(NbtError::ListTypeMismatch {
                        expected: elem,
                        found: item.tag_type(),
                    });
                }
                write_payload(out, item, depth.saturating_add(1))?;
            }
        }
        Tag::Compound(map) => write_compound(out, map, depth.saturating_add(1))?,
        Tag::IntArray(v) => {
            write_len(out, v.len())?;
            out.reserve(v.len().saturating_mul(4));
            out.extend(v.iter().flat_map(|x| x.to_be_bytes()));
        }
        Tag::LongArray(v) => {
            write_len(out, v.len())?;
            out.reserve(v.len().saturating_mul(8));
            out.extend(v.iter().flat_map(|x| x.to_be_bytes()));
        }
    }
    Ok(())
}
