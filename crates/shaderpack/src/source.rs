//! Access to the files of a shader pack, from a directory or a `.zip` archive.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use crate::preprocess::SourceProvider;

/// A failure to open a shader pack.
#[derive(Debug, thiserror::Error)]
pub enum PackError {
    /// A file or directory could not be read.
    #[error("cannot read {path}: {source}")]
    Io {
        /// The path that failed.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// The archive is not a readable zip file.
    #[error("cannot read zip archive {path}: {message}")]
    Zip {
        /// The archive.
        path: PathBuf,
        /// What went wrong.
        message: String,
    },
    /// Neither the directory nor the archive contains a `shaders/` folder.
    #[error("{0} does not contain a shaders/ folder")]
    NoShadersDirectory(PathBuf),
}

const MAX_DIRECTORY_DEPTH: usize = 16;

/// The files under a pack's `shaders/` directory. Paths are relative to `shaders/` and use `/`.
#[derive(Clone, Debug)]
pub struct PackFiles {
    storage: Storage,
}

#[derive(Clone, Debug)]
enum Storage {
    Directory(PathBuf),
    Memory(BTreeMap<String, Vec<u8>>),
}

impl PackFiles {
    /// Opens a pack directory (containing `shaders/`) or a `.zip` archive (whose `shaders/` may
    /// be nested inside one top-level folder). Archives are read into memory.
    ///
    /// # Errors
    ///
    /// Fails when the path cannot be read, the archive is corrupt, or there is no `shaders/`.
    pub fn open(path: &Path) -> Result<Self, PackError> {
        let io = |source| PackError::Io {
            path: path.to_owned(),
            source,
        };
        if path.is_dir() {
            let shaders = path.join("shaders");
            if shaders.is_dir() {
                return Ok(Self {
                    storage: Storage::Directory(shaders),
                });
            }
            return Err(PackError::NoShadersDirectory(path.to_owned()));
        }
        let bytes = fs::read(path).map_err(io)?;
        Self::from_zip_bytes(&bytes).map_err(|error| match error {
            ZipFailure::Zip(message) => PackError::Zip {
                path: path.to_owned(),
                message,
            },
            ZipFailure::NoShaders => PackError::NoShadersDirectory(path.to_owned()),
        })
    }

    fn from_zip_bytes(bytes: &[u8]) -> Result<Self, ZipFailure> {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
            .map_err(|e| ZipFailure::Zip(e.to_string()))?;
        let names: Vec<String> = archive
            .file_names()
            .filter_map(|name| name.ok().map(std::borrow::Cow::into_owned))
            .collect();
        let prefix = names
            .iter()
            .filter_map(|name| {
                let name = name.replace('\\', "/");
                let index = name.split('/').position(|part| part == "shaders")?;
                let parts: Vec<&str> = name.split('/').take(index.saturating_add(1)).collect();
                Some(format!("{}/", parts.join("/")))
            })
            .min_by_key(|prefix| prefix.matches('/').count())
            .ok_or(ZipFailure::NoShaders)?;
        let mut files = BTreeMap::new();
        for index in 0..archive.len() {
            let mut entry = archive
                .by_index(index)
                .map_err(|e| ZipFailure::Zip(e.to_string()))?;
            if entry.is_dir() {
                continue;
            }
            let Ok(name) = entry.name().map(|n| n.replace('\\', "/")) else {
                continue;
            };
            let Some(relative) = name.strip_prefix(&prefix) else {
                continue;
            };
            let Some(relative) = normalize(relative) else {
                continue;
            };
            let mut data = Vec::new();
            entry
                .read_to_end(&mut data)
                .map_err(|e| ZipFailure::Zip(format!("{name}: {e}")))?;
            files.insert(relative, data);
        }
        Ok(Self {
            storage: Storage::Memory(files),
        })
    }

    /// Builds a pack from in-memory files, keyed by path relative to `shaders/`.
    #[must_use]
    pub fn from_memory<K: Into<String>, V: Into<Vec<u8>>>(
        files: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        Self {
            storage: Storage::Memory(
                files
                    .into_iter()
                    .filter_map(|(k, v)| Some((normalize(&k.into())?, v.into())))
                    .collect(),
            ),
        }
    }

    /// Reads a file's bytes.
    #[must_use]
    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        let path = normalize(path)?;
        match &self.storage {
            Storage::Directory(root) => fs::read(root.join(&path)).ok(),
            Storage::Memory(files) => files.get(&path).cloned(),
        }
    }

    /// Reads a file as text (lossy UTF-8, without a byte-order mark).
    #[must_use]
    pub fn read_text(&self, path: &str) -> Option<String> {
        let bytes = self.read(path)?;
        let text = String::from_utf8_lossy(&bytes);
        Some(text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned())
    }

    /// Whether a file exists.
    #[must_use]
    pub fn exists(&self, path: &str) -> bool {
        let Some(path) = normalize(path) else {
            return false;
        };
        match &self.storage {
            Storage::Directory(root) => root.join(path).is_file(),
            Storage::Memory(files) => files.contains_key(&path),
        }
    }

    /// Every file path, sorted.
    #[must_use]
    pub fn list(&self) -> Vec<String> {
        match &self.storage {
            Storage::Directory(root) => {
                let mut out = Vec::new();
                list_dir(root, "", 0, &mut out);
                out.sort();
                out
            }
            Storage::Memory(files) => files.keys().cloned().collect(),
        }
    }
}

impl SourceProvider for PackFiles {
    fn read_source(&self, path: &str) -> Option<String> {
        self.read_text(path)
    }
}

enum ZipFailure {
    Zip(String),
    NoShaders,
}

fn list_dir(dir: &Path, prefix: &str, depth: usize, out: &mut Vec<String>) {
    if depth > MAX_DIRECTORY_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let relative = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            list_dir(&entry.path(), &relative, depth.saturating_add(1), out);
        } else {
            out.push(relative);
        }
    }
}

/// Normalises a pack-relative path; `None` if it escapes the root.
fn normalize(path: &str) -> Option<String> {
    crate::diagnostics::resolve_path("", &format!("/{path}"))
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    #[test]
    fn zip_with_nested_shaders_folder() {
        let mut buffer = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut buffer);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            writer
                .start_file("Pack v1/shaders/final.fsh", options)
                .unwrap();
            writer.write_all(b"void main() {}").unwrap();
            writer.start_file("Pack v1/readme.txt", options).unwrap();
            writer.write_all(b"hi").unwrap();
            writer
                .start_file("Pack v1/shaders/../../evil", options)
                .unwrap();
            writer.write_all(b"x").unwrap();
            writer.finish().unwrap();
        }
        let files = PackFiles::from_zip_bytes(buffer.get_ref()).ok().unwrap();
        assert_eq!(files.list(), ["final.fsh"]);
        assert_eq!(
            files.read_text("final.fsh").as_deref(),
            Some("void main() {}")
        );
        assert!(!files.exists("../readme.txt"));
    }
}
