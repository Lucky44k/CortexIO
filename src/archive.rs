use crate::vfs::{Backend, Capabilities, Entry, Progress, invalid};
use rustix::fs::{CWD, Dir, Mode, OFlags, RenameFlags, openat, renameat_with};
use std::{
    cell::Cell,
    collections::{BTreeMap, HashSet, VecDeque},
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Read, Write},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, SystemTime},
};
use zip::{
    AesMode, CompressionMethod, ZipReadOptions, result::ZipError, unstable::read::ZipIterable,
    write::SimpleFileOptions,
};

const MAX_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 100_000;
const MAX_HEADER_BYTES: u64 = 4 * 1024 * 1024;
const MAX_DEPTH: usize = 128;
/// Upper bound for decoder dictionaries and models, in KiB.
const MAX_DECODER_KIB: usize = 256 * 1024;
const GZIP_CHUNK: usize = 1024 * 1024;
/// Prefix of the error for a missing or wrong password; the interface asks again on it.
pub const PASSWORD_ERROR: &str =
    "Password: the archive is encrypted and the password is missing or incorrect";

fn password_error() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, PASSWORD_ERROR)
}

fn zip_error(error: ZipError) -> io::Error {
    match error {
        ZipError::InvalidPassword => password_error(),
        ZipError::UnsupportedArchive(message) if message == ZipError::PASSWORD_REQUIRED => {
            password_error()
        }
        error => error.into(),
    }
}

fn seven_error(error: sevenz_rust2::Error) -> io::Error {
    match error {
        sevenz_rust2::Error::PasswordRequired | sevenz_rust2::Error::MaybeBadPassword(_) => {
            password_error()
        }
        sevenz_rust2::Error::Io(error, _) => error,
        error => io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Invalid 7z archive: {error}"),
        ),
    }
}

/// Worker threads for compression, bounded so that large dictionaries stay within memory.
fn threads(limit: usize) -> usize {
    std::thread::available_parallelism()
        .map_or(1, |count| count.get())
        .min(limit)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Zip,
    SevenZip,
    Tar,
    TarGz,
    TarXz,
    TarZst,
}

const SUFFIXES: [(&[u8], Format); 9] = [
    (b".zip", Format::Zip),
    (b".7z", Format::SevenZip),
    (b".tar", Format::Tar),
    (b".tar.gz", Format::TarGz),
    (b".tgz", Format::TarGz),
    (b".tar.xz", Format::TarXz),
    (b".txz", Format::TarXz),
    (b".tar.zst", Format::TarZst),
    (b".tzst", Format::TarZst),
];

impl Format {
    pub fn detect(path: &Path) -> Option<Self> {
        Self::split(path).map(|(_, format)| format)
    }

    /// The file name without its archive suffix, used to name an extraction folder.
    pub fn stem(path: &Path) -> Option<&OsStr> {
        Self::split(path).map(|(stem, _)| stem)
    }

    fn split(path: &Path) -> Option<(&OsStr, Self)> {
        let name = path.file_name()?.as_bytes();
        let lower = name.to_ascii_lowercase();
        SUFFIXES.into_iter().find_map(|(suffix, format)| {
            (lower.ends_with(suffix) && lower.len() > suffix.len()).then(|| {
                (
                    OsStr::from_bytes(&name[..name.len() - suffix.len()]),
                    format,
                )
            })
        })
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

    /// A compact binary form for the on-disk cache. Listing never takes a password, so an
    /// index only ever holds names that the archive shows without one.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.bytes + self.members.len() * 26 + 4);
        out.extend_from_slice(&(self.members.len() as u32).to_le_bytes());
        for member in &self.members {
            let path = member.path.as_os_str().as_bytes();
            out.push(member.kind as u8);
            out.extend_from_slice(&member.size.to_le_bytes());
            let modified = member
                .modified
                .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok());
            out.extend_from_slice(
                &modified
                    .map_or(u64::MAX, |time| time.as_secs())
                    .to_le_bytes(),
            );
            out.extend_from_slice(&modified.map_or(0, |time| time.subsec_nanos()).to_le_bytes());
            out.extend_from_slice(&(path.len() as u32).to_le_bytes());
            out.extend_from_slice(path);
        }
        out
    }

    pub fn decode(mut data: &[u8]) -> io::Result<Self> {
        fn take<'a>(data: &mut &'a [u8], count: usize) -> io::Result<&'a [u8]> {
            let (head, tail) = data
                .split_at_checked(count)
                .ok_or_else(|| invalid("Truncated archive index"))?;
            *data = tail;
            Ok(head)
        }
        fn number<const N: usize>(data: &mut &[u8]) -> io::Result<[u8; N]> {
            Ok(take(data, N)?.try_into().expect("exact length"))
        }
        let count = u32::from_le_bytes(number(&mut data)?) as usize;
        if count > MAX_ENTRIES {
            return Err(invalid("Archive index is too large"));
        }
        let mut index = Self {
            members: Vec::with_capacity(count),
            bytes: 0,
        };
        for _ in 0..count {
            let kind = match take(&mut data, 1)?[0] {
                0 => Kind::File,
                1 => Kind::Directory,
                2 => Kind::Link,
                3 => Kind::Other,
                _ => return Err(invalid("Invalid archive index")),
            };
            let size = u64::from_le_bytes(number(&mut data)?);
            let seconds = u64::from_le_bytes(number(&mut data)?);
            let nanos = u32::from_le_bytes(number(&mut data)?);
            let length = u32::from_le_bytes(number(&mut data)?) as usize;
            let path = PathBuf::from(OsStr::from_bytes(take(&mut data, length)?));
            let path = relative(&path)?;
            if index.members.last().is_some_and(|last| last.path > path) {
                return Err(invalid("Archive index is not sorted"));
            }
            index.bytes += path.capacity();
            index.members.push(Member {
                path,
                kind,
                size,
                modified: (seconds != u64::MAX).then(|| {
                    SystemTime::UNIX_EPOCH + Duration::new(seconds, nanos.min(999_999_999))
                }),
            });
        }
        if !data.is_empty() {
            return Err(invalid("Invalid archive index"));
        }
        Ok(index)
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
        self.scan(false, true, None, progress, |member| {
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
        self.scan(false, false, None, progress, |member| {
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
        self.scan(true, true, None, progress, |_| Ok(None))
    }

    /// Extract into a new directory, retaining the relative paths of selected members.
    pub fn extract(
        &self,
        selection: &[PathBuf],
        destination: &Path,
        password: Option<&str>,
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
        self.scan(false, true, password, progress, |member| {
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
        // One flush for the whole tree instead of one per extracted file.
        crate::local::flush(&root)?;
        renameat_with(CWD, root, CWD, destination, RenameFlags::NOREPLACE)?;
        Ok(())
    }

    /// `read` decodes member data, which extraction, download and verification need.
    fn scan(
        &self,
        verify: bool,
        read: bool,
        password: Option<&str>,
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
                    let options = ZipReadOptions::default().password(password.map(str::as_bytes));
                    let mut data = entry
                        .with_reader(entries.reader_mut(), options)
                        .map_err(zip_error)?;
                    meter.copy(&mut data, output, member.size)?;
                }
            }
            return Ok(());
        }
        if format == Format::SevenZip {
            return scan_seven(file, read, password, &mut meter, visit);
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
            Format::Zip | Format::SevenZip => unreachable!(),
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

/// Without `read`, only the metadata is visited, so a listing does not decompress the contents.
fn scan_seven(
    file: File,
    read: bool,
    password: Option<&str>,
    meter: &mut Meter<'_, '_>,
    mut visit: impl FnMut(&Member) -> io::Result<Option<File>>,
) -> io::Result<()> {
    let password = password.map_or_else(sevenz_rust2::Password::empty, Into::into);
    let mut reader = sevenz_rust2::ArchiveReader::new_with_memory_limit(
        BufReader::new(file),
        password,
        MAX_DECODER_KIB,
    )
    .map_err(seven_error)?;
    if reader.archive().files.len() > MAX_ENTRIES {
        return Err(invalid("Archive has too many entries"));
    }
    if !read {
        for entry in &reader.archive().files {
            let member = seven_member(entry)?;
            meter.entry(&member)?;
            visit(&member)?;
        }
        return Ok(());
    }
    reader.set_thread_count(threads(8) as u32);
    let mut failure = None;
    // Every member passes through the meter, so limits and cancellation also apply to data
    // that is only decoded to reach later members.
    let result = reader.for_each_entries(|entry, data| {
        let mut copy = || -> io::Result<()> {
            let member = seven_member(entry)?;
            meter.entry(&member)?;
            let output = visit(&member)?;
            meter.copy(data, output, member.size)
        };
        copy().map(|_| true).map_err(|error| {
            failure = Some(error);
            sevenz_rust2::Error::from(io::Error::other("Archive scan stopped"))
        })
    });
    if let Some(error) = failure {
        return Err(error);
    }
    result.map_err(seven_error)
}

fn seven_member(entry: &sevenz_rust2::ArchiveEntry) -> io::Result<Member> {
    // 7-Zip on Unix stores st_mode in the high 16 bits, flagged by 0x8000.
    let mode = (entry.has_windows_attributes && entry.windows_attributes & 0x8000 != 0)
        .then_some((entry.windows_attributes >> 16) & 0o170000);
    let kind = match mode {
        _ if entry.is_anti_item => Kind::Other,
        Some(0o120000) => Kind::Link,
        Some(0o040000) => Kind::Directory,
        _ if entry.is_directory => Kind::Directory,
        Some(0o100000 | 0) | None => Kind::File,
        _ => Kind::Other,
    };
    Ok(Member {
        path: relative(Path::new(entry.name()))?,
        kind,
        size: entry.size(),
        modified: entry
            .has_last_modified_date
            .then(|| entry.last_modified_date.into()),
    })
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
            Some(mut file) => self.copy_to(input, &mut file, size),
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

/// Create an archive. A password encrypts 7z contents and names with AES-256, and ZIP
/// contents with AES-256 while ZIP names stay visible. Other formats cannot be encrypted.
pub fn create(
    output: &Path,
    sources: &[PathBuf],
    level: u32,
    password: Option<&str>,
    progress: &mut Progress<'_>,
) -> io::Result<()> {
    let format = Format::detect(output).ok_or_else(|| invalid("Unsupported archive format"))?;
    if sources.is_empty() || level > 9 {
        return Err(invalid(
            "Select sources and a compression level from 0 to 9",
        ));
    }
    if password.is_some_and(str::is_empty)
        || (password.is_some() && !matches!(format, Format::Zip | Format::SevenZip))
    {
        return Err(invalid(
            "Only 7z and ZIP archives can be encrypted with a non-empty password",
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
                        let options = match password {
                            Some(password) => {
                                options.with_aes_encryption(AesMode::Aes256, password)
                            }
                            None => options,
                        };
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
        Format::SevenZip => {
            write_seven(file, sources, level, password, staged_identity, &mut meter)?
        }
        Format::TarGz => {
            let mut encoder = ParallelGz::new(file, level, threads(16));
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
            encoder.multithread(threads(16) as u32)?;
            write_tar(&mut encoder, sources, staged_identity, &mut meter)?;
            encoder.finish()?;
        }
    }
    meter.report()?;
    stage.as_file().sync_all()?;
    stage.persist_noclobber(output)?;
    Ok(())
}

fn write_seven(
    file: &mut File,
    sources: &[PathBuf],
    level: u32,
    password: Option<&str>,
    staged_identity: (u64, u64),
    meter: &mut Meter<'_, '_>,
) -> io::Result<()> {
    use sevenz_rust2::encoder_options::{AesEncoderOptions, Lzma2Options};
    // LZMA2 encoder memory per thread grows with the dictionary of the level.
    let workers = threads(match level {
        0..=6 => 8,
        7 => 4,
        8 => 2,
        _ => 1,
    });
    let mut writer = sevenz_rust2::ArchiveWriter::new(file).map_err(seven_error)?;
    let lzma2 = Lzma2Options::from_level_mt(level, workers as u32, 4 * 1024 * 1024).into();
    writer.set_content_methods(match password {
        Some(password) => vec![AesEncoderOptions::new(password.into()).into(), lzma2],
        None => vec![lzma2],
    });
    writer.set_encrypt_header(password.is_some());
    walk_sources(
        sources,
        staged_identity,
        meter,
        |path, input, metadata, meter| {
            let name = path
                .to_str()
                .ok_or_else(|| invalid("7z file names must be UTF-8"))?;
            let mut entry = if metadata.is_dir() {
                sevenz_rust2::ArchiveEntry::new_directory(name)
            } else {
                sevenz_rust2::ArchiveEntry::new_file(name)
            };
            entry.has_windows_attributes = true;
            entry.windows_attributes = (if metadata.is_dir() { 0x10 } else { 0x20 })
                | 0x8000
                | ((metadata.mode() & 0xffff) << 16);
            if let Ok(modified) = sevenz_rust2::NtTime::try_from(metadata.modified()?) {
                entry.last_modified_date = modified;
                entry.has_last_modified_date = true;
            }
            if metadata.is_dir() {
                writer
                    .push_archive_entry::<&[u8]>(entry, None)
                    .map_err(seven_error)?;
                return Ok(());
            }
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
            let result = writer.push_archive_entry(entry, Some(&mut source));
            if let Some(error) = source.interrupted {
                return Err(error);
            }
            result.map_err(seven_error)?;
            Ok(())
        },
    )?;
    writer.finish()?;
    Ok(())
}

type GzJob = (Vec<u8>, mpsc::SyncSender<io::Result<Vec<u8>>>);

/// Gzip compression on worker threads. Each chunk becomes an independent gzip member, which
/// standard gzip readers decode as one stream. At most two chunks per worker are in flight.
struct ParallelGz<W: Write> {
    output: W,
    chunk: Vec<u8>,
    jobs: Option<mpsc::SyncSender<GzJob>>,
    pending: VecDeque<mpsc::Receiver<io::Result<Vec<u8>>>>,
    workers: usize,
}

impl<W: Write> ParallelGz<W> {
    fn new(output: W, level: u32, workers: usize) -> Self {
        let (jobs, queue) = mpsc::sync_channel::<GzJob>(workers);
        let queue = Arc::new(Mutex::new(queue));
        for _ in 0..workers {
            let queue = queue.clone();
            std::thread::spawn(move || {
                loop {
                    let job = queue.lock().map(|queue| queue.recv());
                    let Ok(Ok((data, result))) = job else { break };
                    let mut encoder =
                        flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(level));
                    let _ = result.send(encoder.write_all(&data).and_then(|_| encoder.finish()));
                }
            });
        }
        Self {
            output,
            chunk: Vec::with_capacity(GZIP_CHUNK),
            jobs: Some(jobs),
            pending: VecDeque::new(),
            workers,
        }
    }

    fn submit(&mut self) -> io::Result<()> {
        if self.pending.len() >= self.workers * 2 {
            self.collect()?;
        }
        let (result, receiver) = mpsc::sync_channel(1);
        let data = std::mem::replace(&mut self.chunk, Vec::with_capacity(GZIP_CHUNK));
        self.jobs
            .as_ref()
            .ok_or_else(|| io::Error::other("Compression finished"))?
            .send((data, result))
            .map_err(|_| io::Error::other("Compression worker stopped"))?;
        self.pending.push_back(receiver);
        Ok(())
    }

    fn collect(&mut self) -> io::Result<()> {
        let receiver = self.pending.pop_front().expect("pending chunk");
        let member = receiver
            .recv()
            .map_err(|_| io::Error::other("Compression worker stopped"))??;
        self.output.write_all(&member)
    }

    fn finish(mut self) -> io::Result<W> {
        if !self.chunk.is_empty() || self.pending.is_empty() {
            self.submit()?;
        }
        self.jobs = None;
        while !self.pending.is_empty() {
            self.collect()?;
        }
        Ok(self.output)
    }
}

impl<W: Write> Write for ParallelGz<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let count = data.len().min(GZIP_CHUNK - self.chunk.len());
        self.chunk.extend_from_slice(&data[..count]);
        if self.chunk.len() == GZIP_CHUNK {
            self.submit()?;
        }
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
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
