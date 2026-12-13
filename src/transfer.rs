//! Copies files and folders between local and remote locations.
//!
//! Each file is written to a hidden part file next to its destination and published with a
//! no-replace rename. After a network failure the parts stay in place so that the same
//! transfer can continue from the bytes already written, provided the source is unchanged.
//! Cancellation and other failures remove the parts.

use crate::{
    remote::Remote,
    vfs::{Backend, Entry, Progress, invalid},
};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    hash::{BuildHasher, Hasher, RandomState},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

const MAX_ENTRIES: usize = 100_000;
const MAX_DEPTH: usize = 128;
/// Prefix of errors after which the transfer can be resumed.
pub const RESUMABLE: &str = "Connection lost:";

/// One end of a transfer. Local paths are absolute, remote paths are relative to the
/// connection root.
#[derive(Clone, Copy)]
pub enum Side<'a> {
    Local,
    Remote(&'a Remote),
}

/// Progress of one transfer, kept between attempts within a session.
#[derive(Default)]
pub struct State {
    created: HashSet<PathBuf>,
    completed: HashSet<PathBuf>,
    parts: HashMap<PathBuf, Part>,
    entries: usize,
}

struct Part {
    path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
}

/// Copy `sources` into the existing folder `destination`. Existing destination items are
/// never replaced.
pub fn copy(
    from: Side<'_>,
    to: Side<'_>,
    sources: &[PathBuf],
    destination: &Path,
    state: &mut State,
    progress: &mut Progress<'_>,
) -> io::Result<()> {
    let mut done = 0;
    let result = (|| {
        let existing = names(to, destination)?;
        for source in sources {
            let name = source
                .file_name()
                .ok_or_else(|| invalid("Missing source name"))?;
            let target = destination.join(name);
            // Items of an earlier attempt, including files written under their final name.
            let ours = state.created.contains(&target)
                || state.completed.contains(&target)
                || state.parts.contains_key(&target);
            if existing.iter().any(|entry| entry == name) && !ours {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{} already exists", Path::new(name).display()),
                ));
            }
            let entry = from.stat(source)?;
            copy_entry(
                from, to, source, &entry, &target, 0, state, &mut done, progress,
            )?;
        }
        Ok(())
    })();
    result.map_err(|error| {
        if is_network(&error) {
            return io::Error::new(error.kind(), format!("{RESUMABLE} {error}"));
        }
        discard(to, state);
        error
    })
}

/// Copy one entry to the new path `target`. Unlike [`copy`], what was written is left for
/// the caller to keep or [`discard`].
pub fn copy_as(
    from: Side<'_>,
    to: Side<'_>,
    source: &Path,
    entry: &Entry,
    target: &Path,
    state: &mut State,
    progress: &mut Progress<'_>,
) -> io::Result<()> {
    copy_entry(from, to, source, entry, target, 0, state, &mut 0, progress)
}

/// Remove what an abandoned transfer wrote: its parts, the files it published and the
/// folders it created. The transfer created all of them, so nothing else is removed.
pub fn discard(to: Side<'_>, state: &mut State) {
    for (_, part) in state.parts.drain() {
        let _ = to.remove(&part.path);
    }
    for file in state.completed.drain() {
        let _ = to.remove(&file);
    }
    let mut folders: Vec<_> = state.created.drain().collect();
    folders.sort_by_key(|folder| std::cmp::Reverse(folder.components().count()));
    for folder in folders {
        let _ = match to {
            Side::Local => fs::remove_dir(&folder),
            Side::Remote(remote) => remote.delete(&folder),
        };
    }
}

#[allow(clippy::too_many_arguments)]
fn copy_entry(
    from: Side<'_>,
    to: Side<'_>,
    source: &Path,
    entry: &Entry,
    target: &Path,
    depth: usize,
    state: &mut State,
    done: &mut u64,
    progress: &mut Progress<'_>,
) -> io::Result<()> {
    state.entries += 1;
    if state.entries > MAX_ENTRIES || depth > MAX_DEPTH {
        return Err(invalid("The transfer exceeds 100,000 items or 128 levels"));
    }
    if entry.symlink {
        return Err(invalid(format!(
            "{} is a link; links are not transferred",
            source.display()
        )));
    }
    if !entry.directory {
        // Listings may defer file metadata.
        let entry = match entry.size {
            Some(_) => entry.clone(),
            None => from.stat(source)?,
        };
        return copy_file(from, to, source, &entry, target, state, done, progress);
    }
    if state.created.insert(target.to_owned())
        && let Err(error) = to.mkdir(target)
    {
        state.created.remove(target);
        return Err(error);
    }
    // Listing keeps cancellation working but reports bytes, not entry counts.
    let listed = from.list(source, &mut |_, _| progress(*done, None))?;
    for child in listed {
        copy_entry(
            from,
            to,
            &source.join(&child.name),
            &child,
            &target.join(&child.name),
            depth + 1,
            state,
            done,
            progress,
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn copy_file(
    from: Side<'_>,
    to: Side<'_>,
    source: &Path,
    entry: &Entry,
    target: &Path,
    state: &mut State,
    done: &mut u64,
    progress: &mut Progress<'_>,
) -> io::Result<()> {
    if state.completed.contains(target) {
        return Ok(());
    }
    let size = entry
        .size
        .ok_or_else(|| invalid(format!("{} has no known size", source.display())))?;
    // Continue a part only when the source is unchanged and the destination supports it.
    let resumed = state.parts.remove(target).and_then(|part| {
        let same = part.size == size && part.modified == entry.modified && to.appends();
        if !same {
            let _ = to.remove(&part.path);
            return None;
        }
        match to.stat(&part.path) {
            Ok(stat) if stat.size.is_some_and(|written| written <= size) => {
                Some((part, stat.size.unwrap()))
            }
            _ => {
                let _ = to.remove(&part.path);
                None
            }
        }
    });
    let (part, offset) = resumed.unwrap_or_else(|| {
        // Without a no-replace rename the file is created exclusively under its own name.
        let path = if to.stages() {
            target.with_file_name(format!(
                ".cortexio-part-{:016x}",
                RandomState::new().build_hasher().finish()
            ))
        } else {
            target.to_owned()
        };
        let part = Part {
            path,
            size,
            modified: entry.modified,
        };
        (part, 0)
    });
    let part_path = part.path.clone();
    state.parts.insert(target.to_owned(), part);
    *done += offset;
    let mut stopped = None;
    let written = from.read_from(source, offset, &mut |input| {
        let mut input = Metered {
            input,
            done: &mut *done,
            progress: &mut *progress,
            stopped: &mut stopped,
        };
        to.write_part(&part_path, offset, size - offset, &mut input)
    });
    if let Some(error) = stopped {
        return Err(error);
    }
    if written
        .as_ref()
        .is_err_and(|error| error.kind() == io::ErrorKind::AlreadyExists)
    {
        // The exclusive creation failed, so the file belongs to someone else.
        state.parts.remove(target);
    }
    if written? != size {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} changed during the transfer", source.display()),
        ));
    }
    if to.stages() {
        to.publish(&part_path, target)?;
    }
    state.parts.remove(target);
    state.completed.insert(target.to_owned());
    Ok(())
}

/// Reports progress while reading. A progress error such as cancellation is kept aside,
/// because writers retry reads that fail with `Interrupted`.
struct Metered<'a, 'p> {
    input: &'a mut dyn Read,
    done: &'a mut u64,
    progress: &'a mut Progress<'p>,
    stopped: &'a mut Option<io::Error>,
}

impl Read for Metered<'_, '_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.input.read(buffer)?;
        *self.done += count as u64;
        if let Err(error) = (self.progress)(*self.done, None) {
            *self.stopped = Some(error);
            return Err(io::Error::other("Transfer stopped"));
        }
        Ok(count)
    }
}

/// Errors after which retrying the same transfer can succeed.
pub fn is_network(error: &io::Error) -> bool {
    use io::ErrorKind::*;
    matches!(
        error.kind(),
        TimedOut
            | ConnectionReset
            | ConnectionAborted
            | NotConnected
            | BrokenPipe
            | UnexpectedEof
            | NetworkDown
            | NetworkUnreachable
            | HostUnreachable
    )
}

fn names(side: Side<'_>, folder: &Path) -> io::Result<Vec<std::ffi::OsString>> {
    Ok(side
        .list(folder, &mut |_, _| Ok(()))?
        .into_iter()
        .map(|entry| entry.name)
        .collect())
}

impl Side<'_> {
    fn list(self, path: &Path, progress: &mut Progress<'_>) -> io::Result<Vec<Entry>> {
        match self {
            Side::Local => crate::local::Local.list(path, progress),
            Side::Remote(remote) => remote.list(path, progress),
        }
    }

    fn stat(self, path: &Path) -> io::Result<Entry> {
        match self {
            Side::Local => crate::local::Local.metadata(path, &mut |_, _| Ok(())),
            Side::Remote(remote) => remote.metadata(path, &mut |_, _| Ok(())),
        }
    }

    fn mkdir(self, path: &Path) -> io::Result<()> {
        match self {
            Side::Local => fs::create_dir(path),
            Side::Remote(remote) => remote.mkdir(path),
        }
    }

    fn remove(self, path: &Path) -> io::Result<()> {
        match self {
            Side::Local => fs::remove_file(path),
            Side::Remote(remote) => remote.delete(path),
        }
    }

    fn publish(self, part: &Path, target: &Path) -> io::Result<()> {
        match self {
            Side::Local => {
                File::open(part)?.sync_all()?;
                Ok(renameat_with(
                    CWD,
                    part,
                    CWD,
                    target,
                    RenameFlags::NOREPLACE,
                )?)
            }
            Side::Remote(remote) => remote.rename(part, target),
        }
    }

    /// Whether files are written under a hidden name and renamed without replacing. Otherwise
    /// they are created exclusively under their final name.
    fn stages(self) -> bool {
        match self {
            Side::Local => true,
            Side::Remote(remote) => remote.stages(),
        }
    }

    /// Whether a part file can be continued at its current length.
    fn appends(self) -> bool {
        match self {
            Side::Local => true,
            Side::Remote(remote) => remote.appends(),
        }
    }

    fn read_from(
        self,
        path: &Path,
        offset: u64,
        read: &mut dyn FnMut(&mut dyn Read) -> io::Result<u64>,
    ) -> io::Result<u64> {
        match self {
            Side::Local => {
                let mut file = File::open(path)?;
                if !file.metadata()?.is_file() {
                    return Err(invalid(format!("{} is not a regular file", path.display())));
                }
                file.seek(SeekFrom::Start(offset))?;
                read(&mut file).map(|count| offset + count)
            }
            Side::Remote(remote) => remote.read_from(path, offset, read),
        }
    }

    /// Write the `length` bytes of `input` into `part` from `offset`, creating the part
    /// exclusively at offset 0. Returns the bytes written by this call.
    fn write_part(
        self,
        part: &Path,
        offset: u64,
        length: u64,
        input: &mut dyn Read,
    ) -> io::Result<u64> {
        match self {
            Side::Local => {
                let mut file = if offset == 0 {
                    OpenOptions::new().write(true).create_new(true).open(part)?
                } else {
                    let file = OpenOptions::new().write(true).open(part)?;
                    file.set_len(offset)?;
                    file
                };
                file.seek(SeekFrom::Start(offset))?;
                let count = io::copy(input, &mut file)?;
                file.flush()?;
                Ok(count)
            }
            Side::Remote(remote) => remote.write_part(part, offset, length, input),
        }
    }
}
