//! Reading the files the parsers work on. This is the only code here that
//! touches the disk, and it only reads.

use std::fs;
use std::path::{Path, PathBuf};

use crate::known_hosts::{KnownHosts, parse_known_hosts};
use crate::model::{ImportError, Preview};
use crate::openssh::parse_ssh_config;
use crate::putty::{parse_putty_files, parse_putty_reg};
use crate::securecrt::parse_securecrt;

/// The largest file read, in bytes.
const MAX_BYTES: u64 = 16 * 1024 * 1024;

/// The tool whose sessions are imported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A `SecureCRT` XML export.
    SecureCrt,
    /// `PuTTY` session files or a `.reg` export.
    Putty,
    /// An OpenSSH client configuration.
    OpenSsh,
}

impl Source {
    /// The tool's name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::SecureCrt => "SecureCRT",
            Self::Putty => "PuTTY",
            Self::OpenSsh => "OpenSSH Config",
        }
    }
}

/// Where the tool keeps what is imported, when that is a file or folder of a
/// known place: `~/.putty/sessions`, `~/.ssh/config`.
#[must_use]
pub fn default_path(source: Source) -> Option<PathBuf> {
    let home = std::env::home_dir()?;
    match source {
        Source::SecureCrt => None,
        Source::Putty => Some(home.join(".putty").join("sessions")),
        Source::OpenSsh => Some(home.join(".ssh").join("config")),
    }
}

/// Read what `source` keeps at `path`: a file, or for `PuTTY` a folder of
/// session files, or for `SecureCRT` a folder of XML exports.
///
/// # Errors
///
/// The path cannot be read, or is not what `source` writes.
pub fn load(source: Source, path: &Path) -> Result<Preview, ImportError> {
    match source {
        Source::SecureCrt => secure_crt(path),
        Source::Putty => putty(path),
        Source::OpenSsh => open_ssh(path),
    }
}

/// Read a `known_hosts` file.
///
/// # Errors
///
/// The file cannot be read.
pub fn read_known_hosts(path: &Path) -> Result<KnownHosts, ImportError> {
    let text = read_text(path)?;
    Ok(parse_known_hosts(&text))
}

fn read_bytes(path: &Path) -> Result<Vec<u8>, ImportError> {
    let failed = |error: std::io::Error| {
        ImportError(format!(
            "Could not read {}: {}",
            path.display(),
            error.kind()
        ))
    };
    if fs::metadata(path).map_err(failed)?.len() > MAX_BYTES {
        return Err(ImportError(format!(
            "{} was not read: it is over 16 MB",
            path.display()
        )));
    }
    fs::read(path).map_err(failed)
}

fn read_text(path: &Path) -> Result<String, ImportError> {
    String::from_utf8(read_bytes(path)?)
        .map_err(|_| ImportError(format!("{} is not text", path.display())))
}

/// The files directly in `dir`, by name.
fn files_in(dir: &Path) -> Result<Vec<PathBuf>, ImportError> {
    let entries = fs::read_dir(dir).map_err(|error| {
        ImportError(format!(
            "Could not read {}: {}",
            dir.display(),
            error.kind()
        ))
    })?;
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    Ok(files)
}

fn secure_crt(path: &Path) -> Result<Preview, ImportError> {
    if !path.is_dir() {
        return parse_securecrt(&read_text(path)?);
    }
    let mut merged = Preview::default();
    let mut found = false;
    for file in files_in(path)?
        .into_iter()
        .filter(|file| has_extension(file, "xml"))
    {
        match parse_securecrt(&read_text(&file)?) {
            Ok(preview) => {
                found = true;
                merged.sessions.extend(preview.sessions);
                merged.warnings.extend(preview.warnings);
            }
            Err(error) => merged
                .warnings
                .push(format!("{} was skipped: {error}", file.display())),
        }
    }
    if found {
        Ok(merged)
    } else {
        Err(ImportError(format!(
            "{} holds no SecureCRT XML export",
            path.display()
        )))
    }
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|found| found.eq_ignore_ascii_case(extension))
}

fn putty(path: &Path) -> Result<Preview, ImportError> {
    if path.is_dir() {
        let mut files = Vec::new();
        for file in files_in(path)? {
            let Some(name) = file.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            files.push((name.to_owned(), read_text(&file)?));
        }
        return Ok(parse_putty_files(&files));
    }
    let bytes = read_bytes(path)?;
    if has_extension(path, "reg") || bytes.starts_with(&[0xFF, 0xFE]) {
        return parse_putty_reg(&bytes);
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_owned();
    let text = String::from_utf8(bytes)
        .map_err(|_| ImportError(format!("{} is not text", path.display())))?;
    Ok(parse_putty_files(&[(name, text)]))
}

fn open_ssh(path: &Path) -> Result<Preview, ImportError> {
    let file = if path.is_dir() {
        path.join("config")
    } else {
        path.to_path_buf()
    };
    let text = read_text(&file)?;
    // Relative Include paths are `~/.ssh`'s, as OpenSSH reads them.
    let base = std::env::home_dir()
        .map(|home| home.join(".ssh"))
        .or_else(|| file.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let mut include = |pattern: &str| include_texts(pattern, &base);
    Ok(parse_ssh_config(&text, &mut include))
}

/// The text of each file `pattern` names. Only the last part of the path may
/// have wildcards.
fn include_texts(pattern: &str, base: &Path) -> Vec<String> {
    let expanded = match pattern.strip_prefix("~/") {
        Some(rest) => std::env::home_dir().unwrap_or_default().join(rest),
        None => PathBuf::from(pattern),
    };
    let full = if expanded.is_absolute() {
        expanded
    } else {
        base.join(expanded)
    };
    let (Some(dir), Some(name)) = (
        full.parent(),
        full.file_name().and_then(|name| name.to_str()),
    ) else {
        return Vec::new();
    };
    let candidates = if name.contains(['*', '?']) {
        files_in(dir)
            .unwrap_or_default()
            .into_iter()
            .filter(|file| {
                file.file_name()
                    .and_then(|found| found.to_str())
                    .is_some_and(|found| wildcard(name, found))
            })
            .collect()
    } else {
        vec![full.clone()]
    };
    candidates
        .iter()
        .filter_map(|file| read_text(file).ok())
        .collect()
}

/// Whether `text` matches `pattern`, where `*` is any run and `?` any one character.
fn wildcard(pattern: &str, text: &str) -> bool {
    fn matches(pattern: &[char], text: &[char]) -> bool {
        match pattern.split_first() {
            None => text.is_empty(),
            Some(('*', rest)) => (0..=text.len()).any(|skip| matches(rest, &text[skip..])),
            Some((first, rest)) => text.split_first().is_some_and(|(head, tail)| {
                (*first == '?' || first == head) && matches(rest, tail)
            }),
        }
    }
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    matches(&pattern, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards_match_as_the_shell_does() {
        assert!(wildcard("*.conf", "a.conf"));
        assert!(wildcard("h?st", "host"));
        assert!(!wildcard("*.conf", "a.cfg"));
        assert!(wildcard("*", ""));
    }

    #[test]
    fn a_putty_folder_is_read_session_by_session() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("Lab%20One"),
            "HostName=h1\nPortNumber=2200\n",
        )
        .unwrap();
        fs::write(dir.path().join("Two"), "HostName=h2\nProtocol=telnet\n").unwrap();
        let preview = load(Source::Putty, dir.path()).unwrap();
        assert_eq!(preview.sessions.len(), 2);
        assert_eq!(preview.sessions[0].name, "Lab One");
        assert_eq!(preview.sessions[0].target.describe(), "ssh h1:2200");
    }

    #[test]
    fn a_putty_reg_file_is_read_by_its_extension() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("putty.reg");
        fs::write(
            &file,
            "Windows Registry Editor Version 5.00\n\n[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\A]\n\"HostName\"=\"h\"\n",
        )
        .unwrap();
        assert_eq!(load(Source::Putty, &file).unwrap().sessions.len(), 1);
    }

    #[test]
    fn a_securecrt_folder_merges_its_xml_files() {
        let dir = tempfile::tempdir().unwrap();
        let export = |host: &str| {
            format!(
                "<VanDyke><key name=\"Sessions\"><key name=\"s\"><dword name=\"Is Session\">1</dword><string name=\"Hostname\">{host}</string></key></key></VanDyke>"
            )
        };
        fs::write(dir.path().join("a.xml"), export("h1")).unwrap();
        fs::write(dir.path().join("b.XML"), export("h2")).unwrap();
        fs::write(dir.path().join("notes.txt"), "ignored").unwrap();
        assert_eq!(
            load(Source::SecureCrt, dir.path()).unwrap().sessions.len(),
            2
        );
        let empty = tempfile::tempdir().unwrap();
        assert!(load(Source::SecureCrt, empty.path()).is_err());
    }

    #[test]
    fn a_missing_file_is_an_error_that_names_it() {
        let error = load(Source::OpenSsh, Path::new("/nonexistent/nsn-config")).unwrap_err();
        assert!(error.0.contains("/nonexistent/nsn-config"));
    }

    #[test]
    fn an_include_with_a_wildcard_reads_each_matching_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("conf.d")).unwrap();
        fs::write(dir.path().join("conf.d/a.conf"), "Host a\n").unwrap();
        fs::write(dir.path().join("conf.d/b.conf"), "Host b\n").unwrap();
        fs::write(dir.path().join("conf.d/c.txt"), "Host c\n").unwrap();
        let texts = include_texts("conf.d/*.conf", dir.path());
        assert_eq!(texts, vec!["Host a\n", "Host b\n"]);
        assert_eq!(include_texts("conf.d/c.txt", dir.path()), vec!["Host c\n"]);
        assert_eq!(
            include_texts("conf.d/none", dir.path()),
            Vec::<String>::new()
        );
    }

    #[test]
    fn reading_known_hosts_leaves_the_file_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("known_hosts");
        fs::write(&file, "|1|c2FsdA==|aGFzaA== ssh-ed25519 AAAA\n").unwrap();
        let before = fs::read(&file).unwrap();
        let _ = read_known_hosts(&file).unwrap();
        assert_eq!(fs::read(&file).unwrap(), before);
    }
}
