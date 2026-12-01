use std::path::{Path, PathBuf};

use super::pack_format::{client_pack_format, pack_format_for_version};
use crate::pack::{PackKind, PackStack};
use crate::source::{SourceError, ZipSource};

/// Errors opening a client jar as a pack stack.
#[derive(Debug, thiserror::Error)]
pub enum OpenClientError {
    /// The jar could not be opened.
    #[error(transparent)]
    Source(#[from] SourceError),
    /// Neither `version.json` nor the file/folder name identify a known version.
    #[error("cannot determine the resource pack format of {0}")]
    UnknownPackFormat(PathBuf),
}

/// Version ids suggested by a jar path: `1.21.4.jar`, `minecraft-1.21.4-client.jar`, or the
/// parent folder name (`versions/1.21.4/client.jar`).
fn version_hints(jar: &Path) -> Vec<String> {
    let stem = jar.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    let trimmed = stem.strip_prefix("minecraft-").unwrap_or(stem);
    let trimmed = trimmed.strip_suffix("-client").unwrap_or(trimmed);
    let parent = jar
        .parent()
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    [stem, trimmed, parent]
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Opens a client jar and builds a [`PackStack`] for it, returning the stack and pack format.
///
/// The format comes from the jar's `version.json` (authoritative), falling back to the release
/// table using the version id implied by the file or parent folder name. Push resource packs
/// on top of the returned stack.
///
/// # Errors
/// Fails if the jar cannot be opened or its pack format cannot be determined.
pub fn open_client(jar: &Path) -> Result<(PackStack, u32), OpenClientError> {
    let source = ZipSource::open(jar)?;
    let format = client_pack_format(&source, None)
        .or_else(|| {
            version_hints(jar)
                .iter()
                .find_map(|v| pack_format_for_version(v))
        })
        .ok_or_else(|| OpenClientError::UnknownPackFormat(jar.to_owned()))?;
    let mut stack = PackStack::new(format);
    stack.push(Box::new(source), PackKind::Vanilla);
    Ok((stack, format))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    fn write_jar(path: &Path, files: &[(&str, &str)]) {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, body) in files {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(body.as_bytes()).unwrap();
        }
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, writer.finish().unwrap().into_inner()).unwrap();
    }

    #[test]
    fn pack_format_from_version_json_or_path() {
        let dir = crate::test_util::scratch_dir();
        let modern = dir.path().join("a/whatever.jar");
        write_jar(
            &modern,
            &[
                (
                    "version.json",
                    r#"{"id": "x", "pack_version": {"resource": 77}}"#,
                ),
                ("assets/minecraft/a.txt", "a"),
            ],
        );
        let (stack, format) = open_client(&modern).unwrap();
        assert_eq!((format, stack.pack_format()), (77, 77));
        assert!(stack.read("assets/minecraft/a.txt").is_some());

        let old = dir.path().join("versions/1.13.2/client.jar");
        write_jar(&old, &[("assets/minecraft/a.txt", "a")]);
        assert_eq!(open_client(&old).unwrap().1, 4);
        let prism = dir.path().join("libs/minecraft-1.20.1-client.jar");
        write_jar(&prism, &[]);
        assert_eq!(open_client(&prism).unwrap().1, 15);

        let unknown = dir.path().join("mystery/game.jar");
        write_jar(&unknown, &[]);
        assert!(matches!(
            open_client(&unknown),
            Err(OpenClientError::UnknownPackFormat(_))
        ));
    }
}
