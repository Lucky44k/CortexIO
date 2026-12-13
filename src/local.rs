use crate::vfs::{Backend, Capabilities, Entry, Progress, invalid};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{DirEntryExt, MetadataExt, PermissionsExt, symlink},
    },
    path::{Component, Path, PathBuf},
};

pub struct Local;

impl Backend for Local {
    fn list(&self, path: &Path, progress: &mut Progress<'_>) -> io::Result<Vec<Entry>> {
        list(path, false, progress)
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            download: false,
            upload: false,
            mkdir: true,
            rename: true,
            delete: true,
        }
    }

    fn metadata(&self, path: &Path, progress: &mut Progress<'_>) -> io::Result<Entry> {
        progress(0, None)?;
        let metadata = fs::symlink_metadata(path)?;
        Ok(Entry {
            name: path.file_name().unwrap_or(path.as_os_str()).to_os_string(),
            inode: Some(metadata.ino()),
            directory: metadata.is_dir(),
            symlink: metadata.is_symlink(),
            size: (!metadata.is_dir()).then_some(metadata.len()),
            modified: metadata.modified().ok(),
        })
    }

    fn mkdir(&self, path: &Path) -> io::Result<()> {
        fs::create_dir(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        rename(from, to)
    }

    fn delete(&self, path: &Path, progress: &mut Progress<'_>) -> io::Result<()> {
        remove_checked(path, None, progress)
    }
}

pub fn list(path: &Path, metadata: bool, progress: &mut Progress<'_>) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for item in fs::read_dir(path)? {
        progress(entries.len() as u64, None)?;
        let item = item?;
        let kind = item.file_type()?;
        let directory = kind.is_dir() || (kind.is_symlink() && item.path().is_dir());
        let meta = metadata.then(|| item.metadata().ok()).flatten();
        entries.push(Entry {
            name: item.file_name(),
            inode: Some(item.ino()),
            directory,
            symlink: kind.is_symlink(),
            size: meta.as_ref().filter(|_| !directory).map(fs::Metadata::len),
            modified: meta.and_then(|m| m.modified().ok()),
        });
    }
    Ok(entries)
}

pub fn child(parent: &Path, name: &OsStr) -> io::Result<PathBuf> {
    let mut parts = Path::new(name).components();
    if let (Some(Component::Normal(part)), None) = (parts.next(), parts.next())
        && part == name
        && !name.as_bytes().contains(&0)
    {
        return Ok(parent.join(part));
    }
    Err(invalid("Enter a single file or folder name"))
}

pub fn touch(path: &Path) -> io::Result<()> {
    OpenOptions::new().write(true).create_new(true).open(path)?;
    Ok(())
}

pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE)?;
    Ok(())
}

pub fn remove(path: &Path) -> io::Result<()> {
    remove_checked(path, None, &mut |_, _| Ok(()))
}

/// Delete beneath a pinned parent. Refuse mount boundaries, including bind mounts.
pub fn remove_checked(
    path: &Path,
    inode: Option<u64>,
    progress: &mut Progress<'_>,
) -> io::Result<()> {
    use rustix::fs::{Mode, OFlags, open};
    let name = path
        .file_name()
        .ok_or_else(|| invalid("Select an item before deleting"))?;
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = open(parent, OFlags::PATH | OFlags::DIRECTORY, Mode::empty())?;
    remove_at(&parent, name, inode, 0, progress)
}

fn remove_at(
    parent: &rustix::fd::OwnedFd,
    name: &OsStr,
    expected: Option<u64>,
    depth: usize,
    progress: &mut Progress<'_>,
) -> io::Result<()> {
    use rustix::fs::{
        AtFlags, Dir, FileType, Mode, OFlags, ResolveFlags, fstat, openat2, statat, unlinkat,
    };
    progress(0, None)?;
    if depth > 256 {
        return Err(invalid("Directory nesting exceeds the deletion limit"));
    }
    let current = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
    if expected.is_some_and(|inode| inode != current.st_ino) {
        return Err(io::Error::other(
            "An item changed since it was selected. Refresh and retry.",
        ));
    }
    let flags = if FileType::from_raw_mode(current.st_mode) == FileType::Directory {
        let directory = openat2(
            parent,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY,
            Mode::empty(),
            ResolveFlags::NO_XDEV | ResolveFlags::NO_SYMLINKS,
        )
        .map_err(|error| {
            if error == rustix::io::Errno::XDEV {
                io::Error::other("Refusing to delete across a mount boundary")
            } else {
                error.into()
            }
        })?;
        let opened = fstat(&directory)?;
        if opened.st_ino != current.st_ino || opened.st_dev != current.st_dev {
            return Err(io::Error::other("Directory changed while opening it"));
        }
        let mut entries = Dir::read_from(&directory)?;
        while let Some(entry) = entries.read() {
            let entry = entry?;
            let name = entry.file_name().to_bytes();
            if name != b"." && name != b".." {
                remove_at(
                    &directory,
                    OsStr::from_bytes(name),
                    Some(entry.ino()),
                    depth + 1,
                    progress,
                )?;
            }
        }
        AtFlags::REMOVEDIR
    } else {
        AtFlags::empty()
    };
    let latest = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
    if current.st_ino != latest.st_ino || current.st_dev != latest.st_dev {
        return Err(io::Error::other("An item changed during deletion"));
    }
    unlinkat(parent, name, flags)?;
    Ok(())
}

pub fn chmod(path: &Path, mode: u32) -> io::Result<()> {
    let file = rustix::fs::open(
        path,
        rustix::fs::OFlags::PATH | rustix::fs::OFlags::NOFOLLOW,
        rustix::fs::Mode::empty(),
    )?;
    // Change the pinned inode. Following procfs here is safe only after excluding links.
    let metadata = rustix::fs::fstat(&file)?;
    if rustix::fs::FileType::from_raw_mode(metadata.st_mode) == rustix::fs::FileType::Symlink {
        return Err(invalid("Permissions on symbolic links cannot be changed"));
    }
    fs::set_permissions(
        format!("/proc/self/fd/{}", std::os::fd::AsRawFd::as_raw_fd(&file)),
        fs::Permissions::from_mode(mode),
    )?;
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    Stop,
    Skip,
    KeepBoth,
}

pub fn transfer(
    sources: &[PathBuf],
    destination: &Path,
    moving: bool,
    conflict: Conflict,
    progress: &mut Progress<'_>,
) -> io::Result<()> {
    let destination = destination.canonicalize()?;
    let mut plan = Vec::new();
    let mut total = 0u64;
    let mut precise = true;
    for source in sources {
        progress(0, None)?;
        let name = source
            .file_name()
            .ok_or_else(|| invalid("Source has no file name"))?;
        let metadata = fs::symlink_metadata(source)?;
        if metadata.is_dir() && destination.starts_with(source.canonicalize()?) {
            return Err(invalid("A directory cannot be transferred into itself"));
        }
        let target = destination.join(name);
        let target = if present(&target)? || plan.iter().any(|(_, planned)| planned == &target) {
            match conflict {
                Conflict::Stop => {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!("Conflict: {}", target.display()),
                    ));
                }
                Conflict::Skip => continue,
                Conflict::KeepBoth => {
                    let mut copy = 2;
                    loop {
                        let candidate = copy_name(&target, copy)?;
                        if !present(&candidate)?
                            && !plan.iter().any(|(_, planned)| planned == &candidate)
                        {
                            break candidate;
                        }
                        copy += 1;
                    }
                }
            }
        } else {
            target
        };
        precise &= !metadata.is_dir();
        total = total.saturating_add(if metadata.is_file() {
            metadata.len()
        } else {
            0
        });
        plan.push((source, target));
    }
    let mut done = 0;
    let published = |result: io::Result<()>, target: &Path| {
        result.map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                io::Error::new(
                    error.kind(),
                    format!("Destination appeared during transfer: {}", target.display()),
                )
            } else {
                error
            }
        })
    };
    if moving {
        for (source, target) in plan {
            progress(done, precise.then_some(total))?;
            published(
                rename(source, &target).map_err(|error| {
                    if error.raw_os_error() == Some(rustix::io::Errno::XDEV.raw_os_error()) {
                        io::Error::other("Move crosses filesystems. Copy first, verify the destination, then remove the source.")
                    } else {
                        error
                    }
                }),
                &target,
            )?;
        }
        return Ok(());
    }
    // Copy everything into stages, flush once, then publish: one sync instead of one per file.
    let mut staged = Vec::new();
    let result = (|| {
        for (source, target) in plan {
            let stage = tempfile::Builder::new()
                .prefix(".cortexio-")
                .tempdir_in(&destination)?;
            let item = stage.path().join("item");
            staged.push((stage, item, target));
            let (_, item, _) = staged.last().expect("staged item");
            copy_tree(source, item, &mut done, precise.then_some(total), progress)?;
        }
        progress(done, precise.then_some(total))?;
        if !staged.is_empty() {
            flush(&destination)?;
        }
        for (_, item, target) in &staged {
            progress(done, precise.then_some(total))?;
            published(rename(item, target), target)?;
        }
        Ok(())
    })();
    if result.is_err() {
        for (_, item, _) in &staged {
            allow_stage_cleanup(item);
        }
    }
    result
}

fn allow_stage_cleanup(path: &Path) {
    if fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
        for child in fs::read_dir(path).into_iter().flatten().flatten() {
            allow_stage_cleanup(&child.path());
        }
    }
}

fn present(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn copy_name(target: &Path, number: usize) -> io::Result<PathBuf> {
    let stem = target
        .file_stem()
        .ok_or_else(|| invalid("Missing file name"))?;
    let mut name = stem.as_bytes().to_vec();
    name.extend_from_slice(format!(" ({number})").as_bytes());
    if let Some(ext) = target.extension() {
        name.push(b'.');
        name.extend_from_slice(ext.as_bytes());
    }
    Ok(target.with_file_name(OsString::from_vec(name)))
}

fn copy_tree(
    source: &Path,
    target: &Path,
    done: &mut u64,
    total: Option<u64>,
    progress: &mut Progress<'_>,
) -> io::Result<()> {
    use rustix::fs::{Mode, OFlags, open};
    progress(*done, total)?;
    let metadata = fs::symlink_metadata(source)?;
    if metadata.is_symlink() {
        return symlink(fs::read_link(source)?, target);
    }
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    if metadata.is_dir() {
        let directory = open(source, flags | OFlags::DIRECTORY, Mode::empty())?;
        let stable = PathBuf::from(format!(
            "/proc/self/fd/{}",
            std::os::fd::AsRawFd::as_raw_fd(&directory)
        ));
        fs::create_dir(target)?;
        for entry in fs::read_dir(&stable)? {
            let entry = entry?;
            copy_tree(
                &entry.path(),
                &target.join(entry.file_name()),
                done,
                total,
                progress,
            )?;
        }
        fs::set_permissions(target, fs::Permissions::from_mode(metadata.mode() & 0o777))?;
        return Ok(());
    }
    if !metadata.is_file() {
        return Err(invalid(
            "Only regular files, directories and symbolic links can be copied",
        ));
    }
    let mut input = File::from(open(source, flags, Mode::empty())?);
    let opened = input.metadata()?;
    if !opened.is_file() || opened.ino() != metadata.ino() || opened.dev() != metadata.dev() {
        return Err(io::Error::other("The source changed during the copy"));
    }
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)?;
    copy_data(&mut input, &mut output, opened.len(), done, total, progress)?;
    let after = input.metadata()?;
    if opened.len() != after.len()
        || opened.modified()? != after.modified()?
        || output.metadata()?.len() != opened.len()
    {
        return Err(io::Error::other("The source changed during the copy"));
    }
    output.set_permissions(fs::Permissions::from_mode(opened.mode() & 0o777))?;
    output.set_times(fs::FileTimes::new().set_modified(opened.modified()?))?;
    Ok(())
}

/// Share the extents where the filesystem can (btrfs, XFS), else copy inside the kernel, else
/// through a buffer. The output is new and empty, so a failed clone leaves nothing to undo.
fn copy_data(
    input: &mut File,
    output: &mut File,
    length: u64,
    done: &mut u64,
    total: Option<u64>,
    progress: &mut Progress<'_>,
) -> io::Result<()> {
    use rustix::{
        fs::{copy_file_range, ioctl_ficlone},
        io::Errno,
    };
    progress(*done, total)?;
    if length > 0 && ioctl_ficlone(&*output, &*input).is_ok() {
        *done += length;
        return Ok(());
    }
    loop {
        progress(*done, total)?;
        match copy_file_range(&*input, None, &*output, None, 16 * 1024 * 1024) {
            Ok(0) => break,
            Ok(count) => *done += count as u64,
            Err(Errno::XDEV | Errno::OPNOTSUPP | Errno::INVAL | Errno::NOSYS) => break,
            Err(error) => return Err(error.into()),
        }
    }
    // Both files sit at the same offset, so the buffer continues where the kernel stopped;
    // some filesystems end copy_file_range early or refuse it.
    stream(input, output, done, total, progress)
}

/// Flush the filesystem holding `path`, so that staged files are on disk before publication.
pub fn flush(path: &Path) -> io::Result<()> {
    rustix::fs::syncfs(File::open(path)?)?;
    Ok(())
}

pub fn stream(
    input: &mut impl Read,
    output: &mut impl Write,
    done: &mut u64,
    total: Option<u64>,
    progress: &mut Progress<'_>,
) -> io::Result<()> {
    let mut buffer = vec![0; 128 * 1024];
    loop {
        progress(*done, total)?;
        let count = input.read(&mut buffer)?;
        if count == 0 {
            return Ok(());
        }
        output.write_all(&buffer[..count])?;
        *done += count as u64;
    }
}
