use crate::vfs::{Backend, Capabilities, Entry, Progress, invalid};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, percent_encode};
use reqwest::{
    Method, StatusCode,
    blocking::{Body, Client, RequestBuilder, Response},
};
use roxmltree::{Document, Node};
use serde::{Deserialize, Serialize};
use ssh2::{
    CheckResult, ErrorCode, KnownHostFileKind, OpenFlags, OpenType, RenameFlags, Session, Sftp,
};
use std::{
    ffi::OsString,
    fs::{self, File},
    hash::{BuildHasher, Hasher, RandomState},
    io::{self, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{SyncSender, sync_channel},
    thread,
    time::{Duration, UNIX_EPOCH},
};
use tempfile::NamedTempFile;
use url::Url;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const IO_TIMEOUT: Duration = Duration::from_secs(30);
const URL_NAME: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');
const DAV_XML_LIMIT: u64 = 16 * 1024 * 1024;
const DAV_PROPS: &str = "<propfind xmlns=\"DAV:\"><prop><resourcetype/><getcontentlength/><getlastmodified/></prop></propfind>";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Connection {
    pub name: String,
    pub endpoint: String,
    pub username: String,
}

pub struct Remote(Transport);

enum Transport {
    Sftp { client: Sftp, root: PathBuf },
    Dav(Dav),
}

struct Dav {
    client: Client,
    root: Url,
    username: String,
    password: Option<String>,
}

impl Connection {
    pub fn connect(&self, progress: &mut Progress<'_>) -> io::Result<Remote> {
        let endpoint = self.url()?;
        progress(0, None)?;
        let transport = match endpoint.scheme() {
            "sftp" => self.connect_sftp(endpoint)?,
            _ => self.connect_dav(endpoint, progress)?,
        };
        progress(1, Some(1))?;
        Ok(Remote(transport))
    }

    pub fn set_password(&self, password: &str) -> io::Result<()> {
        let endpoint = self.url()?;
        if self.username.is_empty() || password.contains('\0') {
            return Err(invalid(
                "credentials require a username and a valid password",
            ));
        }
        let mut child = self
            .keyring("store", &endpoint)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        let written = child
            .stdin
            .take()
            .expect("piped stdin")
            .write_all(password.as_bytes());
        let status = child.wait()?;
        written?;
        if !status.success() {
            return Err(io::Error::other(
                "could not store the password in the system keyring",
            ));
        }
        Ok(())
    }

    fn url(&self) -> io::Result<Url> {
        let endpoint =
            Url::parse(&self.endpoint).map_err(|_| invalid("invalid remote endpoint"))?;
        if !matches!(endpoint.scheme(), "sftp" | "https")
            || endpoint.host_str().is_none_or(str::is_empty)
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
            || endpoint.query().is_some()
            || endpoint.fragment().is_some()
        {
            return Err(invalid(
                "use an sftp:// or https:// endpoint without credentials, query, or fragment",
            ));
        }
        url_components(&endpoint)?;
        if self.username.chars().any(char::is_control)
            || (endpoint.scheme() == "sftp" && self.username.is_empty())
            || (endpoint.scheme() == "https" && self.username.contains(':'))
        {
            return Err(invalid("invalid remote username"));
        }
        Ok(endpoint)
    }

    fn keyring(&self, operation: &str, endpoint: &Url) -> Command {
        let mut command = Command::new("secret-tool");
        command.arg(operation);
        if operation == "store" {
            command.arg("--label=CortexIO remote connection");
        }
        command.args([
            "application",
            "CortexIO",
            "endpoint",
            endpoint.as_str(),
            "username",
            &self.username,
        ]);
        command
    }

    fn password(&self, endpoint: &Url) -> io::Result<Option<String>> {
        if self.username.is_empty() {
            return Ok(None);
        }
        let output = match self.keyring("lookup", endpoint).output() {
            Ok(output) if output.status.success() => output.stdout,
            Ok(_) => return Ok(None),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let password = String::from_utf8(output).map_err(io::Error::other)?;
        Ok(Some(password))
    }

    fn connect_sftp(&self, endpoint: Url) -> io::Result<Transport> {
        let host = endpoint.host_str().expect("validated host");
        let host = host.trim_matches(['[', ']']);
        let port = endpoint.port().unwrap_or(22);
        let mut last_error =
            io::Error::new(io::ErrorKind::NotFound, "SSH host resolved to no addresses");
        let mut stream = None;
        for address in (host, port).to_socket_addrs()? {
            match TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) {
                Ok(socket) => {
                    stream = Some(socket);
                    break;
                }
                Err(error) => last_error = error,
            }
        }
        let mut session = Session::new().map_err(ssh_error)?;
        session.set_timeout(IO_TIMEOUT.as_millis() as u32);
        session.set_tcp_stream(stream.ok_or(last_error)?);
        session.handshake().map_err(ssh_error)?;
        verify_host(&session, host, port)?;
        if session.userauth_agent(&self.username).is_err() {
            let password = self.password(&endpoint)?.ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "SSH authentication requires an agent key or a password in the system keyring",
                )
            })?;
            session
                .userauth_password(&self.username, &password)
                .map_err(|_| {
                    io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "SSH password authentication failed",
                    )
                })?;
        }
        let client = session.sftp().map_err(ssh_error)?;
        let root = url_components(&endpoint)?.into_iter().collect::<PathBuf>();
        let root = client
            .realpath(&Path::new("/").join(root))
            .map_err(ssh_error)?;
        if !client.stat(&root).map_err(ssh_error)?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "SFTP endpoint is not a directory",
            ));
        }
        Ok(Transport::Sftp { client, root })
    }

    fn connect_dav(&self, endpoint: Url, progress: &mut Progress<'_>) -> io::Result<Transport> {
        let client = Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(IO_TIMEOUT)
            .build()
            .map_err(http_error)?;
        let mut dav = Dav {
            client,
            password: self.password(&endpoint)?,
            root: endpoint,
            username: self.username.clone(),
        };
        let mut root = dav.root.path().trim_end_matches('/').to_owned();
        root.push('/');
        dav.root.set_path(&root);
        let entries = dav.propfind(&dav.root, "0", progress)?;
        if !entries
            .iter()
            .any(|entry| entry.name.is_empty() && entry.directory)
        {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "WebDAV endpoint is not a collection",
            ));
        }
        Ok(Transport::Dav(dav))
    }
}

impl Backend for Remote {
    fn list(&self, path: &Path, progress: &mut Progress<'_>) -> io::Result<Vec<Entry>> {
        let path = relative_path(path)?;
        match &self.0 {
            Transport::Sftp { client, root } => {
                progress(0, None)?;
                let path = sftp_canonical(client, root, &path)?;
                let mut dir = client.opendir(path).map_err(ssh_error)?;
                let mut entries = Vec::new();
                loop {
                    let (name, stat) = match dir.readdir() {
                        Ok(entry) => entry,
                        Err(error) if error.code() == ErrorCode::Session(-16) => break,
                        Err(error) => return Err(ssh_error(error)),
                    };
                    if !valid_name(name.as_os_str().as_bytes()) {
                        continue;
                    }
                    entries.push(Entry {
                        inode: None,
                        name: name.into_os_string(),
                        directory: stat.is_dir(),
                        symlink: stat.file_type().is_symlink(),
                        size: stat.size,
                        modified: stat
                            .mtime
                            .and_then(|time| UNIX_EPOCH.checked_add(Duration::from_secs(time))),
                    });
                    progress(entries.len() as u64, None)?;
                }
                Ok(entries)
            }
            Transport::Dav(dav) => {
                dav.propfind(&dav.url(&path, true), "1", progress)
                    .map(|mut entries| {
                        entries.retain(|entry| !entry.name.is_empty());
                        entries
                    })
            }
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            download: true,
            upload: true,
            mkdir: true,
            rename: true,
            delete: true,
        }
    }

    fn download(&self, source: &Path, local: &Path, progress: &mut Progress<'_>) -> io::Result<()> {
        Remote::download(self, source, local, progress)
    }

    fn upload(&self, local: &Path, target: &Path, progress: &mut Progress<'_>) -> io::Result<()> {
        Remote::upload(self, local, target, progress)
    }

    fn mkdir(&self, path: &Path) -> io::Result<()> {
        Remote::mkdir(self, path)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        Remote::rename(self, from, to)
    }

    fn delete(&self, path: &Path, progress: &mut Progress<'_>) -> io::Result<()> {
        progress(0, None)?;
        Remote::delete(self, path)
    }
}

impl Remote {
    pub fn download(
        &self,
        source: &Path,
        destination: &Path,
        progress: &mut Progress<'_>,
    ) -> io::Result<()> {
        let source = mutation_path(source)?;
        if destination.symlink_metadata().is_ok() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        progress(0, None)?;
        let parent = destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut temporary = NamedTempFile::new_in(parent)?;
        match &self.0 {
            Transport::Sftp { client, root } => {
                let source = sftp_canonical(client, root, &source)?;
                let mut file = client.open(&source).map_err(ssh_error)?;
                let stat = file.stat().map_err(ssh_error)?;
                if !stat.is_file() {
                    return Err(invalid("remote source is not a regular file"));
                }
                copy_progress(&mut file, &mut temporary, stat.size, progress)?;
            }
            Transport::Dav(dav) => {
                let mut response = send(
                    dav.request(Method::GET, dav.url(&source, false)),
                    Some(StatusCode::OK),
                )?;
                let total = response.content_length();
                copy_progress(&mut response, &mut temporary, total, progress)?;
            }
        }
        temporary.as_file().sync_all()?;
        temporary
            .persist_noclobber(destination)
            .map_err(|error| error.error)?;
        Ok(())
    }

    pub fn upload(
        &self,
        source: &Path,
        destination: &Path,
        progress: &mut Progress<'_>,
    ) -> io::Result<()> {
        let destination = mutation_path(destination)?;
        if !source.metadata()?.is_file() {
            return Err(invalid("upload source is not a regular file"));
        }
        let mut source = File::open(source)?;
        let metadata = source.metadata()?;
        if !metadata.is_file() {
            return Err(invalid("upload source is not a regular file"));
        }
        let size = metadata.len();
        progress(0, Some(size))?;
        let temporary = destination.with_file_name(format!(
            ".cortexio-upload-{:016x}",
            RandomState::new().build_hasher().finish()
        ));
        match &self.0 {
            Transport::Sftp { client, root } => {
                let destination = sftp_target(client, root, &destination)?;
                let temp = destination.with_file_name(temporary.file_name().unwrap());
                let mut file = client
                    .open_mode(
                        &temp,
                        OpenFlags::WRITE | OpenFlags::EXCLUSIVE,
                        0o600,
                        OpenType::File,
                    )
                    .map_err(ssh_error)?;
                let copied = copy_progress(&mut source, &mut file, Some(size), progress);
                let closed = file.close().map_err(ssh_error);
                let result = copied
                    .and(closed)
                    .and_then(|_| sftp_rename(client, &temp, &destination));
                if result.is_err() {
                    let _ = client.unlink(&temp);
                }
                result
            }
            Transport::Dav(dav) => {
                let temp = dav.url(&temporary, false);
                send(
                    dav.request(Method::PUT, temp.clone())
                        .header("If-None-Match", "*")
                        .body(""),
                    Some(StatusCode::CREATED),
                )?;
                let request = dav.request(Method::PUT, temp.clone());
                let result = dav_upload(request, source, size, progress)
                    .and_then(|_| dav.rename(&temporary, &destination));
                if result.is_err() {
                    let _ = dav.delete(temp);
                }
                result
            }
        }
    }

    pub fn mkdir(&self, path: &Path) -> io::Result<()> {
        let path = mutation_path(path)?;
        match &self.0 {
            Transport::Sftp { client, root } => {
                let path = sftp_target(client, root, &path)?;
                client.mkdir(&path, 0o755).map_err(ssh_error)
            }
            Transport::Dav(dav) => send(
                dav.request(
                    Method::from_bytes(b"MKCOL").expect("valid HTTP method"),
                    dav.url(&path, true),
                ),
                Some(StatusCode::CREATED),
            )
            .map(drop),
        }
    }

    pub fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let from = mutation_path(from)?;
        let to = mutation_path(to)?;
        match &self.0 {
            Transport::Sftp { client, root } => {
                let from = sftp_target(client, root, &from)?;
                let to = sftp_target(client, root, &to)?;
                sftp_rename(client, &from, &to)
            }
            Transport::Dav(dav) => dav.rename(&from, &to),
        }
    }

    pub fn delete(&self, path: &Path) -> io::Result<()> {
        let path = mutation_path(path)?;
        match &self.0 {
            Transport::Sftp { client, root } => {
                let target = sftp_target(client, root, &path)?;
                if client.lstat(&target).map_err(ssh_error)?.is_dir() {
                    client.rmdir(&target).map_err(ssh_error)
                } else {
                    client.unlink(&target).map_err(ssh_error)
                }
            }
            Transport::Dav(dav) => dav.delete(dav.url(&path, false)),
        }
    }
}

impl Dav {
    fn url(&self, path: &Path, collection: bool) -> Url {
        let mut url = self.root.clone();
        let mut encoded = url.path().to_owned();
        for (index, name) in path.iter().enumerate() {
            if index > 0 {
                encoded.push('/');
            }
            encoded.push_str(&percent_encode(name.as_bytes(), URL_NAME).to_string());
        }
        if collection && !encoded.ends_with('/') {
            encoded.push('/');
        }
        url.set_path(&encoded);
        url
    }

    fn request(&self, method: Method, url: Url) -> RequestBuilder {
        let request = self.client.request(method, url);
        if self.username.is_empty() {
            request
        } else {
            request.basic_auth(&self.username, self.password.as_deref())
        }
    }

    fn propfind(
        &self,
        url: &Url,
        depth: &str,
        progress: &mut Progress<'_>,
    ) -> io::Result<Vec<Entry>> {
        progress(0, None)?;
        let response = send(
            self.request(
                Method::from_bytes(b"PROPFIND").expect("valid HTTP method"),
                url.clone(),
            )
            .header("Depth", depth)
            .header("Content-Type", "application/xml; charset=utf-8")
            .body(DAV_PROPS),
            Some(StatusCode::MULTI_STATUS),
        )?;
        let total = response.content_length();
        let mut xml = Vec::new();
        copy_progress(
            &mut response.take(DAV_XML_LIMIT + 1),
            &mut xml,
            total,
            progress,
        )?;
        if xml.len() as u64 > DAV_XML_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "WebDAV listing exceeds 16 MiB",
            ));
        }
        dav_entries(url, &xml)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        send(
            self.request(
                Method::from_bytes(b"MOVE").expect("valid HTTP method"),
                self.url(from, false),
            )
            .header("Destination", self.url(to, false).as_str())
            .header("Overwrite", "F"),
            None,
        )
        .map(drop)
    }

    fn delete(&self, url: Url) -> io::Result<()> {
        send(self.request(Method::DELETE, url), None).map(drop)
    }
}

fn relative_path(path: &Path) -> io::Result<PathBuf> {
    let mut relative = PathBuf::new();
    for component in path.components() {
        match component {
            Component::RootDir | Component::CurDir => (),
            Component::Normal(name) if valid_name(name.as_bytes()) => relative.push(name),
            _ => return Err(invalid("invalid remote path")),
        }
    }
    Ok(relative)
}

fn mutation_path(path: &Path) -> io::Result<PathBuf> {
    let path = relative_path(path)?;
    if path.as_os_str().is_empty() {
        return Err(invalid(
            "a file or directory within the remote root is required",
        ));
    }
    Ok(path)
}

fn valid_name(name: &[u8]) -> bool {
    !matches!(name, b"" | b"." | b"..") && !name.contains(&b'/') && !name.contains(&0)
}

fn url_components(url: &Url) -> io::Result<Vec<OsString>> {
    url.path()
        .trim_matches('/')
        .split('/')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let name = percent_decode_str(part).collect::<Vec<_>>();
            if !valid_name(&name) {
                return Err(invalid("the endpoint contains an invalid path component"));
            }
            Ok(OsString::from_vec(name))
        })
        .collect()
}

fn verify_host(session: &Session, host: &str, port: u16) -> io::Result<()> {
    let (key, _) = session
        .host_key()
        .ok_or_else(|| io::Error::other("SSH peer provided no host key"))?;
    let mut known = session.known_hosts().map_err(ssh_error)?;
    let mut revoked = session.known_hosts().map_err(ssh_error)?;
    let peer = if port == 22 {
        host.to_owned()
    } else {
        format!("[{host}]:{port}")
    };
    if let Some(home) = dirs::home_dir() {
        for file in [
            home.join(".ssh/known_hosts"),
            home.join(".ssh/known_hosts2"),
        ] {
            read_known_hosts(&mut known, &mut revoked, &peer, &file)?;
        }
    }
    for file in ["/etc/ssh/ssh_known_hosts", "/etc/ssh/ssh_known_hosts2"] {
        read_known_hosts(&mut known, &mut revoked, &peer, Path::new(file))?;
    }
    if matches!(revoked.check(&peer, key), CheckResult::Match)
        || !matches!(known.check(&peer, key), CheckResult::Match)
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "SSH host key did not match a trusted known_hosts entry",
        ));
    }
    Ok(())
}

fn read_known_hosts(
    known: &mut ssh2::KnownHosts,
    revoked: &mut ssh2::KnownHosts,
    peer: &str,
    path: &Path,
) -> io::Result<()> {
    let contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    for line in contents.lines().map(str::trim) {
        let mut fields = line.split_whitespace();
        match fields.next() {
            Some("@revoked") => {
                // Reject explicitly revoked keys even when another line still trusts them.
                let (Some(key_type), Some(key)) = (fields.nth(1), fields.next()) else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid revoked SSH host key",
                    ));
                };
                revoked
                    .read_str(
                        &format!("{peer} {key_type} {key}"),
                        KnownHostFileKind::OpenSSH,
                    )
                    .map_err(ssh_error)?;
            }
            Some(marker) if marker.starts_with('@') => (),
            Some(_) => known
                .read_str(line, KnownHostFileKind::OpenSSH)
                .map_err(ssh_error)?,
            None => (),
        }
    }
    Ok(())
}

fn sftp_canonical(client: &Sftp, root: &Path, path: &Path) -> io::Result<PathBuf> {
    let path = client.realpath(&root.join(path)).map_err(ssh_error)?;
    if !path.starts_with(root) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "SFTP path points outside the connection root",
        ));
    }
    Ok(path)
}

fn sftp_target(client: &Sftp, root: &Path, path: &Path) -> io::Result<PathBuf> {
    let parent = sftp_canonical(
        client,
        root,
        path.parent().expect("non-empty relative path"),
    )?;
    Ok(parent.join(path.file_name().expect("non-empty relative path")))
}

fn sftp_rename(client: &Sftp, from: &Path, to: &Path) -> io::Result<()> {
    match client.lstat(to) {
        Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
        Err(error) if error.code() == ErrorCode::SFTP(2) => (),
        Err(error) => return Err(ssh_error(error)),
    }
    client
        .rename(from, to, Some(RenameFlags::empty()))
        .map_err(ssh_error)
}

fn ssh_error(error: ssh2::Error) -> io::Error {
    let kind = match error.code() {
        ErrorCode::SFTP(2 | 10) => io::ErrorKind::NotFound,
        ErrorCode::SFTP(3) => io::ErrorKind::PermissionDenied,
        ErrorCode::SFTP(11) => io::ErrorKind::AlreadyExists,
        ErrorCode::Session(-9 | -30) => io::ErrorKind::TimedOut,
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, error)
}

fn http_error(error: reqwest::Error) -> io::Error {
    let kind = if error.is_timeout() {
        io::ErrorKind::TimedOut
    } else {
        io::ErrorKind::Other
    };
    io::Error::new(kind, error.without_url())
}

fn send(request: RequestBuilder, expected: Option<StatusCode>) -> io::Result<Response> {
    let response = request.send().map_err(http_error)?;
    let status = response.status();
    if expected.map_or(
        status.is_success() && status != StatusCode::MULTI_STATUS,
        |expected| expected == status,
    ) {
        return Ok(response);
    }
    let kind = match status {
        StatusCode::NOT_FOUND => io::ErrorKind::NotFound,
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => io::ErrorKind::PermissionDenied,
        StatusCode::PRECONDITION_FAILED => io::ErrorKind::AlreadyExists,
        _ => io::ErrorKind::Other,
    };
    Err(io::Error::new(
        kind,
        format!("WebDAV request returned {status}"),
    ))
}

fn copy_progress(
    source: &mut impl Read,
    target: &mut impl Write,
    total: Option<u64>,
    progress: &mut Progress<'_>,
) -> io::Result<()> {
    let mut buffer = [0; 64 * 1024];
    let mut copied = 0;
    loop {
        let count = source.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        target.write_all(&buffer[..count])?;
        copied += count as u64;
        progress(copied, total)?;
    }
    if total.is_some_and(|total| total != copied) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "file size changed during transfer",
        ));
    }
    progress(copied, total)
}

struct UploadBody {
    file: File,
    progress: SyncSender<u64>,
}

impl Read for UploadBody {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let bytes = self.file.read(buffer)?;
        self.progress
            .send(bytes as u64)
            .map_err(|_| io::Error::other("upload cancelled"))?;
        Ok(bytes)
    }
}

fn dav_upload(
    request: RequestBuilder,
    source: File,
    size: u64,
    progress: &mut Progress<'_>,
) -> io::Result<()> {
    let (sender, receiver) = sync_channel(0);
    let request = request.body(Body::sized(
        UploadBody {
            file: source,
            progress: sender,
        },
        size,
    ));
    thread::scope(move |scope| {
        let worker =
            thread::Builder::new().spawn_scoped(scope, move || send(request, None).map(drop))?;
        let result: io::Result<u64> = (|| {
            let mut uploaded = 0;
            for bytes in &receiver {
                uploaded += bytes;
                progress(uploaded, Some(size))?;
            }
            Ok(uploaded)
        })();
        drop(receiver);
        let outcome = worker
            .join()
            .map_err(|_| io::Error::other("WebDAV upload worker failed"))?;
        let uploaded = result?;
        outcome?;
        if uploaded != size {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "file size changed during upload",
            ));
        }
        progress(uploaded, Some(size))
    })
}

fn dav_entries(directory: &Url, xml: &[u8]) -> io::Result<Vec<Entry>> {
    let xml = std::str::from_utf8(xml).map_err(io::Error::other)?;
    let document = Document::parse(xml).map_err(io::Error::other)?;
    let root = document.root_element();
    if !root.has_tag_name(("DAV:", "multistatus")) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid WebDAV multistatus response",
        ));
    }
    let parent = url_components(directory)?;
    let mut entries = Vec::new();
    for response in root
        .children()
        .filter(|node| node.has_tag_name(("DAV:", "response")))
    {
        let Some(href) = dav_child(response, "href").and_then(|node| node.text()) else {
            continue;
        };
        let Ok(url) = directory.join(href.trim()) else {
            continue;
        };
        if url.origin() != directory.origin() || url.query().is_some() || url.fragment().is_some() {
            continue;
        }
        let Ok(path) = url_components(&url) else {
            continue;
        };
        let name = match path.strip_prefix(parent.as_slice()) {
            Some([]) => OsString::new(),
            Some([name]) => name.clone(),
            _ => continue,
        };
        let mut entry = Entry {
            inode: None,
            name,
            directory: false,
            symlink: false,
            size: None,
            modified: None,
        };
        let mut available = false;
        for group in response
            .children()
            .filter(|node| node.has_tag_name(("DAV:", "propstat")))
        {
            let code = dav_child(group, "status")
                .and_then(|node| node.text())
                .and_then(|text| text.split_whitespace().nth(1))
                .and_then(|code| code.parse::<u16>().ok());
            let Some(properties) = dav_child(group, "prop") else {
                continue;
            };
            if !code.is_some_and(|code| (200..300).contains(&code)) {
                continue;
            }
            available = true;
            if let Some(kind) = dav_child(properties, "resourcetype") {
                entry.directory = dav_child(kind, "collection").is_some();
            }
            if let Some(length) =
                dav_child(properties, "getcontentlength").and_then(|node| node.text())
            {
                entry.size = length.trim().parse().ok();
            }
            if let Some(modified) =
                dav_child(properties, "getlastmodified").and_then(|node| node.text())
            {
                entry.modified = httpdate::parse_http_date(modified.trim()).ok();
            }
        }
        if available {
            entries.push(entry);
        }
    }
    Ok(entries)
}

fn dav_child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|child| child.has_tag_name(("DAV:", name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dav_listing_uses_successful_properties_for_direct_children() {
        let url = Url::parse("https://example.invalid/dav/").unwrap();
        let xml = br#"<d:multistatus xmlns:d="DAV:">
          <d:response><d:href>/dav/</d:href><d:propstat>
            <d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop>
            <d:status>HTTP/1.1 200 OK</d:status>
          </d:propstat></d:response>
          <d:response><d:href>/dav/report%20%26%20%25.txt</d:href>
            <d:propstat><d:prop><d:getcontentlength>42</d:getcontentlength></d:prop>
              <d:status>HTTP/1.1 200 OK</d:status></d:propstat>
            <d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop>
              <d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>
          </d:response>
          <d:response><d:href>https://other.invalid/dav/foreign</d:href></d:response>
          <d:response><d:href>/dav/sub/child</d:href></d:response>
          <d:response><d:href>/dav/unsafe%2Fname</d:href></d:response>
        </d:multistatus>"#;
        let entries = dav_entries(&url, xml).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries[0].name.is_empty() && entries[0].directory);
        assert_eq!(entries[1].name, "report & %.txt");
        assert_eq!(entries[1].size, Some(42));
        assert!(!entries[1].directory);
    }
}
