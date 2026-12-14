//! The folder library: `<data directory>/topologies/`, one `.drawio` file per
//! topology and subfolders for folders. The listing of the folder is the
//! library; nothing is kept anywhere else.
//!
//! A file changed on disk since it was read is never overwritten
//! ([`LibraryError::ChangedOnDisk`]); merging is `docs/12` T13.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::drawio::{self, ReadError};
use crate::model::{Timestamp, Topology};

/// The extension of a topology file.
pub const EXTENSION: &str = "drawio";
/// The longest file or folder name.
pub const MAX_NAME_CHARS: usize = 120;
/// The largest file read.
pub const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_DEPTH: usize = 16;

/// Why a library operation failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LibraryError {
    /// A name or path is not usable as a file name.
    #[error("the name is not valid")]
    InvalidName,
    /// A file or folder of that name already exists.
    #[error("a topology or folder with that name already exists")]
    Exists,
    /// There is no such file or folder.
    #[error("the topology or folder was not found")]
    NotFound,
    /// The file changed on disk after it was read; nothing was written.
    #[error("the file changed on disk since it was read")]
    ChangedOnDisk,
    /// The file is larger than [`MAX_FILE_BYTES`].
    #[error("the file is too large to open")]
    TooLarge,
    /// A folder holds files that are not topologies.
    #[error("the folder holds files that are not topologies")]
    HoldsOtherFiles,
    /// The file is not a topology.
    #[error(transparent)]
    Read(#[from] ReadError),
    /// The operating system refused; the kind only, never a path.
    #[error("the file system refused: {0:?}")]
    Io(std::io::ErrorKind),
}

impl From<std::io::Error> for LibraryError {
    fn from(error: std::io::Error) -> Self {
        match error.kind() {
            std::io::ErrorKind::NotFound => Self::NotFound,
            std::io::ErrorKind::AlreadyExists => Self::Exists,
            kind => Self::Io(kind),
        }
    }
}

/// A fingerprint of a file's contents when it was read, used to refuse a write
/// over a file that changed since.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileVersion {
    hash: u64,
    len: u64,
}

impl FileVersion {
    fn of(bytes: &[u8]) -> Self {
        // FNV-1a: a change detector, not a security measure.
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        Self {
            hash,
            len: bytes.len() as u64,
        }
    }
}

/// Where a topology lives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TopologyLocation {
    /// In the library: the path relative to the folder, `/`-separated, with the
    /// `.drawio` extension, such as `Sites/dc1.drawio`.
    Library(String),
    /// A file anywhere, opened in place (File > Open…); never copied.
    File(PathBuf),
}

/// A topology read from a file.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedTopology {
    /// The topology.
    pub topology: Topology,
    /// What the file held when it was read; pass it back to write.
    pub version: FileVersion,
}

/// One topology in the library listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopologyEntry {
    /// The library path with the extension.
    pub path: String,
    /// The file name without its extension.
    pub name: String,
    /// The folder it is in; empty at the top.
    pub folder: String,
    /// When the file was last changed.
    pub modified: Option<Timestamp>,
    /// The file's size in bytes.
    pub size: u64,
}

/// The library folder, listed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LibraryListing {
    /// Every folder, by path, parents before children.
    pub folders: Vec<String>,
    /// Every topology.
    pub topologies: Vec<TopologyEntry>,
}

/// The library over one folder.
#[derive(Clone, Debug)]
pub struct Library {
    root: PathBuf,
}

fn reserved(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
}

/// Check a file or folder name and return it trimmed.
///
/// # Errors
///
/// [`LibraryError::InvalidName`] for an empty or too long name, one with a path
/// separator, a control character or a character Windows refuses, one that
/// starts with a dot (those are hidden) or ends with a dot or space, or a
/// reserved device name.
pub fn check_name(name: &str) -> Result<String, LibraryError> {
    let name = name.trim();
    let bad_char = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
    if name.is_empty()
        || name.chars().count() > MAX_NAME_CHARS
        || name.starts_with('.')
        || name.ends_with('.')
        || name.chars().any(bad_char)
        || reserved(name)
    {
        return Err(LibraryError::InvalidName);
    }
    Ok(name.to_owned())
}

fn check_relative(path: &str) -> Result<Vec<&str>, LibraryError> {
    if path.is_empty() {
        return Ok(Vec::new());
    }
    let parts: Vec<&str> = path.split('/').collect();
    for part in &parts {
        if check_name(part)? != *part {
            return Err(LibraryError::InvalidName);
        }
    }
    Ok(parts)
}

fn file_name(name: &str) -> String {
    format!("{name}.{EXTENSION}")
}

fn modified_of(metadata: &fs::Metadata) -> Option<Timestamp> {
    let since = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(since.as_secs()).ok()
}

fn make_dir(path: &Path) -> Result<(), LibraryError> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)?;
    Ok(())
}

/// Read a topology file in place.
///
/// # Errors
///
/// [`LibraryError`] when the file cannot be read or is not a topology.
pub fn read_file(path: &Path) -> Result<LoadedTopology, LibraryError> {
    let bytes = read_bytes(path)?;
    let text = String::from_utf8(bytes.clone()).map_err(|_| ReadError::NotDrawio)?;
    Ok(LoadedTopology {
        topology: drawio::read(&text)?,
        version: FileVersion::of(&bytes),
    })
}

fn read_bytes(path: &Path) -> Result<Vec<u8>, LibraryError> {
    if fs::metadata(path)?.len() > MAX_FILE_BYTES {
        return Err(LibraryError::TooLarge);
    }
    Ok(fs::read(path)?)
}

/// Write a topology file, refusing when it changed since it was read.
///
/// `expected` is the version [`read_file`] returned; `None` means the file must
/// not exist yet. The write goes to a temporary file in the same folder and is
/// renamed over the target, so a failed write leaves the old file whole.
///
/// # Errors
///
/// [`LibraryError::ChangedOnDisk`] when the file no longer holds what was read,
/// or [`LibraryError::Exists`] when creating over a file; else the file system's.
pub fn write_file(
    path: &Path,
    topology: &Topology,
    expected: Option<FileVersion>,
) -> Result<FileVersion, LibraryError> {
    match (expected, fs::read(path)) {
        (Some(expected), Ok(current)) if FileVersion::of(&current) == expected => {}
        (Some(_), Ok(_) | Err(_)) => return Err(LibraryError::ChangedOnDisk),
        (None, Ok(_)) => return Err(LibraryError::Exists),
        (None, Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {}
        (None, Err(error)) => return Err(error.into()),
    }
    let text = crate::export::drawio(topology, crate::layout::Direction::default());
    let directory = path.parent().ok_or(LibraryError::InvalidName)?;
    let leaf = path
        .file_name()
        .and_then(|leaf| leaf.to_str())
        .ok_or(LibraryError::InvalidName)?;
    let mut nonce = [0_u8; 6];
    // A failed random source only makes the temporary name predictable, which
    // `create_new` below then refuses to clobber.
    let _ = getrandom::fill(&mut nonce);
    let suffix = crate::ids::hex(&nonce);
    let temporary = directory.join(format!(".{leaf}.{suffix}.tmp"));
    let written = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    if let Err(error) = written {
        // The temporary file may or may not exist; either way the target is whole.
        let _ = fs::remove_file(&temporary);
        return Err(error.into());
    }
    Ok(FileVersion::of(text.as_bytes()))
}

impl Library {
    /// Open the library at `root`, creating the folder (mode 0700 on Unix).
    ///
    /// # Errors
    ///
    /// The file system's, when the folder cannot be made.
    pub fn open(root: PathBuf) -> Result<Self, LibraryError> {
        make_dir(&root)?;
        Ok(Self { root })
    }

    /// The folder.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn folder_path(&self, folder: &str) -> Result<PathBuf, LibraryError> {
        let mut path = self.root.clone();
        path.extend(check_relative(folder)?);
        Ok(path)
    }

    /// The on-disk path of a location.
    fn path_of(&self, location: &TopologyLocation) -> Result<PathBuf, LibraryError> {
        match location {
            TopologyLocation::File(path) => Ok(path.clone()),
            TopologyLocation::Library(path) => {
                let parts = check_relative(path)?;
                let leaf = parts.last().ok_or(LibraryError::InvalidName)?;
                if !leaf.ends_with(&format!(".{EXTENSION}")) {
                    return Err(LibraryError::InvalidName);
                }
                let mut full = self.root.clone();
                full.extend(parts);
                Ok(full)
            }
        }
    }

    /// Whether `directory` holds an entry named `name` ignoring case (macOS and
    /// Windows file systems do), other than `except`.
    fn name_taken(
        directory: &Path,
        name: &str,
        except: Option<&str>,
    ) -> Result<bool, LibraryError> {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let found = entry.file_name().to_string_lossy().to_lowercase();
            if found == name.to_lowercase()
                && except.is_none_or(|skip| found != skip.to_lowercase())
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// List the folder: every topology and folder, sorted by name ignoring case.
    /// Hidden entries (a leading dot, such as `.backup`), links and files that
    /// are not `.drawio` are not listed.
    ///
    /// # Errors
    ///
    /// The file system's.
    pub fn list(&self) -> Result<LibraryListing, LibraryError> {
        let mut listing = LibraryListing::default();
        Self::walk(&self.root, "", 0, &mut listing)?;
        Ok(listing)
    }

    fn walk(
        directory: &Path,
        prefix: &str,
        depth: usize,
        listing: &mut LibraryListing,
    ) -> Result<(), LibraryError> {
        let mut entries: Vec<(String, fs::Metadata)> = Vec::new();
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(metadata) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if name.starts_with('.') || metadata.file_type().is_symlink() {
                continue;
            }
            entries.push((name, metadata));
        }
        entries.sort_by_key(|(name, _)| name.to_lowercase());
        for (name, metadata) in entries {
            let relative = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if metadata.is_dir() {
                if depth < MAX_DEPTH {
                    listing.folders.push(relative.clone());
                    Self::walk(&directory.join(&name), &relative, depth + 1, listing)?;
                }
            } else if let Some(stem) = name.strip_suffix(&format!(".{EXTENSION}")) {
                listing.topologies.push(TopologyEntry {
                    name: stem.to_owned(),
                    folder: prefix.to_owned(),
                    path: relative,
                    modified: modified_of(&metadata),
                    size: metadata.len(),
                });
            }
        }
        Ok(())
    }

    /// Read a topology.
    ///
    /// # Errors
    ///
    /// [`LibraryError`].
    pub fn read(&self, location: &TopologyLocation) -> Result<LoadedTopology, LibraryError> {
        read_file(&self.path_of(location)?)
    }

    /// Write a topology over what was read (see [`write_file`]).
    ///
    /// # Errors
    ///
    /// [`LibraryError::ChangedOnDisk`] and the others of [`write_file`].
    pub fn write(
        &self,
        location: &TopologyLocation,
        topology: &Topology,
        expected: Option<FileVersion>,
    ) -> Result<FileVersion, LibraryError> {
        write_file(&self.path_of(location)?, topology, expected)
    }

    /// Make an empty topology called `name` in `folder` (empty for the top).
    ///
    /// # Errors
    ///
    /// [`LibraryError::InvalidName`], [`LibraryError::Exists`] (ignoring case),
    /// [`LibraryError::NotFound`] when the folder is gone.
    pub fn create(&self, folder: &str, name: &str) -> Result<TopologyEntry, LibraryError> {
        let name = check_name(name)?;
        let directory = self.folder_path(folder)?;
        if Self::name_taken(&directory, &file_name(&name), None)? {
            return Err(LibraryError::Exists);
        }
        let path = directory.join(file_name(&name));
        write_file(&path, &Topology::new(&name), None)?;
        let metadata = fs::metadata(&path)?;
        Ok(TopologyEntry {
            path: join(folder, &file_name(&name)),
            name,
            folder: folder.to_owned(),
            modified: modified_of(&metadata),
            size: metadata.len(),
        })
    }

    /// Rename a topology: the file, and the diagram's name inside it. Returns
    /// its new library path.
    ///
    /// # Errors
    ///
    /// [`LibraryError::InvalidName`], [`LibraryError::Exists`], [`LibraryError::NotFound`].
    pub fn rename(&self, path: &str, new_name: &str) -> Result<String, LibraryError> {
        let new_name = check_name(new_name)?;
        let from = self.path_of(&TopologyLocation::Library(path.to_owned()))?;
        let directory = from
            .parent()
            .ok_or(LibraryError::InvalidName)?
            .to_path_buf();
        let old_leaf = from
            .file_name()
            .map(|leaf| leaf.to_string_lossy().into_owned());
        if Self::name_taken(&directory, &file_name(&new_name), old_leaf.as_deref())? {
            return Err(LibraryError::Exists);
        }
        let to = directory.join(file_name(&new_name));
        fs::rename(&from, &to)?;
        // The diagram's own name follows the file. A file that does not read as a
        // topology keeps its contents untouched: the rename itself has happened.
        if let Ok(mut loaded) = read_file(&to) {
            loaded.topology.name.clone_from(&new_name);
            write_file(&to, &loaded.topology, Some(loaded.version))?;
        }
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        Ok(join(folder, &file_name(&new_name)))
    }

    /// Move a topology into `folder` (empty for the top). Returns its new path.
    ///
    /// # Errors
    ///
    /// [`LibraryError::Exists`] when the folder holds one of that name.
    pub fn move_to(&self, path: &str, folder: &str) -> Result<String, LibraryError> {
        let from = self.path_of(&TopologyLocation::Library(path.to_owned()))?;
        let leaf = path.rsplit('/').next().unwrap_or(path);
        let directory = self.folder_path(folder)?;
        if Self::name_taken(&directory, leaf, None)? {
            return Err(LibraryError::Exists);
        }
        fs::rename(&from, directory.join(leaf))?;
        Ok(join(folder, leaf))
    }

    /// Delete a topology file. The caller has asked the user first.
    ///
    /// # Errors
    ///
    /// [`LibraryError::NotFound`].
    pub fn delete(&self, path: &str) -> Result<(), LibraryError> {
        let target = self.path_of(&TopologyLocation::Library(path.to_owned()))?;
        Ok(fs::remove_file(target)?)
    }

    /// Make a folder `name` in `parent` (empty for the top). Returns its path.
    ///
    /// # Errors
    ///
    /// [`LibraryError::InvalidName`], [`LibraryError::Exists`].
    pub fn create_folder(&self, parent: &str, name: &str) -> Result<String, LibraryError> {
        let name = check_name(name)?;
        let directory = self.folder_path(parent)?;
        if Self::name_taken(&directory, &name, None)? {
            return Err(LibraryError::Exists);
        }
        make_dir(&directory.join(&name))?;
        Ok(join(parent, &name))
    }

    /// Rename a folder. Returns its new path.
    ///
    /// # Errors
    ///
    /// [`LibraryError::InvalidName`], [`LibraryError::Exists`], [`LibraryError::NotFound`].
    pub fn rename_folder(&self, path: &str, new_name: &str) -> Result<String, LibraryError> {
        let new_name = check_name(new_name)?;
        if path.is_empty() {
            return Err(LibraryError::InvalidName);
        }
        let from = self.folder_path(path)?;
        let directory = from
            .parent()
            .ok_or(LibraryError::InvalidName)?
            .to_path_buf();
        let old_leaf = from
            .file_name()
            .map(|leaf| leaf.to_string_lossy().into_owned());
        if Self::name_taken(&directory, &new_name, old_leaf.as_deref())? {
            return Err(LibraryError::Exists);
        }
        fs::rename(&from, directory.join(&new_name))?;
        let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
        Ok(join(parent, &new_name))
    }

    /// Move a folder into another folder (empty for the top). Returns its new path.
    ///
    /// # Errors
    ///
    /// [`LibraryError::InvalidName`] when moving a folder into itself,
    /// [`LibraryError::Exists`] when the target holds one of that name.
    pub fn move_folder(&self, path: &str, into: &str) -> Result<String, LibraryError> {
        if path.is_empty() || into == path || into.starts_with(&format!("{path}/")) {
            return Err(LibraryError::InvalidName);
        }
        let from = self.folder_path(path)?;
        let leaf = path.rsplit('/').next().unwrap_or(path);
        let directory = self.folder_path(into)?;
        if Self::name_taken(&directory, leaf, None)? {
            return Err(LibraryError::Exists);
        }
        fs::rename(&from, directory.join(leaf))?;
        Ok(join(into, leaf))
    }

    /// What a folder holds, for the delete confirmation: the paths of its
    /// topologies and of its subfolders.
    ///
    /// # Errors
    ///
    /// [`LibraryError::NotFound`].
    pub fn folder_contents(&self, path: &str) -> Result<LibraryListing, LibraryError> {
        let directory = self.folder_path(path)?;
        let mut listing = LibraryListing::default();
        Self::walk(&directory, path, 0, &mut listing)?;
        Ok(listing)
    }

    /// Delete a folder with the topologies and folders in it. The caller has
    /// shown [`Library::folder_contents`] and asked the user first. A folder
    /// that holds anything else is refused, so a stray file is never lost.
    ///
    /// # Errors
    ///
    /// [`LibraryError::HoldsOtherFiles`], [`LibraryError::NotFound`].
    pub fn delete_folder(&self, path: &str) -> Result<(), LibraryError> {
        if path.is_empty() {
            return Err(LibraryError::InvalidName);
        }
        let directory = self.folder_path(path)?;
        if holds_other_files(&directory, 0)? {
            return Err(LibraryError::HoldsOtherFiles);
        }
        Ok(fs::remove_dir_all(directory)?)
    }
}

/// Whether anything under `directory` is neither a folder, a `.drawio` file nor
/// hidden (the `.backup` folder is ours to delete with its topologies).
fn holds_other_files(directory: &Path, depth: usize) -> Result<bool, LibraryError> {
    if depth > MAX_DEPTH {
        return Ok(true);
    }
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let metadata = fs::symlink_metadata(entry.path())?;
        if metadata.file_type().is_symlink() {
            return Ok(true);
        }
        if metadata.is_dir() {
            if holds_other_files(&entry.path(), depth + 1)? {
                return Ok(true);
            }
        } else if !(name.ends_with(&format!(".{EXTENSION}")) || name.starts_with('.')) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn join(folder: &str, leaf: &str) -> String {
    if folder.is_empty() {
        leaf.to_owned()
    } else {
        format!("{folder}/{leaf}")
    }
}

#[cfg(test)]
mod tests;
