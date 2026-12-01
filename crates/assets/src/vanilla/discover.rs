use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Operating system conventions to search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    /// Linux and other XDG systems.
    Linux,
    /// macOS.
    MacOs,
    /// Windows.
    Windows,
}

/// The launcher a client jar was found in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Launcher {
    /// The official Minecraft launcher (`.minecraft`).
    Official,
    /// Prism Launcher.
    Prism,
    /// `MultiMC`.
    MultiMc,
    /// The Modrinth app.
    Modrinth,
    /// The `CurseForge` app.
    CurseForge,
}

/// A client jar found on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledVersion {
    /// Version id, e.g. `1.21.4`.
    pub version: String,
    /// Path of the client jar.
    pub path: PathBuf,
    /// Launcher that installed it.
    pub launcher: Launcher,
}

/// Where to look for launcher folders. Construct by hand (e.g. with a fake home) in tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveryEnv {
    /// Operating system conventions.
    pub os: Os,
    /// The user's home directory.
    pub home: PathBuf,
    /// Per-user application data directory: `~/.local/share` (Linux),
    /// `~/Library/Application Support` (macOS) or `%APPDATA%` (Windows).
    pub data_dir: PathBuf,
}

impl DiscoveryEnv {
    /// The environment of the current user, or `None` if no home directory is known.
    #[must_use]
    pub fn from_system() -> Option<Self> {
        let dirs = directories::BaseDirs::new()?;
        let os = if cfg!(target_os = "macos") {
            Os::MacOs
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Linux
        };
        Some(Self {
            os,
            home: dirs.home_dir().to_owned(),
            data_dir: dirs.data_dir().to_owned(),
        })
    }
}

#[derive(Clone, Copy)]
enum Layout {
    /// `versions/<v>/<v>.jar`
    Versions,
    /// `libraries/com/mojang/minecraft/<v>/minecraft-<v>-client.jar`
    Libraries,
}

fn search_roots(env: &DiscoveryEnv) -> Vec<(Launcher, Layout, PathBuf)> {
    let home = &env.home;
    let data = &env.data_dir;
    let mut roots = vec![
        (
            Launcher::Official,
            Layout::Versions,
            match env.os {
                Os::Linux => home.join(".minecraft"),
                Os::MacOs => data.join("minecraft"),
                Os::Windows => data.join(".minecraft"),
            },
        ),
        (
            Launcher::Prism,
            Layout::Libraries,
            data.join("PrismLauncher"),
        ),
        (
            Launcher::Modrinth,
            Layout::Versions,
            data.join("ModrinthApp").join("meta"),
        ),
        (
            Launcher::Modrinth,
            Layout::Versions,
            data.join("com.modrinth.theseus").join("meta"),
        ),
    ];
    match env.os {
        Os::Linux => {
            roots.push((
                Launcher::Prism,
                Layout::Libraries,
                home.join(".var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher"),
            ));
            roots.push((Launcher::MultiMc, Layout::Libraries, data.join("multimc")));
            roots.push((
                Launcher::MultiMc,
                Layout::Libraries,
                home.join(".local/share/multimc"),
            ));
        }
        Os::MacOs => {
            roots.push((
                Launcher::CurseForge,
                Layout::Versions,
                home.join("Documents/curseforge/minecraft/Install"),
            ));
        }
        Os::Windows => {
            roots.push((
                Launcher::CurseForge,
                Layout::Versions,
                home.join("curseforge").join("minecraft").join("Install"),
            ));
        }
    }
    roots
}

/// Finds client jars installed by known launchers. Missing folders are silently skipped.
#[must_use]
pub fn discover_installs(env: &DiscoveryEnv) -> Vec<InstalledVersion> {
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    for (launcher, layout, root) in search_roots(env) {
        for (version, path) in scan(layout, &root) {
            let key = path.canonicalize().unwrap_or_else(|_| path.clone());
            if seen.insert(key) {
                found.push(InstalledVersion {
                    version,
                    path,
                    launcher,
                });
            }
        }
    }
    found.sort_by(|a, b| {
        a.version
            .cmp(&b.version)
            .then(a.launcher.cmp(&b.launcher))
            .then(a.path.cmp(&b.path))
    });
    found
}

fn scan(layout: Layout, root: &Path) -> Vec<(String, PathBuf)> {
    let dir = match layout {
        Layout::Versions => root.join("versions"),
        Layout::Libraries => root.join("libraries/com/mojang/minecraft"),
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let Some(version) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let version_dir = entry.path();
        let jar = match layout {
            Layout::Versions => Some(version_dir.join(format!("{version}.jar"))),
            Layout::Libraries => {
                let preferred = version_dir.join(format!("minecraft-{version}-client.jar"));
                if preferred.is_file() {
                    Some(preferred)
                } else {
                    any_client_jar(&version_dir)
                }
            }
        };
        if let Some(jar) = jar.filter(|j| j.is_file()) {
            out.push((version, jar));
        }
    }
    out
}

fn any_client_jar(dir: &Path) -> Option<PathBuf> {
    let mut jars: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|e| e == "jar")
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.contains("client"))
        })
        .collect();
    jars.sort();
    jars.into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"jar").unwrap();
    }

    #[test]
    fn finds_jars_across_launchers_on_linux() {
        let dir = crate::test_util::scratch_dir();
        let home = dir.path().join("home");
        let data = home.join(".local/share");
        touch(&home.join(".minecraft/versions/1.20.1/1.20.1.jar"));
        // A version folder without a jar (e.g. a mod loader profile) is skipped.
        std::fs::create_dir_all(home.join(".minecraft/versions/fabric-loader/")).unwrap();
        touch(&data.join(
            "PrismLauncher/libraries/com/mojang/minecraft/1.21.4/minecraft-1.21.4-client.jar",
        ));
        touch(&data.join("ModrinthApp/meta/versions/1.19.2/1.19.2.jar"));
        let env = DiscoveryEnv {
            os: Os::Linux,
            home: home.clone(),
            data_dir: data,
        };

        let found = discover_installs(&env);
        let summary: Vec<_> = found
            .iter()
            .map(|v| (v.version.as_str(), v.launcher))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("1.19.2", Launcher::Modrinth),
                ("1.20.1", Launcher::Official),
                ("1.21.4", Launcher::Prism)
            ]
        );
        assert_eq!(
            found[1].path,
            home.join(".minecraft/versions/1.20.1/1.20.1.jar")
        );
    }

    #[test]
    fn uses_os_specific_official_folder() {
        let dir = crate::test_util::scratch_dir();
        let home = dir.path().join("home");
        let appdata = home.join("AppData/Roaming");
        touch(&appdata.join(".minecraft/versions/1.18/1.18.jar"));
        touch(&home.join("curseforge/minecraft/Install/versions/1.16.5/1.16.5.jar"));
        let windows = DiscoveryEnv {
            os: Os::Windows,
            home: home.clone(),
            data_dir: appdata,
        };
        let versions: Vec<_> = discover_installs(&windows)
            .into_iter()
            .map(|v| (v.version, v.launcher))
            .collect();
        assert_eq!(
            versions,
            vec![
                ("1.16.5".to_owned(), Launcher::CurseForge),
                ("1.18".to_owned(), Launcher::Official)
            ]
        );

        let mac = DiscoveryEnv {
            os: Os::MacOs,
            home: home.clone(),
            data_dir: home.join("Library/Application Support"),
        };
        assert_eq!(discover_installs(&mac), Vec::new());
    }
}
