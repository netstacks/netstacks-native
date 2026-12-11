//! Backend-neutral remote file metadata and SFTP path arithmetic.
//!
//! Remote paths are SFTP strings, not local paths: `/` separates components and
//! a device may prefix a filesystem name, as Cisco's `flash:/` and `bootflash:/`
//! do (`docs/11` M2-T10). The helpers here keep that prefix as the root.

/// Kind of a remote directory entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    /// Regular file.
    File,
    /// Directory.
    Directory,
    /// Symbolic link whose target could not be read; it is neither opened nor
    /// expanded.
    Symlink,
    /// Another SFTP file type.
    Other,
}

/// UI-safe metadata for one remote path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    /// Base name within its parent directory.
    pub name: String,
    /// Full remote path in SFTP syntax.
    pub path: String,
    /// Entry type. A symbolic link reports the kind of what it points at, with
    /// [`FileEntry::symlink`] set.
    pub kind: FileKind,
    /// Whether the entry is a symbolic link.
    pub symlink: bool,
    /// Size in bytes, when supplied by the server.
    pub size_bytes: Option<u64>,
    /// Modification time as a Unix timestamp, when supplied by the server.
    pub modified_at: Option<i64>,
    /// POSIX permission bits (the low twelve bits of the mode), when supplied.
    pub permissions: Option<u32>,
}

impl FileEntry {
    /// Whether the entry opens as a folder.
    #[must_use]
    pub const fn is_dir(&self) -> bool {
        matches!(self.kind, FileKind::Directory)
    }

    /// Whether the name starts with a dot, which the browser hides by default.
    #[must_use]
    pub fn is_hidden(&self) -> bool {
        self.name.starts_with('.')
    }
}

/// How many files and folders a recursive delete will remove.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeCount {
    /// Regular files, links and other non-folders.
    pub files: u64,
    /// Folders, including the selected ones.
    pub folders: u64,
}

/// The length of `path`'s root: `/`, or a device prefix such as `flash:/` or
/// `flash:`. Zero for a relative path.
fn root_len(path: &str) -> usize {
    if path.starts_with('/') {
        return 1;
    }
    match path.find(':') {
        Some(colon) if !path[..colon].contains('/') => {
            if path[colon + 1..].starts_with('/') {
                colon + 2
            } else {
                colon + 1
            }
        }
        _ => 0,
    }
}

/// `name` inside the folder `parent`.
#[must_use]
pub fn join_remote(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        return name.to_owned();
    }
    if parent.ends_with('/') || parent.len() == root_len(parent) {
        format!("{parent}{name}")
    } else {
        format!("{parent}/{name}")
    }
}

/// The folder that holds `path`, or `None` for a root.
#[must_use]
pub fn parent_remote(path: &str) -> Option<String> {
    let root = root_len(path);
    let trimmed = path.trim_end_matches('/');
    if trimmed.len() <= root || path.len() == root {
        return None;
    }
    match trimmed[root..].rfind('/') {
        Some(slash) => Some(trimmed[..root + slash].to_owned()),
        None if root > 0 => Some(path[..root].to_owned()),
        None => None,
    }
}

/// The last component of `path`; a root is its own name.
#[must_use]
pub fn remote_name(path: &str) -> &str {
    let root = root_len(path);
    let trimmed = path.trim_end_matches('/');
    if trimmed.len() <= root {
        return path;
    }
    trimmed[root..]
        .rsplit('/')
        .next()
        .unwrap_or(&trimmed[root..])
}

/// The breadcrumb of `path`: each ancestor from the root down, with its label
/// and its full path. `/var/log` is `/`, `var`, `log`.
#[must_use]
pub fn remote_crumbs(path: &str) -> Vec<(String, String)> {
    let root = root_len(path);
    let mut crumbs = Vec::new();
    let mut current = path[..root].to_owned();
    if root > 0 {
        crumbs.push((current.clone(), current.clone()));
    }
    for part in path[root..].split('/').filter(|part| !part.is_empty()) {
        current = join_remote(&current, part);
        crumbs.push((part.to_owned(), current.clone()));
    }
    crumbs
}

/// Whether `path` is `ancestor` or lies inside it.
#[must_use]
pub fn remote_within(path: &str, ancestor: &str) -> bool {
    let ancestor = if ancestor.len() > root_len(ancestor) {
        ancestor.trim_end_matches('/')
    } else {
        ancestor
    };
    let path = if path.len() > root_len(path) {
        path.trim_end_matches('/')
    } else {
        path
    };
    path == ancestor || path.starts_with(&join_remote(ancestor, ""))
}

/// `rwxr-xr-x` for the permission bits `mode`, with the set-id and sticky bits
/// shown as `ls` shows them.
#[must_use]
pub fn permission_string(mode: u32) -> String {
    let bit = |mask: u32, letter: char| if mode & mask == 0 { '-' } else { letter };
    let special = |exec: u32, flag: u32, set: char| match (mode & exec != 0, mode & flag != 0) {
        (true, true) => set,
        (false, true) => set.to_ascii_uppercase(),
        (true, false) => 'x',
        (false, false) => '-',
    };
    [
        bit(0o400, 'r'),
        bit(0o200, 'w'),
        special(0o100, 0o4000, 's'),
        bit(0o040, 'r'),
        bit(0o020, 'w'),
        special(0o010, 0o2000, 's'),
        bit(0o004, 'r'),
        bit(0o002, 'w'),
        special(0o001, 0o1000, 't'),
    ]
    .into_iter()
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_keeps_one_separator_and_device_roots() {
        assert_eq!(join_remote("/", "etc"), "/etc");
        assert_eq!(join_remote("/etc", "hosts"), "/etc/hosts");
        assert_eq!(join_remote("/etc/", "hosts"), "/etc/hosts");
        assert_eq!(join_remote("flash:/", "a.bin"), "flash:/a.bin");
        assert_eq!(join_remote("flash:", "a.bin"), "flash:a.bin");
        assert_eq!(join_remote("bootflash:/dir", "a"), "bootflash:/dir/a");
        assert_eq!(join_remote("", "a"), "a");
        assert_eq!(join_remote("home", "a"), "home/a");
    }

    #[test]
    fn parent_stops_at_the_root() {
        assert_eq!(parent_remote("/"), None);
        assert_eq!(parent_remote("/etc"), Some("/".into()));
        assert_eq!(parent_remote("/etc/hosts"), Some("/etc".into()));
        assert_eq!(parent_remote("/etc/ssh/"), Some("/etc".into()));
        assert_eq!(parent_remote("flash:/"), None);
        assert_eq!(parent_remote("flash:"), None);
        assert_eq!(parent_remote("flash:/dir"), Some("flash:/".into()));
        assert_eq!(parent_remote("flash:/dir/x"), Some("flash:/dir".into()));
        assert_eq!(parent_remote("flash:x"), Some("flash:".into()));
        assert_eq!(parent_remote("home/a"), Some("home".into()));
        assert_eq!(parent_remote("home"), None);
    }

    #[test]
    fn names_and_crumbs() {
        assert_eq!(remote_name("/etc/hosts"), "hosts");
        assert_eq!(remote_name("/etc/ssh/"), "ssh");
        assert_eq!(remote_name("/"), "/");
        assert_eq!(remote_name("flash:/"), "flash:/");
        assert_eq!(remote_name("flash:/a.bin"), "a.bin");
        assert_eq!(
            remote_crumbs("/var/log"),
            vec![
                ("/".into(), "/".into()),
                ("var".into(), "/var".into()),
                ("log".into(), "/var/log".into()),
            ]
        );
        assert_eq!(
            remote_crumbs("flash:/cfg"),
            vec![
                ("flash:/".into(), "flash:/".into()),
                ("cfg".into(), "flash:/cfg".into()),
            ]
        );
    }

    #[test]
    fn within_compares_whole_components() {
        assert!(remote_within("/a/b", "/a"));
        assert!(remote_within("/a", "/a"));
        assert!(remote_within("/a/b", "/"));
        assert!(!remote_within("/ab", "/a"));
        assert!(remote_within("flash:/x", "flash:/"));
    }

    #[test]
    fn permissions_read_as_ls_prints_them() {
        assert_eq!(permission_string(0o755), "rwxr-xr-x");
        assert_eq!(permission_string(0o644), "rw-r--r--");
        assert_eq!(permission_string(0o4755), "rwsr-xr-x");
        assert_eq!(permission_string(0o1777), "rwxrwxrwt");
        assert_eq!(permission_string(0o2644), "rw-r-Sr--");
        assert_eq!(permission_string(0), "---------");
    }
}
