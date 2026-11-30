//! Backend-neutral remote file metadata.

/// Kind of a remote directory entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    /// Regular file.
    File,
    /// Directory.
    Directory,
    /// Symbolic link; its target is not followed for listing purposes.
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
    /// Entry type.
    pub kind: FileKind,
    /// Size in bytes, when supplied by the server.
    pub size_bytes: Option<u64>,
    /// Modification time as a Unix timestamp, when supplied by the server.
    pub modified_at: Option<i64>,
}
