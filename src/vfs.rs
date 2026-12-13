use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: OsString,
    pub inode: Option<u64>,
    pub directory: bool,
    pub symlink: bool,
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
}

pub type Progress<'a> = dyn FnMut(u64, Option<u64>) -> io::Result<()> + 'a;

/// Blocking backend operations. Callers must dispatch these on a worker.
/// The path is scoped to the backend instance for archive and remote locations.
pub trait Backend {
    fn list(&self, path: &Path, progress: &mut Progress<'_>) -> io::Result<Vec<Entry>>;
    fn capabilities(&self) -> Capabilities;

    fn metadata(&self, path: &Path, progress: &mut Progress<'_>) -> io::Result<Entry> {
        let name = path
            .file_name()
            .ok_or_else(|| invalid("Expected an entry name"))?;
        let parent = path.parent().unwrap_or_else(|| Path::new(""));
        self.list(parent, progress)?
            .into_iter()
            .find(|entry| entry.name == name)
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    /// Stream a backend file to a new local destination.
    fn download(
        &self,
        _source: &Path,
        _local: &Path,
        _progress: &mut Progress<'_>,
    ) -> io::Result<()> {
        Err(unsupported("download"))
    }

    /// Stream a local file to a new backend destination.
    fn upload(
        &self,
        _local: &Path,
        _target: &Path,
        _progress: &mut Progress<'_>,
    ) -> io::Result<()> {
        Err(unsupported("upload"))
    }

    fn mkdir(&self, _path: &Path) -> io::Result<()> {
        Err(unsupported("create directory"))
    }

    /// Rename or move within the backend without replacing the destination.
    fn rename(&self, _from: &Path, _to: &Path) -> io::Result<()> {
        Err(unsupported("rename"))
    }

    fn delete(&self, _path: &Path, _progress: &mut Progress<'_>) -> io::Result<()> {
        Err(unsupported("delete"))
    }
}

fn unsupported(operation: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("This location does not support {operation}"),
    )
}

#[derive(Clone, Copy, Default)]
pub struct Capabilities {
    pub download: bool,
    pub upload: bool,
    pub mkdir: bool,
    pub rename: bool,
    pub delete: bool,
}

pub fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Location {
    Local(PathBuf),
    Archive { file: PathBuf, path: PathBuf },
    Remote { connection: String, path: PathBuf },
    Trash,
    Network,
}
