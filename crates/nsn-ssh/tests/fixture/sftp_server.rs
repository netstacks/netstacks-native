//! An SFTP v3 server over a temporary directory, for the `sftp` subsystem of
//! the in-process SSH fixtures (`docs/11` M2-T10). Shared with
//! `crates/nsn-backend-local/tests/fixture` through `#[path]`.
//!
//! The directory is the server's `/`; the login's home is `/home/tester`, and
//! relative paths resolve against it. It offers `posix-rename@openssh.com` and
//! refuses a plain rename onto an existing name, as OpenSSH does.

use std::collections::HashMap;
use std::fs;
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, Packet, Status, StatusCode, Version,
};

/// The login's home folder, as the server names it.
pub const HOME: &str = "/home/tester";

enum Open {
    File(fs::File),
    Dir(Option<Vec<File>>),
}

/// One client's view of the directory.
pub struct SftpServer {
    root: PathBuf,
    handles: HashMap<String, Open>,
    next: u64,
    /// Bytes written so far, across clients, so a test can see an upload progress.
    pub written: Arc<AtomicUsize>,
}

impl SftpServer {
    pub fn new(root: PathBuf, written: Arc<AtomicUsize>) -> Self {
        fs::create_dir_all(root.join(HOME.trim_start_matches('/'))).expect("home folder");
        Self {
            root,
            handles: HashMap::new(),
            next: 0,
            written,
        }
    }

    /// The local path of a remote one.
    fn local(&self, remote: &str) -> PathBuf {
        let absolute = if remote.starts_with('/') {
            remote.to_owned()
        } else {
            format!("{HOME}/{remote}")
        };
        let mut parts: Vec<&str> = Vec::new();
        for part in absolute.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                other => parts.push(other),
            }
        }
        parts
            .into_iter()
            .fold(self.root.clone(), |path, part| path.join(part))
    }

    /// The remote name of a local path under the root.
    fn remote(&self, local: &Path) -> String {
        let relative = local.strip_prefix(&self.root).unwrap_or(local);
        let joined = relative
            .components()
            .map(|component| component.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        format!("/{joined}")
    }

    fn handle(&mut self, open: Open) -> String {
        self.next += 1;
        let name = format!("h{}", self.next);
        self.handles.insert(name.clone(), open);
        name
    }
}

fn ok(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: "Ok".to_owned(),
        language_tag: "en-US".to_owned(),
    }
}

fn status(error: &std::io::Error) -> StatusCode {
    match error.kind() {
        ErrorKind::NotFound => StatusCode::NoSuchFile,
        ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}

fn attributes(metadata: &fs::Metadata) -> FileAttributes {
    FileAttributes::from(metadata)
}

// The `russh-sftp` trait fixes these signatures as `async`; the handler works
// on the local file system synchronously and never awaits.
#[allow(clippy::unused_async_trait_impl)]
impl russh_sftp::server::Handler for SftpServer {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn init(
        &mut self,
        _version: u32,
        _extensions: HashMap<String, String>,
    ) -> Result<Version, Self::Error> {
        let mut version = Version::new();
        version
            .extensions
            .insert("posix-rename@openssh.com".to_owned(), "1".to_owned());
        Ok(version)
    }

    async fn open(
        &mut self,
        id: u32,
        filename: String,
        pflags: OpenFlags,
        _attrs: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        let options: fs::OpenOptions = pflags.into();
        let file = options
            .open(self.local(&filename))
            .map_err(|error| status(&error))?;
        let handle = self.handle(Open::File(file));
        Ok(Handle {
            id,
            handle: handle.into(),
        })
    }

    async fn close(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
    ) -> Result<Status, Self::Error> {
        let key = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        self.handles.remove(&key);
        Ok(ok(id))
    }

    async fn read(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        let key = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        let Some(Open::File(file)) = self.handles.get_mut(&key) else {
            return Err(StatusCode::Failure);
        };
        file.seek(SeekFrom::Start(offset))
            .map_err(|error| status(&error))?;
        let mut data = vec![0_u8; len as usize];
        let read = file.read(&mut data).map_err(|error| status(&error))?;
        if read == 0 {
            return Err(StatusCode::Eof);
        }
        data.truncate(read);
        Ok(Data { id, data })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        let key = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        let Some(Open::File(file)) = self.handles.get_mut(&key) else {
            return Err(StatusCode::Failure);
        };
        file.seek(SeekFrom::Start(offset))
            .map_err(|error| status(&error))?;
        file.write_all(&data).map_err(|error| status(&error))?;
        self.written.fetch_add(data.len(), Ordering::SeqCst);
        Ok(ok(id))
    }

    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        let metadata = fs::symlink_metadata(self.local(&path)).map_err(|error| status(&error))?;
        Ok(Attrs {
            id,
            attrs: attributes(&metadata),
        })
    }

    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        let metadata = fs::metadata(self.local(&path)).map_err(|error| status(&error))?;
        Ok(Attrs {
            id,
            attrs: attributes(&metadata),
        })
    }

    async fn fstat(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
    ) -> Result<Attrs, Self::Error> {
        let key = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        let Some(Open::File(file)) = self.handles.get(&key) else {
            return Err(StatusCode::Failure);
        };
        let metadata = file.metadata().map_err(|error| status(&error))?;
        Ok(Attrs {
            id,
            attrs: attributes(&metadata),
        })
    }

    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, Self::Error> {
        let mut files = Vec::new();
        for entry in fs::read_dir(self.local(&path)).map_err(|error| status(&error))? {
            let entry = entry.map_err(|error| status(&error))?;
            let metadata = fs::symlink_metadata(entry.path()).map_err(|error| status(&error))?;
            files.push(File::new(
                entry.file_name().to_string_lossy().into_owned(),
                attributes(&metadata),
            ));
        }
        files.push(File::dummy("."));
        files.push(File::dummy(".."));
        let handle = self.handle(Open::Dir(Some(files)));
        Ok(Handle {
            id,
            handle: handle.into(),
        })
    }

    async fn readdir(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
    ) -> Result<Name, Self::Error> {
        let key = String::from_utf8_lossy(handle.as_bytes()).into_owned();
        let Some(Open::Dir(files)) = self.handles.get_mut(&key) else {
            return Err(StatusCode::Failure);
        };
        match files.take() {
            Some(files) => Ok(Name { id, files }),
            None => Err(StatusCode::Eof),
        }
    }

    async fn remove(&mut self, id: u32, filename: String) -> Result<Status, Self::Error> {
        fs::remove_file(self.local(&filename)).map_err(|error| status(&error))?;
        Ok(ok(id))
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: String,
        _attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        fs::create_dir(self.local(&path)).map_err(|error| status(&error))?;
        Ok(ok(id))
    }

    async fn rmdir(&mut self, id: u32, path: String) -> Result<Status, Self::Error> {
        fs::remove_dir(self.local(&path)).map_err(|error| status(&error))?;
        Ok(ok(id))
    }

    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, Self::Error> {
        let resolved = self.remote(&self.local(&path));
        Ok(Name {
            id,
            files: vec![File::dummy(resolved)],
        })
    }

    async fn rename(
        &mut self,
        id: u32,
        oldpath: String,
        newpath: String,
    ) -> Result<Status, Self::Error> {
        let to = self.local(&newpath);
        if fs::symlink_metadata(&to).is_ok() {
            return Err(StatusCode::Failure);
        }
        fs::rename(self.local(&oldpath), to).map_err(|error| status(&error))?;
        Ok(ok(id))
    }

    async fn symlink(
        &mut self,
        id: u32,
        linkpath: String,
        targetpath: String,
    ) -> Result<Status, Self::Error> {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(self.local(&targetpath), self.local(&linkpath))
                .map_err(|error| status(&error))?;
            Ok(ok(id))
        }
        #[cfg(not(unix))]
        {
            let _unsupported = (id, linkpath, targetpath);
            Err(StatusCode::OpUnsupported)
        }
    }

    async fn extended(
        &mut self,
        id: u32,
        request: String,
        data: Vec<u8>,
    ) -> Result<Packet, Self::Error> {
        if request != "posix-rename@openssh.com" {
            return Err(StatusCode::OpUnsupported);
        }
        let (from, rest) = ssh_string(&data).ok_or(StatusCode::BadMessage)?;
        let (to, _) = ssh_string(rest).ok_or(StatusCode::BadMessage)?;
        fs::rename(self.local(&from), self.local(&to)).map_err(|error| status(&error))?;
        Ok(Packet::Status(ok(id)))
    }
}

/// One SSH `string` (a big-endian length, then the bytes) and what follows it.
fn ssh_string(data: &[u8]) -> Option<(String, &[u8])> {
    let length = u32::from_be_bytes(data.get(..4)?.try_into().ok()?) as usize;
    let text = data.get(4..4 + length)?;
    Some((
        String::from_utf8_lossy(text).into_owned(),
        &data[4 + length..],
    ))
}

/// A directory under the target's test scratch space, removed on drop.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "sftp-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("temporary directory");
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
