use crate::vfs::{Backend, Capabilities, Entry, Progress, invalid};
use rustix::fs::{CWD, Dir, Mode, OFlags, RenameFlags, openat, renameat_with};
use std::{
    cell::Cell,
    collections::{BTreeMap, HashSet},
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Read, Write},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf},
    time::{Duration, SystemTime},
};
use zip::{
    CompressionMethod, ZipReadOptions, unstable::read::ZipIterable, write::SimpleFileOptions,
};

const MAX_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 100_000;
const MAX_HEADER_BYTES: u64 = 4 * 1024 * 1024;
const MAX_DEPTH: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Zip,
    Tar,
    TarGz,
    TarXz,
    TarZst,
}

impl Format {
    pub fn detect(path: &Path) -> Option<Self> {
        let name = path.file_name()?.as_bytes().to_ascii_lowercase();
        [
            (b".zip".as_slice(), Self::Zip),
            (b".tar", Self::Tar),
            (b".tar.gz", Self::TarGz),
            (b".tgz", Self::TarGz),
            (b".tar.xz", Self::TarXz),
            (b".txz", Self::TarXz),
            (b".tar.zst", Self::TarZst),
            (b".tzst", Self::TarZst),
        ]
        .into_iter()
        .find_map(|(suffix, format)| name.ends_with(suffix).then_some(format))
    }
}

pub struct Archive {
    pub file: PathBuf,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Directory,
    Link,
    Other,
}

#[derive(Clone)]
struct Member {
    path: PathBuf,
    kind: Kind,
    size: u64,
    modified: Option<SystemTime>,
}

pub struct Index {
    members: Vec<Member>,
    bytes: usize,
}

impl Index {
    pub fn weight(&self) -> usize {
        self.bytes + self.members.capacity() * std::mem::size_of::<Member>()
    }

    pub fn list(&self, path: &Path) -> io::Result<Vec<Entry>> {
        let path = listing_path(path)?;
        let start = self.members.partition_point(|member| member.path < path);
        let mut children = Children::new(&path);
        for member in self.members[start..]
            .iter()
            .take_while(|member| member.path.starts_with(&path))
        {
            children.add(member);
        }
        children.finish()
    }
}

struct Children<'a> {
    path: &'a Path,
    found: bool,
    rows: BTreeMap<std::ffi::OsString, Entry>,
}

fn listing_path(path: &Path) -> io::Result<PathBuf> {
    relative(path.strip_prefix("/").unwrap_or(path))
}

impl<'a> Children<'a> {
    fn new(path: &'a Path) -> Self {
        Self {
            path,
            found: path.as_os_str().is_empty(),
            rows: BTreeMap::new(),
        }
    }

    fn add(&mut self, member: &Member) {
        let Ok(tail) = member.path.strip_prefix(self.path) else {
            return;
        };
        let mut parts = tail.components();
        let Some(name) = parts.next() else {
            self.found |= member.kind == Kind::Directory;
            return;
        };
        self.found = true;
        let name = name.as_os_str().to_os_string();
        if parts.next().is_some() {
            self.rows.entry(name.clone()).or_insert(Entry {
                inode: None,
                name,
                directory: true,
                symlink: false,
                size: None,
                modified: None,
            });
        } else {
            self.rows.insert(
                name.clone(),
                Entry {
                    inode: None,
                    name,
                    directory: member.kind == Kind::Directory,
                    symlink: member.kind == Kind::Link,
                    size: (member.kind == Kind::File).then_some(member.size),
                    modified: member.modified,
                },
            );
        }
    }

    fn finish(self) -> io::Result<Vec<Entry>> {
        if self.found {
            Ok(self.rows.into_values().collect())
        } else {
            Err(io::Error::new(
                io::ErrorKind::NotFound,
                "Archive directory not found",
            ))
        }
    }
}

impl Backend for Archive {
    fn list(&self, path: &Path, progress: &mut Progress<'_>) -> io::Result<Vec<Entry>> {
        self.list_indexed(path, 0, progress)
            .map(|(entries, _)| entries)
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            download: true,
            ..Capabilities::default()
        }
    }

    fn download(&self, source: &Path, local: &Path, progress: &mut Progress<'_>) -> io::Result<()> {
        let path = listing_path(source)?;
        let stage = tempfile::NamedTempFile::new_in(output_parent(local)?)?;
        let mut found = false;
        self.scan(false, progress, |member| {
            if member.path != path {
                return Ok(None);
            }
            if found || member.kind != Kind::File {
                return Err(invalid("Expected one regular archive file"));
            }
            found = true;
            Ok(Some(stage.reopen()?))
        })?;
        if !found {
            return Err(io::ErrorKind::NotFound.into());
        }
        progress(0, None)?;
        stage.persist_noclobber(local)?;
        Ok(())
    }
}

impl Archive {
    pub fn list_indexed(
        &self,
        path: &Path,
        budget: usize,
        progress: &mut Progress<'_>,
    ) -> io::Result<(Vec<Entry>, Option<Index>)> {
        let path = listing_path(path)?;
        let mut children = Children::new(&path);
        let mut index = (budget > 0).then(|| Index {
            members: Vec::new(),
            bytes: 0,
        });
        self.scan(false, progress, |member| {
            children.add(member);
            if let Some(candidate) = index.as_mut() {
                candidate.bytes += member.path.capacity();
                candidate.members.push(member.clone());
                if candidate.weight() > budget {
                    index = None;
                }
            }
            Ok(None)
        })?;
        if let Some(index) = &mut index {
            index
                .members
                .sort_by(|left, right| left.path.cmp(&right.path));
        }
        Ok((children.finish()?, index))
    }

    pub fn verify(&self, progress: &mut Progress<'_>) -> io::Result<()> {
        self.scan(true, progress, |_| Ok(None))
    }

    /// Extract into a new directory, retaining the relative paths of selected members.
    pub fn extract(
        &self,
        selection: &[PathBuf],
        destination: &Path,
        progress: &mut Progress<'_>,
    ) -> io::Result<()> {
        let mut selection: BTreeMap<_, _> = selection
            .iter()
            .map(|path| relative(path).map(|path| (path, false)))
            .collect::<io::Result<_>>()?;
        let parent = output_parent(destination)?;
        let stage = tempfile::Builder::new()
            .prefix(".cortexio-")
            .tempdir_in(parent)?;
        let root = stage.path().join("contents");
        fs::create_dir(&root)?;
        self.scan(false, progress, |member| {
            let mut selected = selection.is_empty();
            for ancestor in member.path.ancestors() {
                if let Some(found) = selection.get_mut(ancestor) {
                    *found = true;
                    selected = true;
                }
            }
            if !selected {
                return Ok(None);
            }
            let target = root.join(&member.path);
            match member.kind {
                Kind::Directory => {
                    fs::create_dir_all(target)?;
                    Ok(None)
                }
                Kind::File => {
                    fs::create_dir_all(target.parent().unwrap())?;
                    Ok(Some(
                        OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(target)?,
                    ))
                }
                Kind::Link | Kind::Other => Err(invalid("Archive entry is a link or special file")),
            }
        })?;
        if selection.values().any(|found| !found) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "Selected archive entry not found",
            ));
        }
        progress(0, None)?;
        renameat_with(CWD, root, CWD, destination, RenameFlags::NOREPLACE)?;
        Ok(())
    }

    fn scan(
        &self,
        verify: bool,
        progress: &mut Progress<'_>,
        mut visit: impl FnMut(&Member) -> io::Result<Option<File>>,
    ) -> io::Result<()> {
        let format =
            Format::detect(&self.file).ok_or_else(|| invalid("Unsupported archive format"))?;
        let file = File::from(openat(
            CWD,
            &self.file,
            OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        if !file.metadata()?.is_file() {
            return Err(invalid("Archive must be a regular file"));
        }
        let mut meter = Meter {
            bytes: 0,
            entries: 0,
            progress,
        };
        meter.report()?;
        if format == Format::Zip {
            let mut zip = ZipIterable::try_new(BufReader::new(file), Default::default())?
                .enforce_header_consistency(true);
            if zip.len() > MAX_ENTRIES {
                return Err(invalid("Archive has too many entries"));
            }
            let entries = zip.files()?;
            while let Some(entry) = entries.next() {
                let entry = entry?;
                let kind = match entry.unix_mode().map(|mode| mode & 0o170000) {
                    Some(0o120000) => Kind::Link,
                    Some(0o040000) => Kind::Directory,
                    Some(0o100000 | 0) | None if entry.is_dir() => Kind::Directory,
                    Some(0o100000 | 0) | None => Kind::File,
                    _ => Kind::Other,
                };
                let path = relative(Path::new(entry.name()?.as_ref()))?;
                let member = Member {
                    path,
                    kind,
                    size: entry.size(),
                    modified: None,
                };
                meter.entry(&member)?;
                let output = visit(&member)?;
                if verify || output.is_some() {
                    let mut data =
                        entry.with_reader(entries.reader_mut(), ZipReadOptions::default())?;
                    meter.copy(&mut data, output, member.size)?;
                }
            }
            return Ok(());
        }

        let input: Box<dyn Read> = match format {
            Format::Tar => Box::new(BufReader::new(file)),
            Format::TarGz => Box::new(flate2::bufread::MultiGzDecoder::new(BufReader::new(file))),
            Format::TarXz => {
                let stream = xz2::stream::Stream::new_stream_decoder(
                    128 * 1024 * 1024,
                    xz2::stream::CONCATENATED,
                )
                .map_err(io::Error::other)?;
                Box::new(xz2::bufread::XzDecoder::new_stream(
                    BufReader::new(file),
                    stream,
                ))
            }
            Format::TarZst => {
                let mut decoder = zstd::stream::read::Decoder::new(file)?;
                decoder.window_log_max(27)?;
                Box::new(decoder)
            }
            Format::Zip => unreachable!(),
        };
        let header_budget = Cell::new(MAX_HEADER_BYTES);
        let mut tar = tar::Archive::new(TarInput {
            input,
            remaining: MAX_BYTES,
            header_budget: &header_budget,
        });
        {
            let mut entries = tar.entries()?;
            loop {
                // Between payloads the TAR reader may allocate for PAX, GNU names and sparse maps.
                header_budget.set(MAX_HEADER_BYTES);
                let Some(entry) = entries.next() else { break };
                let mut entry = entry?;
                header_budget.set(u64::MAX);
                let ty = entry.header().entry_type();
                if ty.is_pax_global_extensions() {
                    header_budget.set(MAX_HEADER_BYTES);
                    meter.entry_count()?;
                    let size = entry.size();
                    meter.copy(&mut entry, None, size)?;
                    continue;
                }
                let kind = if ty.is_dir() {
                    Kind::Directory
                } else if ty.is_file() {
                    Kind::File
                } else if ty.is_symlink() || ty.is_hard_link() {
                    Kind::Link
                } else {
                    Kind::Other
                };
                let member = Member {
                    path: relative(&entry.path()?)?,
                    kind,
                    size: entry.size(),
                    modified: entry.header().mtime().ok().and_then(|seconds| {
                        SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
                    }),
                };
                meter.entry(&member)?;
                let output = if member.path.as_os_str().is_empty() {
                    None
                } else {
                    visit(&member)?
                };
                meter.copy(&mut entry, output, member.size)?;
            }
        }
        header_budget.set(u64::MAX);
        let mut tail = tar.into_inner();
        let mut buffer = [0; 8192];
        tail.read_exact(&mut buffer[..512])?;
        let mut count = 512;
        while count != 0 {
            if buffer[..count].iter().any(|&byte| byte != 0) {
                return Err(invalid("Unexpected data after TAR end marker"));
            }
            meter.report()?;
            count = tail.read(&mut buffer)?;
        }
        Ok(())
    }
}

struct TarInput<'a> {
    input: Box<dyn Read>,
    remaining: u64,
    header_budget: &'a Cell<u64>,
}

impl Read for TarInput<'_> {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let header_budget = self.header_budget.get();
        let limit = self.remaining.min(header_budget).min(data.len() as u64) as usize;
        if limit == 0 && !data.is_empty() {
            if self.input.read(&mut [0])? == 0 {
                return Ok(0);
            }
            return Err(invalid(
                "TAR archive exceeds the expanded size or metadata limit",
            ));
        }
        let count = self.input.read(&mut data[..limit])?;
        self.remaining -= count as u64;
        self.header_budget.set(header_budget - count as u64);
        Ok(count)
    }
}

fn relative(path: &Path) -> io::Result<PathBuf> {
    let bytes = path.as_os_str().as_bytes();
    if bytes.len() > 4095 || bytes.contains(&0) || bytes.contains(&b'\\') {
        return Err(invalid("Invalid archive path"));
    }
    let mut clean = PathBuf::new();
    for (depth, part) in path.components().enumerate() {
        match part {
            Component::CurDir => continue,
            Component::Normal(name) if depth < MAX_DEPTH && name.len() <= 255 => {
                let name_bytes = name.as_bytes();
                if clean.as_os_str().is_empty()
                    && name_bytes.len() >= 2
                    && name_bytes[0].is_ascii_alphabetic()
                    && name_bytes[1] == b':'
                {
                    return Err(invalid("Invalid archive path"));
                }
                clean.push(name);
            }
            _ => return Err(invalid("Invalid archive path")),
        }
    }
    Ok(clean)
}

struct Meter<'a, 'p> {
    bytes: u64,
    entries: usize,
    progress: &'a mut Progress<'p>,
}

impl Meter<'_, '_> {
    fn report(&mut self) -> io::Result<()> {
        (self.progress)(self.bytes, None)
    }

    fn entry_count(&mut self) -> io::Result<()> {
        self.entries += 1;
        if self.entries > MAX_ENTRIES {
            return Err(invalid("Archive has too many entries"));
        }
        self.report()
    }

    fn entry(&mut self, member: &Member) -> io::Result<()> {
        if member.path.as_os_str().is_empty() && member.kind != Kind::Directory {
            return Err(invalid("Archive file name is missing"));
        }
        self.entry_count()
    }

    fn copy(&mut self, input: &mut dyn Read, output: Option<File>, size: u64) -> io::Result<()> {
        match output {
            Some(mut file) => {
                self.copy_to(input, &mut file, size)?;
                file.sync_all()
            }
            None => self.copy_to(input, &mut io::sink(), size),
        }
    }

    fn copy_to(
        &mut self,
        input: &mut dyn Read,
        output: &mut dyn Write,
        mut size: u64,
    ) -> io::Result<()> {
        if size > MAX_BYTES - self.bytes {
            return Err(invalid("Archive exceeds the expanded size limit"));
        }
        let mut buffer = [0; 64 * 1024];
        while size > 0 {
            let limit = size.min(buffer.len() as u64) as usize;
            let count = input.read(&mut buffer[..limit])?;
            if count == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "Archive member is truncated",
                ));
            }
            output.write_all(&buffer[..count])?;
            size -= count as u64;
            self.bytes += count as u64;
            self.report()?;
        }
        if input.read(&mut buffer[..1])? != 0 {
            return Err(invalid("Archive member exceeds its declared size"));
        }
        Ok(())
    }
}

fn output_parent(output: &Path) -> io::Result<&Path> {
    let parent = output
        .parent()
        .filter(|_| output.file_name().is_some())
        .ok_or_else(|| invalid("Output name is missing"))?;
    match fs::symlink_metadata(output) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Archive destination already exists",
            ));
        }
    }
    Ok(if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    })
}

pub fn create(
    output: &Path,
    sources: &[PathBuf],
    level: u32,
    progress: &mut Progress<'_>,
) -> io::Result<()> {
    let format = Format::detect(output).ok_or_else(|| invalid("Unsupported archive format"))?;
    if sources.is_empty() || level > 9 {
        return Err(invalid(
            "Select sources and a compression level from 0 to 9",
        ));
    }
    let parent = output_parent(output)?.canonicalize()?;
    for source in sources {
        if fs::symlink_metadata(source)?.is_dir() && parent.starts_with(source.canonicalize()?) {
            return Err(invalid(
                "Archive output cannot be inside a source directory",
            ));
        }
    }
    let mut stage = tempfile::Builder::new()
        .prefix(".cortexio-")
        .tempfile_in(parent)?;
    let staged = stage.as_file().metadata()?;
    let staged_identity = (staged.dev(), staged.ino());
    let mut meter = Meter {
        bytes: 0,
        entries: 0,
        progress,
    };
    meter.report()?;
    let file = stage.as_file_mut();
    match format {
        Format::Zip => {
            let mut zip = zip::ZipWriter::new(file);
            walk_sources(
                sources,
                staged_identity,
                &mut meter,
                |path, input, metadata, meter| {
                    let name = path
                        .to_str()
                        .ok_or_else(|| invalid("ZIP file names must be UTF-8"))?;
                    let options =
                        SimpleFileOptions::default().unix_permissions(metadata.mode() & 0o777);
                    if metadata.is_dir() {
                        zip.add_directory(name, options)?;
                    } else {
                        let options = if level == 0 {
                            options.compression_method(CompressionMethod::Stored)
                        } else {
                            options
                                .compression_method(CompressionMethod::Deflated)
                                .compression_level(Some(level.into()))
                        };
                        zip.start_file(
                            name,
                            options.large_file(metadata.len() >= u32::MAX.into()),
                        )?;
                        meter.copy_to(input, &mut zip, metadata.len())?;
                    }
                    Ok(())
                },
            )?;
            zip.finish()?;
        }
        Format::Tar => write_tar(file, sources, staged_identity, &mut meter)?,
        Format::TarGz => {
            let mut encoder = flate2::write::GzEncoder::new(file, flate2::Compression::new(level));
            write_tar(&mut encoder, sources, staged_identity, &mut meter)?;
            encoder.finish()?;
        }
        Format::TarXz => {
            let mut encoder = xz2::write::XzEncoder::new(file, level);
            write_tar(&mut encoder, sources, staged_identity, &mut meter)?;
            encoder.finish()?;
        }
        Format::TarZst => {
            let mut encoder = zstd::stream::write::Encoder::new(file, level as i32)?;
            encoder.include_checksum(true)?;
            write_tar(&mut encoder, sources, staged_identity, &mut meter)?;
            encoder.finish()?;
        }
    }
    meter.report()?;
    stage.as_file().sync_all()?;
    stage.persist_noclobber(output)?;
    Ok(())
}

fn write_tar(
    output: &mut dyn Write,
    sources: &[PathBuf],
    staged_identity: (u64, u64),
    meter: &mut Meter<'_, '_>,
) -> io::Result<()> {
    let mut tar = tar::Builder::new(output);
    walk_sources(
        sources,
        staged_identity,
        meter,
        |path, input, metadata, meter| {
            let mut header = tar::Header::new_gnu();
            header.set_metadata_in_mode(metadata, tar::HeaderMode::Deterministic);
            header.set_mode(metadata.mode() & 0o777);
            header.set_mtime(metadata.mtime().max(0) as u64);
            if metadata.is_dir() {
                tar.append_data(&mut header, path, io::empty())?;
            } else {
                let size = metadata.len();
                if size > MAX_BYTES - meter.bytes {
                    return Err(invalid("Archive exceeds the expanded size limit"));
                }
                let mut source = TarSource {
                    input,
                    remaining: size,
                    meter,
                    interrupted: None,
                };
                let result = tar.append_data(&mut header, path, &mut source);
                if let Some(error) = source.interrupted {
                    return Err(error);
                }
                result?;
            }
            Ok(())
        },
    )?;
    tar.finish()
}

struct TarSource<'a, 'm, 'p> {
    input: &'a mut File,
    remaining: u64,
    meter: &'a mut Meter<'m, 'p>,
    interrupted: Option<io::Error>,
}

impl Read for TarSource<'_, '_, '_> {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let limit = self.remaining.min(data.len() as u64) as usize;
        if limit == 0 {
            return Ok(0);
        }
        let count = self.input.read(&mut data[..limit])?;
        if count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Archive source changed during creation",
            ));
        }
        self.remaining -= count as u64;
        self.meter.bytes += count as u64;
        if let Err(error) = self.meter.report() {
            if error.kind() == io::ErrorKind::Interrupted {
                // The TAR builder retries interrupted reads.
                self.interrupted = Some(error);
                return Err(io::Error::other("Archive creation interrupted"));
            }
            return Err(error);
        }
        Ok(count)
    }
}

fn walk_sources(
    sources: &[PathBuf],
    staged_identity: (u64, u64),
    meter: &mut Meter<'_, '_>,
    mut add: impl FnMut(&Path, &mut File, &fs::Metadata, &mut Meter<'_, '_>) -> io::Result<()>,
) -> io::Result<()> {
    let mut names = HashSet::new();
    for source in sources {
        let name = source
            .file_name()
            .ok_or_else(|| invalid("Archive source name is missing"))?;
        if !names.insert(name) {
            return Err(invalid("Archive sources have duplicate names"));
        }
        let mut path = PathBuf::from(name);
        let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let input = File::from(openat(CWD, source, flags, Mode::empty())?);
        add_tree(input, &mut path, staged_identity, meter, &mut add)?;
    }
    Ok(())
}

fn add_tree(
    mut file: File,
    path: &mut PathBuf,
    staged_identity: (u64, u64),
    meter: &mut Meter<'_, '_>,
    add: &mut impl FnMut(&Path, &mut File, &fs::Metadata, &mut Meter<'_, '_>) -> io::Result<()>,
) -> io::Result<()> {
    let metadata = file.metadata()?;
    if (!metadata.is_file() && !metadata.is_dir())
        || (metadata.dev(), metadata.ino()) == staged_identity
    {
        return Err(invalid(
            "Archive sources must be regular files and directories outside the staging file",
        ));
    }
    relative(path)?;
    meter.entry_count()?;
    add(path, &mut file, &metadata, meter)?;
    if metadata.is_dir() {
        let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        for entry in Dir::read_from(&file)? {
            let entry = entry?;
            if [b".".as_slice(), b".."].contains(&entry.file_name().to_bytes()) {
                continue;
            }
            path.push(OsStr::from_bytes(entry.file_name().to_bytes()));
            let child = File::from(openat(&file, entry.file_name(), flags, Mode::empty())?);
            add_tree(child, path, staged_identity, meter, add)?;
            path.pop();
        }
    } else {
        let latest = file.metadata()?;
        if latest.len() != metadata.len() || latest.modified()? != metadata.modified()? {
            return Err(io::Error::other("Archive source changed during creation"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn member_validation_requires_relative_normal_paths() {
        assert!(relative(Path::new("/absolute")).is_err());
        assert!(relative(Path::new("folder/..")).is_err());
        assert_eq!(
            relative(Path::new("./folder/file")).unwrap(),
            Path::new("folder/file")
        );
    }
}
