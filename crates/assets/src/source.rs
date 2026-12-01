//! Raw file access for packs: client jars, zip resource packs, folders and in-memory sources.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufReader, Cursor, Read, Seek};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use zip::ZipArchive;

/// Read-only access to the files of one pack.
///
/// Paths are pack-relative and `/`-separated, e.g. `assets/minecraft/models/block/stone.json`.
pub trait AssetSource: Send + Sync {
    /// A human-readable name for diagnostics (file name of the pack).
    fn name(&self) -> &str;

    /// Reads a file, or `None` if it does not exist or cannot be read.
    fn read_file(&self, path: &str) -> Option<Vec<u8>>;

    /// Lists all files whose path starts with `prefix`.
    fn list(&self, prefix: &str) -> Vec<String>;

    /// Whether a file exists.
    fn contains(&self, path: &str) -> bool {
        self.read_file(path).is_some()
    }
}

/// Errors opening a pack source.
#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    /// The file or folder could not be accessed.
    #[error("cannot open {path}: {source}")]
    Io {
        /// Path of the pack.
        path: PathBuf,
        /// Underlying error.
        source: io::Error,
    },
    /// The file is not a valid zip archive.
    #[error("{path} is not a valid zip archive: {source}")]
    Zip {
        /// Path of the pack.
        path: PathBuf,
        /// Underlying error.
        source: zip::result::ZipError,
    },
}

trait ReadSeek: Read + Seek + Send {}
impl<T: Read + Seek + Send> ReadSeek for T {}

/// A zip archive: a client `.jar` or a zipped resource pack.
pub struct ZipSource {
    name: String,
    archive: Mutex<ZipArchive<Box<dyn ReadSeek>>>,
    files: Vec<String>,
}

impl ZipSource {
    /// Opens a zip or jar file on disk.
    ///
    /// # Errors
    /// Returns an error if the file cannot be opened or is not a zip archive.
    pub fn open(path: &Path) -> Result<Self, SourceError> {
        let file = File::open(path).map_err(|source| SourceError::Io {
            path: path.to_owned(),
            source,
        })?;
        Self::from_reader(display_name(path), Box::new(BufReader::new(file))).map_err(|source| {
            SourceError::Zip {
                path: path.to_owned(),
                source,
            }
        })
    }

    /// Opens a zip archive held in memory.
    ///
    /// # Errors
    /// Returns an error if the bytes are not a zip archive.
    pub fn from_bytes(name: &str, bytes: Vec<u8>) -> Result<Self, zip::result::ZipError> {
        Self::from_reader(name.to_owned(), Box::new(Cursor::new(bytes)))
    }

    fn from_reader(name: String, reader: Box<dyn ReadSeek>) -> Result<Self, zip::result::ZipError> {
        let archive = ZipArchive::new(reader)?;
        let mut files: Vec<String> = archive
            .file_names()
            .filter_map(Result::ok)
            .filter(|n| !n.ends_with('/'))
            .map(std::borrow::Cow::into_owned)
            .collect();
        files.sort();
        Ok(Self {
            name,
            archive: Mutex::new(archive),
            files,
        })
    }
}

impl AssetSource for ZipSource {
    fn name(&self) -> &str {
        &self.name
    }

    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        // Misses must not reach `by_name`, which falls back to a linear scan of the archive.
        if !self.contains(path) {
            return None;
        }
        let mut archive = self.archive.lock().unwrap_or_else(PoisonError::into_inner);
        let mut entry = archive.by_name(path).ok()?;
        if entry.is_dir() {
            return None;
        }
        let mut bytes = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0).min(1 << 26));
        entry.read_to_end(&mut bytes).ok()?;
        drop(entry);
        drop(archive);
        Some(bytes)
    }

    fn list(&self, prefix: &str) -> Vec<String> {
        self.files
            .iter()
            .filter(|f| f.starts_with(prefix))
            .cloned()
            .collect()
    }

    fn contains(&self, path: &str) -> bool {
        self.files
            .binary_search_by(|f| f.as_str().cmp(path))
            .is_ok()
    }
}

/// An unpacked resource pack folder.
pub struct FolderSource {
    name: String,
    root: PathBuf,
}

impl FolderSource {
    /// Uses `root` (the folder containing `pack.mcmeta`) as a pack.
    ///
    /// # Errors
    /// Returns an error if `root` is not an accessible directory.
    pub fn open(root: &Path) -> Result<Self, SourceError> {
        let meta = std::fs::metadata(root).map_err(|source| SourceError::Io {
            path: root.to_owned(),
            source,
        })?;
        if !meta.is_dir() {
            return Err(SourceError::Io {
                path: root.to_owned(),
                source: io::Error::new(io::ErrorKind::NotADirectory, "not a directory"),
            });
        }
        Ok(Self {
            name: display_name(root),
            root: root.to_owned(),
        })
    }

    fn resolve(&self, path: &str) -> Option<PathBuf> {
        let rel = Path::new(path);
        if rel.components().all(|c| matches!(c, Component::Normal(_))) {
            Some(self.root.join(rel))
        } else {
            None
        }
    }
}

impl AssetSource for FolderSource {
    fn name(&self) -> &str {
        &self.name
    }

    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(self.resolve(path)?).ok()
    }

    fn list(&self, prefix: &str) -> Vec<String> {
        let mut out = Vec::new();
        // Start from the deepest directory named by the prefix to avoid walking the whole pack.
        let dir_part = prefix
            .rfind('/')
            .and_then(|i| prefix.get(..i))
            .unwrap_or("");
        let start = if dir_part.is_empty() {
            Some(self.root.clone())
        } else {
            self.resolve(dir_part)
        };
        if let Some(start) = start {
            walk(&start, dir_part, &mut out);
        }
        out.retain(|p| p.starts_with(prefix));
        out.sort();
        out
    }

    fn contains(&self, path: &str) -> bool {
        self.resolve(path).is_some_and(|p| p.is_file())
    }
}

fn walk(dir: &Path, rel: &str, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let child = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        match entry.file_type() {
            Ok(t) if t.is_dir() => walk(&entry.path(), &child, out),
            Ok(t) if t.is_file() => out.push(child),
            _ => {}
        }
    }
}

/// A pack held entirely in memory; useful for tests and generated content.
#[derive(Debug, Default, Clone)]
pub struct MemorySource {
    name: String,
    files: BTreeMap<String, Vec<u8>>,
}

impl MemorySource {
    /// Creates an empty source.
    #[must_use]
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            files: BTreeMap::new(),
        }
    }

    /// Adds or replaces a file.
    pub fn insert(&mut self, path: &str, bytes: impl Into<Vec<u8>>) {
        self.files.insert(path.to_owned(), bytes.into());
    }

    /// Builder form of [`Self::insert`].
    #[must_use]
    pub fn with(mut self, path: &str, bytes: impl Into<Vec<u8>>) -> Self {
        self.insert(path, bytes);
        self
    }
}

impl AssetSource for MemorySource {
    fn name(&self) -> &str {
        &self.name
    }

    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        self.files.get(path).cloned()
    }

    fn list(&self, prefix: &str) -> Vec<String> {
        self.files
            .range(prefix.to_owned()..)
            .take_while(|(k, _)| k.starts_with(prefix))
            .map(|(k, _)| k.clone())
            .collect()
    }

    fn contains(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }
}

fn display_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn zip_source_reads_and_lists() {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default();
        writer.start_file("assets/minecraft/a.json", opts).unwrap();
        writer.write_all(b"{}").unwrap();
        writer.add_directory("assets/minecraft/dir/", opts).unwrap();
        let bytes = writer.finish().unwrap().into_inner();

        let src = ZipSource::from_bytes("t.zip", bytes).unwrap();
        assert_eq!(src.read_file("assets/minecraft/a.json").unwrap(), b"{}");
        assert!(src.read_file("missing").is_none());
        assert_eq!(
            src.list("assets/"),
            vec!["assets/minecraft/a.json".to_owned()]
        );
        assert!(ZipSource::from_bytes("bad.zip", b"not a zip".to_vec()).is_err());
    }
    #[test]
    fn folder_source_rejects_escaping_paths() {
        let dir = crate::test_util::scratch_dir();
        std::fs::create_dir_all(dir.path().join("pack/assets/minecraft")).unwrap();
        std::fs::write(dir.path().join("pack/assets/minecraft/x.txt"), b"x").unwrap();
        std::fs::write(dir.path().join("secret"), b"s").unwrap();
        let src = FolderSource::open(&dir.path().join("pack")).unwrap();
        assert_eq!(src.read_file("assets/minecraft/x.txt").unwrap(), b"x");
        assert!(src.read_file("../secret").is_none());
        assert_eq!(
            src.list("assets/minecraft/"),
            vec!["assets/minecraft/x.txt".to_owned()]
        );
    }
}
