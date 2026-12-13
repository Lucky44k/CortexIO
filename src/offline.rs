//! Offline copies of remote folders: the last listing of each visited folder and files the
//! user made available offline. Everything for one connection lives in a private folder named
//! after the endpoint and username, so a re-added connection with the same name never sees
//! another server's data.

use crate::{
    remote::Connection,
    vfs::{Entry, invalid},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, DirBuilder},
    io::{self, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{DirBuilderExt, PermissionsExt},
    },
    path::{Component, Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Upper bound for the files made available offline, per connection.
pub const PINNED_LIMIT: u64 = 10 * 1024 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Saved {
    saved: u64,
    entries: Vec<SavedEntry>,
}

#[derive(Serialize, Deserialize)]
struct SavedEntry {
    name: Vec<u8>,
    directory: bool,
    symlink: bool,
    size: Option<u64>,
    modified: Option<u64>,
}

fn hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The private folder of a connection, created on demand with mode 0700.
pub fn store(connection: &Connection) -> io::Result<PathBuf> {
    let root = dirs::cache_dir()
        .ok_or_else(|| io::Error::other("XDG cache directory is unavailable"))?
        .join("cortexio/offline");
    let folder = root.join(hex(format!(
        "{}\n{}",
        connection.endpoint, connection.username
    )
    .as_bytes()));
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)?;
    Ok(folder)
}

/// Where the offline copy of a remote path lives. Only plain names are accepted, so the
/// result always stays inside the store.
pub fn pinned(connection: &Connection, path: &Path) -> io::Result<PathBuf> {
    let mut copy = store(connection)?.join("files");
    for part in path.components() {
        match part {
            Component::RootDir | Component::CurDir => {}
            Component::Normal(name) => copy.push(name),
            _ => return Err(invalid("invalid remote path")),
        }
    }
    Ok(copy)
}

fn listing_file(connection: &Connection, path: &Path) -> io::Result<PathBuf> {
    let relative = path.strip_prefix("/").unwrap_or(path);
    Ok(store(connection)?
        .join("listings")
        .join(format!("{}.json", hex(relative.as_os_str().as_bytes()))))
}

pub fn save_listing(connection: &Connection, path: &Path, entries: &[Entry]) -> io::Result<()> {
    let file = listing_file(connection, path)?;
    let folder = file.parent().expect("listing folder");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let seconds = |time: SystemTime| {
        time.duration_since(UNIX_EPOCH)
            .ok()
            .map(|age| age.as_secs())
    };
    let saved = Saved {
        saved: seconds(SystemTime::now()).unwrap_or(0),
        entries: entries
            .iter()
            .map(|entry| SavedEntry {
                name: entry.name.as_bytes().to_vec(),
                directory: entry.directory,
                symlink: entry.symlink,
                size: entry.size,
                modified: entry.modified.and_then(seconds),
            })
            .collect(),
    };
    let mut stage = tempfile::NamedTempFile::new_in(folder)?;
    serde_json::to_writer(&mut stage, &saved).map_err(io::Error::other)?;
    stage.flush()?;
    stage.persist(file).map_err(|error| error.error)?;
    Ok(())
}

/// The saved listing of a remote folder and when it was saved.
pub fn load_listing(
    connection: &Connection,
    path: &Path,
) -> io::Result<Option<(SystemTime, Vec<Entry>)>> {
    let data = match fs::read(listing_file(connection, path)?) {
        Ok(data) => data,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let saved: Saved = serde_json::from_slice(&data).map_err(io::Error::other)?;
    let time = |seconds: u64| UNIX_EPOCH + Duration::from_secs(seconds);
    let entries = saved
        .entries
        .into_iter()
        .map(|entry| Entry {
            name: std::ffi::OsString::from_vec(entry.name),
            inode: None,
            directory: entry.directory,
            symlink: entry.symlink,
            size: entry.size,
            modified: entry.modified.map(time),
        })
        .collect();
    Ok(Some((time(saved.saved), entries)))
}

/// The offline view of a remote folder: its saved listing, or else the contents of a folder
/// made available offline.
pub fn saved_listing(
    connection: &Connection,
    path: &Path,
) -> io::Result<Option<(SystemTime, Vec<Entry>)>> {
    if let Some(saved) = load_listing(connection, path)? {
        return Ok(Some(saved));
    }
    let copy = pinned(connection, path)?;
    match fs::metadata(&copy) {
        Ok(metadata) if metadata.is_dir() => {
            let entries = crate::local::list(&copy, true, &mut |_, _| Ok(()))?;
            Ok(Some((metadata.modified()?, entries)))
        }
        _ => Ok(None),
    }
}

/// Make the files of an offline copy read-only, so that edits cannot be lost silently.
pub fn seal(path: &Path) -> io::Result<u64> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_dir() {
        let mut total = 0;
        for entry in fs::read_dir(path)? {
            total += seal(&entry?.path())?;
        }
        return Ok(total);
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o444))?;
    Ok(metadata.len())
}

/// The bytes of all offline copies of a connection.
pub fn pinned_size(connection: &Connection) -> io::Result<u64> {
    tree_size(&store(connection)?.join("files"))
}

fn tree_size(path: &Path) -> io::Result<u64> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    if !metadata.is_dir() {
        return Ok(metadata.len());
    }
    let mut total = 0;
    for entry in fs::read_dir(path)? {
        total += tree_size(&entry?.path())?;
    }
    Ok(total)
}

/// Remove an offline copy and return the bytes it used.
pub fn remove(path: &Path) -> io::Result<u64> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => {
            let size = tree_size(path)?;
            fs::remove_dir_all(path)?;
            Ok(size)
        }
        Ok(metadata) => {
            fs::remove_file(path)?;
            Ok(metadata.len())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error),
    }
}

/// Remove everything saved for a connection.
pub fn forget(connection: &Connection) -> io::Result<()> {
    remove(&store(connection)?).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listings_round_trip_with_raw_names_per_connection() {
        let home = tempfile::tempdir().unwrap();
        // SAFETY: the test sets the cache location before any other access in this process.
        unsafe { std::env::set_var("XDG_CACHE_HOME", home.path()) };
        let connection = |endpoint: &str| Connection {
            name: "same name".into(),
            endpoint: endpoint.into(),
            username: "user".into(),
        };
        let entries = vec![Entry {
            name: std::ffi::OsString::from_vec(b"raw\xffname".to_vec()),
            inode: None,
            directory: false,
            symlink: false,
            size: Some(42),
            modified: Some(UNIX_EPOCH + Duration::from_secs(1_700_000_000)),
        }];
        let first = connection("sftp://one.invalid/");
        save_listing(&first, Path::new("/docs"), &entries).unwrap();
        let (_, loaded) = load_listing(&first, Path::new("/docs")).unwrap().unwrap();
        assert_eq!(loaded[0].name, entries[0].name);
        assert_eq!(loaded[0].size, Some(42));
        assert_eq!(loaded[0].modified, entries[0].modified);
        let other = connection("sftp://two.invalid/");
        assert!(load_listing(&other, Path::new("/docs")).unwrap().is_none());
        let mode = fs::metadata(store(&first).unwrap())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
        assert!(pinned(&first, Path::new("/docs/../../escape")).is_err());
        assert!(
            pinned(&first, Path::new("/docs/file"))
                .unwrap()
                .starts_with(store(&first).unwrap())
        );
        forget(&first).unwrap();
        assert!(load_listing(&first, Path::new("/docs")).unwrap().is_none());
    }
}
