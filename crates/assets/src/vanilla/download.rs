use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use sha1::{Digest, Sha1};

/// Mojang's version manifest.
pub const VERSION_MANIFEST_URL: &str =
    "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

/// Upper bound for JSON documents, guarding against runaway responses.
const MAX_JSON_BYTES: u64 = 64 * 1024 * 1024;

/// A failed HTTP request.
#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    /// The server answered with a non-success status code.
    #[error("HTTP status {0}")]
    Status(u16),
    /// Connection, TLS or protocol failure.
    #[error("{0}")]
    Transport(String),
}

/// Minimal HTTP GET abstraction so downloads can be tested offline.
pub trait HttpClient: Send + Sync {
    /// Starts a GET request and returns the response body as a stream.
    ///
    /// # Errors
    /// Returns an error for transport failures or non-2xx statuses.
    fn get(&self, url: &str) -> Result<Box<dyn Read + Send>, HttpError>;
}

/// The real HTTP client (ureq with rustls).
pub struct UreqClient {
    agent: ureq::Agent,
}

impl UreqClient {
    /// Creates a client with ureq's default configuration.
    #[must_use]
    pub fn new() -> Self {
        Self {
            agent: ureq::Agent::new_with_defaults(),
        }
    }
}

impl Default for UreqClient {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpClient for UreqClient {
    fn get(&self, url: &str) -> Result<Box<dyn Read + Send>, HttpError> {
        match self.agent.get(url).call() {
            Ok(response) => Ok(Box::new(
                response
                    .into_body()
                    .into_with_config()
                    .limit(u64::MAX)
                    .reader(),
            )),
            Err(ureq::Error::StatusCode(code)) => Err(HttpError::Status(code)),
            Err(e) => Err(HttpError::Transport(e.to_string())),
        }
    }
}

/// Errors while downloading a client jar.
#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    /// A request failed.
    #[error("request to {url} failed: {source}")]
    Http {
        /// Requested URL.
        url: String,
        /// Underlying error.
        source: HttpError,
    },
    /// Reading the response or writing the cache failed.
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    /// A JSON document could not be parsed.
    #[error("invalid JSON from {url}: {message}")]
    InvalidJson {
        /// URL of the document.
        url: String,
        /// Parser message.
        message: String,
    },
    /// The manifest does not list the version.
    #[error("unknown Minecraft version {0}")]
    UnknownVersion(String),
    /// The version id contains characters unsafe for a file name.
    #[error("invalid version id {0:?}")]
    InvalidVersionId(String),
    /// The version JSON has no client download.
    #[error("version {0} has no client download")]
    MissingClientDownload(String),
    /// The downloaded data has the wrong size.
    #[error("size mismatch: expected {expected} bytes, got {actual}")]
    SizeMismatch {
        /// Size from the version JSON.
        expected: u64,
        /// Bytes received (capped at `expected + 1`).
        actual: u64,
    },
    /// The downloaded data has the wrong SHA-1.
    #[error("SHA-1 mismatch: expected {expected}, got {actual}")]
    Sha1Mismatch {
        /// Hash from Mojang's metadata.
        expected: String,
        /// Hash of the received data.
        actual: String,
    },
    /// No per-user cache directory could be determined.
    #[error("no cache directory available")]
    NoCacheDir,
}

/// A version listed in Mojang's manifest.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ManifestVersion {
    /// Version id, e.g. `1.21.4`.
    pub id: String,
    /// `release`, `snapshot`, `old_beta`, ...
    #[serde(rename = "type")]
    pub kind: String,
    /// URL of the version JSON.
    pub url: String,
    /// SHA-1 of the version JSON (manifest v2 only).
    #[serde(default)]
    pub sha1: Option<String>,
}

#[derive(Deserialize)]
struct Manifest {
    versions: Vec<ManifestVersion>,
}

#[derive(Deserialize)]
struct VersionJson {
    downloads: Option<Downloads>,
}

#[derive(Deserialize)]
struct Downloads {
    client: Option<DownloadInfo>,
}

#[derive(Deserialize)]
struct DownloadInfo {
    url: String,
    sha1: String,
    size: u64,
}

/// The default cache root, e.g. `~/.cache/lite-edit` on Linux.
#[must_use]
pub fn default_cache_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "lite-edit").map(|d| d.cache_dir().to_owned())
}

fn jar_path(cache_dir: &Path, version: &str) -> Result<PathBuf, DownloadError> {
    let safe = !version.is_empty()
        && version != "."
        && version != ".."
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+' | b' '));
    if safe {
        Ok(cache_dir.join("versions").join(version).join("client.jar"))
    } else {
        Err(DownloadError::InvalidVersionId(version.to_owned()))
    }
}

/// The cached client jar for `version`, if one was downloaded before. Never touches the network.
#[must_use]
pub fn cached_client_jar(cache_dir: &Path, version: &str) -> Option<PathBuf> {
    jar_path(cache_dir, version).ok().filter(|p| p.is_file())
}

fn fetch_json<T: for<'de> Deserialize<'de>>(
    http: &dyn HttpClient,
    url: &str,
    sha1: Option<&str>,
) -> Result<T, DownloadError> {
    let reader = http.get(url).map_err(|source| DownloadError::Http {
        url: url.to_owned(),
        source,
    })?;
    let mut bytes = Vec::new();
    reader.take(MAX_JSON_BYTES).read_to_end(&mut bytes)?;
    if let Some(expected) = sha1 {
        let actual = hex(&Sha1::digest(&bytes));
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(DownloadError::Sha1Mismatch {
                expected: expected.to_owned(),
                actual,
            });
        }
    }
    serde_json::from_slice(&bytes).map_err(|e| DownloadError::InvalidJson {
        url: url.to_owned(),
        message: e.to_string(),
    })
}

/// Fetches the list of all versions from Mojang's manifest (network access).
///
/// # Errors
/// Returns an error if the request fails or the manifest is malformed.
pub fn fetch_version_list(http: &dyn HttpClient) -> Result<Vec<ManifestVersion>, DownloadError> {
    fetch_json::<Manifest>(http, VERSION_MANIFEST_URL, None).map(|m| m.versions)
}

/// Downloads the client jar for `version` into `<cache_dir>/versions/<version>/client.jar`.
///
/// The jar's size and SHA-1 are verified against Mojang's metadata. Data is streamed into a
/// temporary file in the same directory and atomically renamed into place, so a partial or
/// corrupt download never appears at the final path. An existing, valid cached jar is reused.
/// Only call this in response to an explicit user request: it accesses the network.
///
/// # Errors
/// Returns an error on network failure, malformed metadata, or verification failure.
pub fn download_client_jar(
    http: &dyn HttpClient,
    version: &str,
    cache_dir: &Path,
) -> Result<PathBuf, DownloadError> {
    let target = jar_path(cache_dir, version)?;
    let manifest: Manifest = fetch_json(http, VERSION_MANIFEST_URL, None)?;
    let entry = manifest
        .versions
        .into_iter()
        .find(|v| v.id == version)
        .ok_or_else(|| DownloadError::UnknownVersion(version.to_owned()))?;
    let version_json: VersionJson = fetch_json(http, &entry.url, entry.sha1.as_deref())?;
    let client = version_json
        .downloads
        .and_then(|d| d.client)
        .ok_or_else(|| DownloadError::MissingClientDownload(version.to_owned()))?;

    if target.is_file() && verify_file(&target, &client).is_ok() {
        return Ok(target);
    }
    let dir = target.parent().ok_or(DownloadError::NoCacheDir)?;
    std::fs::create_dir_all(dir)?;
    let mut temp = tempfile::Builder::new()
        .prefix(".client.jar.")
        .suffix(".part")
        .tempfile_in(dir)?;
    let body = http
        .get(&client.url)
        .map_err(|source| DownloadError::Http {
            url: client.url.clone(),
            source,
        })?;
    copy_verified(body, temp.as_file_mut(), &client)?;
    temp.as_file().sync_all()?;
    temp.persist(&target)
        .map_err(|e| DownloadError::Io(e.error))?;
    Ok(target)
}

fn verify_file(path: &Path, info: &DownloadInfo) -> Result<(), DownloadError> {
    copy_verified(std::fs::File::open(path)?, &mut io::sink(), info)
}

/// Copies at most `size + 1` bytes, hashing them, and checks size and SHA-1.
fn copy_verified(
    body: impl Read,
    out: &mut impl Write,
    info: &DownloadInfo,
) -> Result<(), DownloadError> {
    let mut limited = body.take(info.size.saturating_add(1));
    let mut hasher = Sha1::new();
    let mut buf = vec![0_u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = match limited.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        let chunk = buf.get(..n).unwrap_or_default();
        hasher.update(chunk);
        out.write_all(chunk)?;
        total = total.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
    }
    if total != info.size {
        return Err(DownloadError::SizeMismatch {
            expected: info.size,
            actual: total,
        });
    }
    let actual = hex(&hasher.finalize());
    if !actual.eq_ignore_ascii_case(&info.sha1) {
        return Err(DownloadError::Sha1Mismatch {
            expected: info.sha1.clone(),
            actual,
        });
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(40), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct FakeHttp {
        responses: HashMap<String, Vec<u8>>,
        requests: Mutex<Vec<String>>,
    }

    impl HttpClient for FakeHttp {
        fn get(&self, url: &str) -> Result<Box<dyn Read + Send>, HttpError> {
            self.requests.lock().unwrap().push(url.to_owned());
            let body = self.responses.get(url).ok_or(HttpError::Status(404))?;
            Ok(Box::new(io::Cursor::new(body.clone())))
        }
    }

    const JAR: &[u8] = b"PK fake client jar bytes";

    fn fake(jar_sha1: &str, jar_size: usize) -> FakeHttp {
        let version_json = format!(
            r#"{{"downloads": {{"client": {{"url": "https://example/client.jar", "sha1": "{jar_sha1}", "size": {jar_size}}}}}}}"#
        );
        let manifest = format!(
            r#"{{"latest": {{}}, "versions": [{{"id": "1.21", "type": "release", "url": "https://example/1.21.json", "sha1": "{}"}}]}}"#,
            hex(&Sha1::digest(version_json.as_bytes()))
        );
        let mut http = FakeHttp::default();
        http.responses
            .insert(VERSION_MANIFEST_URL.to_owned(), manifest.into_bytes());
        http.responses.insert(
            "https://example/1.21.json".to_owned(),
            version_json.into_bytes(),
        );
        http.responses
            .insert("https://example/client.jar".to_owned(), JAR.to_vec());
        http
    }

    fn files_in(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir).map_or_else(
            |_| Vec::new(),
            |r| {
                r.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            },
        )
    }

    #[test]
    fn downloads_verifies_and_reuses_cache() {
        let dir = crate::test_util::scratch_dir();
        let http = fake(&hex(&Sha1::digest(JAR)), JAR.len());
        let path = download_client_jar(&http, "1.21", dir.path()).unwrap();
        assert_eq!(path, dir.path().join("versions/1.21/client.jar"));
        assert_eq!(std::fs::read(&path).unwrap(), JAR);
        assert_eq!(cached_client_jar(dir.path(), "1.21"), Some(path.clone()));
        assert_eq!(
            files_in(path.parent().unwrap()),
            vec!["client.jar".to_owned()]
        );

        http.requests.lock().unwrap().clear();
        download_client_jar(&http, "1.21", dir.path()).unwrap();
        assert!(
            !http
                .requests
                .lock()
                .unwrap()
                .iter()
                .any(|u| u.ends_with("client.jar")),
            "valid cache reused"
        );
    }

    #[test]
    fn bad_sha1_is_rejected_without_leaving_files() {
        let dir = crate::test_util::scratch_dir();
        let http = fake("0000000000000000000000000000000000000000", JAR.len());
        let err = download_client_jar(&http, "1.21", dir.path()).unwrap_err();
        assert!(matches!(err, DownloadError::Sha1Mismatch { .. }), "{err}");
        assert_eq!(
            files_in(&dir.path().join("versions/1.21")),
            Vec::<String>::new()
        );
        assert!(cached_client_jar(dir.path(), "1.21").is_none());
    }

    #[test]
    fn wrong_size_and_bad_inputs_are_rejected() {
        let dir = crate::test_util::scratch_dir();
        let http = fake(&hex(&Sha1::digest(JAR)), JAR.len() - 1);
        assert!(matches!(
            download_client_jar(&http, "1.21", dir.path()),
            Err(DownloadError::SizeMismatch { .. })
        ));
        assert_eq!(
            files_in(&dir.path().join("versions/1.21")),
            Vec::<String>::new()
        );
        assert!(matches!(
            download_client_jar(&http, "9.99", dir.path()),
            Err(DownloadError::UnknownVersion(_))
        ));
        assert!(matches!(
            download_client_jar(&http, "../x", dir.path()),
            Err(DownloadError::InvalidVersionId(_))
        ));
    }
}
