//! The vanilla asset provider: finding locally installed client jars and downloading them.
//!
//! Nothing here touches the network unless [`download_client_jar`] is called explicitly.

mod discover;
mod download;
mod open;
mod pack_format;

pub use discover::{DiscoveryEnv, InstalledVersion, Launcher, Os, discover_installs};
pub use download::{
    DownloadError, HttpClient, HttpError, ManifestVersion, UreqClient, VERSION_MANIFEST_URL,
    cached_client_jar, default_cache_dir, download_client_jar, fetch_version_list,
};
pub use open::{OpenClientError, open_client};
pub use pack_format::{
    ClientVersionInfo, client_pack_format, data_version_for_version, pack_format_for_data_version,
    pack_format_for_version,
};
