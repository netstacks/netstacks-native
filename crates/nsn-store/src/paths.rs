//! Operating-system data-directory resolution.

use std::path::{Path, PathBuf};

use crate::error::{Result, StoreError, io};

/// An operating system supported by the native application.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    /// Linux and other XDG-based desktop environments.
    Linux,
    /// macOS.
    MacOs,
    /// Windows.
    Windows,
}

/// Environment values used to locate application data.
///
/// Supplying this value makes path resolution testable without changing global
/// process environment variables. Empty values are treated as absent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DataDirEnv {
    /// Linux's `XDG_DATA_HOME` override. Relative values are ignored per the XDG specification.
    pub xdg_data_home: Option<PathBuf>,
    /// The user's home directory.
    pub home: Option<PathBuf>,
    /// Windows's local application-data directory.
    pub local_app_data: Option<PathBuf>,
}

impl DataDirEnv {
    /// Read path inputs from the current process without modifying them.
    #[must_use]
    pub fn current() -> Self {
        fn non_empty(name: &str) -> Option<PathBuf> {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        }

        Self {
            xdg_data_home: non_empty("XDG_DATA_HOME"),
            home: non_empty("HOME"),
            local_app_data: non_empty("LOCALAPPDATA"),
        }
    }
}

/// The single per-user directory containing all native application state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataDir {
    root: PathBuf,
}

impl DataDir {
    /// Resolve the directory for the operating system this binary targets.
    ///
    /// # Errors
    /// Returns an error when the platform's required environment values are absent.
    pub fn current() -> Result<Self> {
        let platform = if cfg!(target_os = "macos") {
            Platform::MacOs
        } else if cfg!(target_os = "windows") {
            Platform::Windows
        } else {
            Platform::Linux
        };
        Self::for_platform(platform, &DataDirEnv::current())
    }

    /// Resolve the directory for a selected platform and explicit environment.
    ///
    /// # Errors
    /// Returns an error when the selected platform's required values are absent.
    pub fn for_platform(platform: Platform, environment: &DataDirEnv) -> Result<Self> {
        fn present(value: Option<&PathBuf>) -> Option<&PathBuf> {
            value.filter(|path| !path.as_os_str().is_empty())
        }

        let root = match platform {
            Platform::Linux => present(environment.xdg_data_home.as_ref())
                .filter(|base| base.is_absolute())
                .map(|base| base.join("netstacks-native"))
                .or_else(|| {
                    present(environment.home.as_ref())
                        .map(|home| home.join(".local/share/netstacks-native"))
                })
                .ok_or(StoreError::MissingEnvironment {
                    variable: "XDG_DATA_HOME or HOME",
                })?,
            Platform::MacOs => present(environment.home.as_ref())
                .map(|home| home.join("Library/Application Support/NetStacks Native"))
                .ok_or(StoreError::MissingEnvironment { variable: "HOME" })?,
            Platform::Windows => present(environment.local_app_data.as_ref())
                .map(|base| base.join("NetStacks Native"))
                .ok_or(StoreError::MissingEnvironment {
                    variable: "LOCALAPPDATA",
                })?,
        };
        Ok(Self { root })
    }

    /// Construct a directory at an explicit path, primarily for embedding and tests.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The root application-data directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The SQLite database path.
    #[must_use]
    pub fn database_path(&self) -> PathBuf {
        self.root.join("store.db")
    }

    /// The directory containing asciicast recording files.
    #[must_use]
    pub fn recordings_dir(&self) -> PathBuf {
        self.root.join("recordings")
    }

    /// The directory containing rotating application logs.
    #[must_use]
    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }

    /// The directory holding local copies of remote files being edited with the
    /// system's app, one folder per file browser (`docs/11` M2-T10).
    #[must_use]
    pub fn sftp_edit_dir(&self) -> PathBuf {
        self.root.join("sftp-edit")
    }

    /// The directory containing per-controller-profile public certificates.
    #[must_use]
    pub fn profiles_dir(&self) -> PathBuf {
        self.root.join("profiles")
    }

    /// The directory for one controller profile's public transport-trust files.
    #[must_use]
    pub fn profile_dir(&self, profile_id: &str) -> PathBuf {
        self.profiles_dir().join(profile_id)
    }

    /// The pinned public certificate for one controller profile.
    #[must_use]
    pub fn profile_certificate_path(&self, profile_id: &str) -> PathBuf {
        self.profile_dir(profile_id).join("cert.pem")
    }

    /// Create the root and its standard child directories.
    ///
    /// # Errors
    /// Returns an error if a directory cannot be created or permission-restricted.
    pub fn create_all(&self) -> Result<()> {
        for path in [
            self.root(),
            &self.recordings_dir(),
            &self.logs_dir(),
            &self.profiles_dir(),
            &self.sftp_edit_dir(),
        ] {
            std::fs::create_dir_all(path).map_err(|error| io(path, error))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
                    .map_err(|error| io(path, error))?;
            }
        }
        Ok(())
    }

    /// Create the directory layout and open its migrated database.
    ///
    /// # Errors
    /// Returns a filesystem, SQLite, or migration error.
    pub fn open_store(&self) -> Result<crate::Store> {
        self.create_all()?;
        // An import or a factory reset staged by the last run takes effect
        // here, before anything opens the database (`docs/03` §2.5).
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
            .unwrap_or(0);
        crate::swap_in_staged(&self.database_path(), now)?;
        crate::Store::open(self.database_path())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_honours_absolute_xdg_and_ignores_relative_or_empty_values() {
        let absolute = if cfg!(windows) { "C:/xdg" } else { "/xdg" };
        let xdg = DataDirEnv {
            xdg_data_home: Some(absolute.into()),
            home: Some("/home/alice".into()),
            local_app_data: None,
        };
        assert_eq!(
            DataDir::for_platform(Platform::Linux, &xdg).unwrap().root(),
            Path::new(absolute).join("netstacks-native")
        );

        for ignored in [PathBuf::from("relative/xdg"), PathBuf::new()] {
            let fallback = DataDirEnv {
                xdg_data_home: Some(ignored),
                ..xdg.clone()
            };
            assert_eq!(
                DataDir::for_platform(Platform::Linux, &fallback)
                    .unwrap()
                    .root(),
                Path::new("/home/alice/.local/share/netstacks-native")
            );
        }
    }

    #[test]
    fn macos_and_windows_use_their_platform_locations() {
        let environment = DataDirEnv {
            xdg_data_home: None,
            home: Some("/Users/alice".into()),
            local_app_data: Some("C:/Users/alice/AppData/Local".into()),
        };
        assert_eq!(
            DataDir::for_platform(Platform::MacOs, &environment)
                .unwrap()
                .root(),
            Path::new("/Users/alice/Library/Application Support/NetStacks Native")
        );
        assert_eq!(
            DataDir::for_platform(Platform::Windows, &environment)
                .unwrap()
                .root(),
            Path::new("C:/Users/alice/AppData/Local/NetStacks Native")
        );
    }

    #[test]
    fn missing_required_environment_is_an_error() {
        let empty = DataDirEnv::default();
        for platform in [Platform::Linux, Platform::MacOs, Platform::Windows] {
            assert!(matches!(
                DataDir::for_platform(platform, &empty),
                Err(StoreError::MissingEnvironment { .. })
            ));
        }
    }

    #[test]
    fn child_layout_matches_the_architecture() {
        let directory = DataDir::new("/data");
        assert_eq!(directory.database_path(), Path::new("/data/store.db"));
        assert_eq!(directory.recordings_dir(), Path::new("/data/recordings"));
        assert_eq!(directory.logs_dir(), Path::new("/data/logs"));
        assert_eq!(directory.sftp_edit_dir(), Path::new("/data/sftp-edit"));
        assert_eq!(directory.profiles_dir(), Path::new("/data/profiles"));
        assert_eq!(
            directory.profile_dir("work"),
            Path::new("/data/profiles/work")
        );
        assert_eq!(
            directory.profile_certificate_path("work"),
            Path::new("/data/profiles/work/cert.pem")
        );
    }
}
