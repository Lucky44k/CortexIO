use crate::{
    ftp::Ftp,
    smb::Smb,
    transfer::{self, Side},
    vfs::{Backend, Capabilities, Entry, Progress, invalid},
};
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
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    net::{TcpStream, ToSocketAddrs},
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{Receiver, sync_channel},
    thread,
    time::{Duration, UNIX_EPOCH},
};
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
    Sftp {
        client: Sftp,
        root: PathBuf,
        /// Kept to read the error code that ssh2 file I/O errors lose.
        session: Session,
    },
    Dav(Dav),
    Ftp(Ftp),
    Smb(Smb),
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
            "sftp" => self.connect_sftp(endpoint),
            "ftp" | "ftps" => self.connect_ftp(endpoint),
            "smb" => self.connect_smb(endpoint),
            _ => self.connect_dav(endpoint, progress),
        }
        .map_err(|error| {
            // A failed handshake is not a transfer that could be resumed.
            if transfer::is_network(&error) && error.kind() != io::ErrorKind::TimedOut {
                return io::Error::other(error.to_string());
            }
            error
        })?;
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

    /// Remove the stored password, if any.
    pub fn clear_password(&self) -> io::Result<()> {
        let endpoint = self.url()?;
        if self.username.is_empty() {
            return Ok(());
        }
        match self.keyring("clear", &endpoint).status() {
            Ok(_) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Accept addresses as Dolphin writes them: `webdavs://` and `davs://` mean HTTPS, and a
    /// user name in the address moves to the username field.
    pub fn normalize(mut self) -> io::Result<Self> {
        let Ok(mut url) = Url::parse(self.endpoint.trim()) else {
            return Err(invalid("enter a full address such as sftp://host/folder"));
        };
        match url.scheme() {
            "webdavs" | "davs" => {
                url = Url::parse(&format!("https{}", &url.as_str()[url.scheme().len()..]))
                    .map_err(|_| invalid("invalid remote endpoint"))?;
            }
            "webdav" | "dav" | "http" => {
                return Err(invalid(
                    "unencrypted WebDAV is not supported; use https:// or webdavs://",
                ));
            }
            _ => {}
        }
        if url.password().is_some() {
            return Err(invalid(
                "remove the password from the address; CortexIO asks for it separately",
            ));
        }
        if !url.username().is_empty() {
            let user = percent_decode_str(url.username())
                .decode_utf8()
                .map_err(|_| invalid("invalid remote username"))?
                .into_owned();
            if !self.username.is_empty() && self.username != user {
                return Err(invalid(
                    "the address names a different user than the Username field",
                ));
            }
            self.username = user;
            url.set_username("")
                .map_err(|_| invalid("invalid remote endpoint"))?;
        }
        self.endpoint = url.into();
        Ok(self)
    }

    /// Check the endpoint and username before saving a connection.
    pub fn validate(&self) -> io::Result<()> {
        self.url().map(drop)
    }

    fn url(&self) -> io::Result<Url> {
        let endpoint =
            Url::parse(&self.endpoint).map_err(|_| invalid("invalid remote endpoint"))?;
        // Plain ftp:// sends the password in clear text; the interface asks for confirmation.
        if !matches!(endpoint.scheme(), "sftp" | "https" | "ftps" | "ftp" | "smb") {
            return Err(invalid(
                "use an sftp://, https:// (WebDAV), ftps://, ftp:// or smb:// address",
            ));
        }
        if endpoint.host_str().is_none_or(str::is_empty) {
            return Err(invalid("the address needs a server name"));
        }
        if !endpoint.username().is_empty() || endpoint.password().is_some() {
            return Err(invalid(
                "put the user name in the Username field, not in the address",
            ));
        }
        if endpoint.query().is_some() || endpoint.fragment().is_some() {
            return Err(invalid("remove the ? or # part from the address"));
        }
        url_components(&endpoint)?;
        if self.username.chars().any(char::is_control)
            || (endpoint.scheme() == "sftp" && self.username.is_empty())
            || (matches!(endpoint.scheme(), "https" | "ftp" | "ftps" | "smb")
                && self.username.contains(':'))
        {
            return Err(invalid("invalid remote username"));
        }
        Ok(endpoint)
    }

    fn keyring(&self, operation: &str, endpoint: &Url) -> Command {
        let mut command = crate::desktop::host_command("secret-tool");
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
        Ok(Transport::Sftp {
            client,
            root,
            session,
        })
    }

    fn connect_ftp(&self, endpoint: Url) -> io::Result<Transport> {
        let host = endpoint.host_str().expect("validated host");
        let host = host.trim_matches(['[', ']']);
        let root = url_components(&endpoint)?
            .into_iter()
            .map(|name| {
                name.into_string()
                    .map_err(|_| invalid("FTP paths must be UTF-8"))
            })
            .collect::<io::Result<Vec<_>>>()?;
        let ftp = Ftp::connect(
            host,
            endpoint.port().unwrap_or(21),
            endpoint.scheme() == "ftp",
            format!("/{}", root.join("/")),
            &self.username,
            self.password(&endpoint)?.as_deref(),
            (CONNECT_TIMEOUT, IO_TIMEOUT),
        )?;
        Ok(Transport::Ftp(ftp))
    }

    fn connect_smb(&self, endpoint: Url) -> io::Result<Transport> {
        let host = endpoint.host_str().expect("validated host");
        let mut names = url_components(&endpoint)?
            .into_iter()
            .map(|name| {
                name.into_string()
                    .map_err(|_| invalid("SMB paths must be UTF-8"))
            })
            .collect::<io::Result<Vec<_>>>()?
            .into_iter();
        let share = names
            .next()
            .ok_or_else(|| invalid("an smb:// endpoint needs a share, like smb://host/share"))?;
        let base = format!("/{}", names.collect::<Vec<_>>().join("/"));
        let smb = Smb::connect(
            host,
            &share,
            base,
            &self.username,
            self.password(&endpoint)?.as_deref(),
            IO_TIMEOUT,
        )?;
        Ok(Transport::Smb(smb))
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
            Transport::Sftp { client, root, .. } => {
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
            Transport::Ftp(ftp) => {
                progress(0, None)?;
                ftp.list(&ftp_path(&path)?)
            }
            Transport::Smb(smb) => {
                progress(0, None)?;
                smb.list(&ftp_path(&path)?)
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

    /// One entry without listing its whole folder, where the protocol allows it.
    fn metadata(&self, path: &Path, progress: &mut Progress<'_>) -> io::Result<Entry> {
        let relative = relative_path(path)?;
        let direct = match &self.0 {
            Transport::Ftp(ftp) => ftp.stat(&ftp_path(&relative)?)?,
            Transport::Smb(smb) => Some(smb.stat(&ftp_path(&relative)?)?),
            _ => None,
        };
        match direct {
            Some(entry) => Ok(entry),
            None => {
                let name = path
                    .file_name()
                    .ok_or_else(|| invalid("Expected an entry name"))?;
                let parent = path.parent().unwrap_or_else(|| Path::new(""));
                self.list(parent, progress)?
                    .into_iter()
                    .find(|entry| entry.name == name)
                    .ok_or_else(|| io::ErrorKind::NotFound.into())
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
        // WebDAV removes a collection with its contents; the others remove only empty folders.
        if matches!(self.0, Transport::Dav(_)) {
            return Remote::delete(self, path);
        }
        // The folder listing tells symlinks apart, so links are removed, never followed.
        let name = path
            .file_name()
            .ok_or_else(|| invalid("Expected an entry name"))?;
        let entry = self
            .list(path.parent().unwrap_or_else(|| Path::new("")), progress)?
            .into_iter()
            .find(|entry| entry.name == name)
            .ok_or(io::ErrorKind::NotFound)?;
        self.delete_tree(path, entry.directory && !entry.symlink, progress)
    }
}

impl Remote {
    fn delete_tree(
        &self,
        path: &Path,
        directory: bool,
        progress: &mut Progress<'_>,
    ) -> io::Result<()> {
        progress(0, None)?;
        if directory {
            for child in Backend::list(self, path, progress)? {
                let folder = child.directory && !child.symlink;
                self.delete_tree(&path.join(&child.name), folder, progress)?;
            }
        }
        Remote::delete(self, path)
    }
}

impl Remote {
    /// Download one file to a new local path.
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
        copy_one(
            Side::Remote(self),
            &source,
            Side::Local,
            destination,
            progress,
        )
    }

    /// Upload one local file to a new remote path.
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
        copy_one(
            Side::Local,
            source,
            Side::Remote(self),
            &destination,
            progress,
        )
    }

    /// Whether `write_part` can continue an existing part at its length.
    pub fn appends(&self) -> bool {
        matches!(
            self.0,
            Transport::Sftp { .. } | Transport::Ftp(_) | Transport::Smb(_)
        )
    }

    /// Whether files are written under a hidden name and renamed without replacing. SMB
    /// renames delete an existing target, so its files are created exclusively instead.
    pub fn stages(&self) -> bool {
        !matches!(self.0, Transport::Smb(_))
    }

    /// Pass a reader positioned at `offset` of a remote file to `read`. Returns `offset`
    /// plus the count that `read` returns.
    pub fn read_from(
        &self,
        path: &Path,
        offset: u64,
        read: &mut dyn FnMut(&mut dyn Read) -> io::Result<u64>,
    ) -> io::Result<u64> {
        let path = mutation_path(path)?;
        let count = match &self.0 {
            Transport::Sftp {
                client,
                root,
                session,
            } => {
                let path = sftp_canonical(client, root, &path)?;
                let mut file = client.open(&path).map_err(ssh_error)?;
                if !file.stat().map_err(ssh_error)?.is_file() {
                    return Err(invalid("remote source is not a regular file"));
                }
                file.seek(SeekFrom::Start(offset))
                    .map_err(|error| ssh_io(session, error))?;
                read(&mut file).map_err(|error| ssh_io(session, error))?
            }
            Transport::Dav(dav) => {
                let mut request = dav.request(Method::GET, dav.url(&path, false));
                if offset > 0 {
                    request = request.header("Range", format!("bytes={offset}-"));
                }
                let mut response = send(request, None)?;
                if offset > 0 && response.status() != StatusCode::PARTIAL_CONTENT {
                    // The server ignored the range; skip the bytes already transferred.
                    let skipped = io::copy(&mut (&mut response).take(offset), &mut io::sink())?;
                    if skipped != offset {
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                }
                read(&mut response)?
            }
            Transport::Ftp(ftp) => ftp.read_from(&ftp_path(&path)?, offset, read)?,
            Transport::Smb(smb) => smb.read_from(&ftp_path(&path)?, offset, read)?,
        };
        Ok(offset + count)
    }

    /// Write `input` into the part file `part` from `offset`. Offset 0 creates the part
    /// exclusively. Returns the bytes written.
    pub fn write_part(
        &self,
        part: &Path,
        offset: u64,
        length: u64,
        input: &mut dyn Read,
    ) -> io::Result<u64> {
        let part = mutation_path(part)?;
        match &self.0 {
            Transport::Sftp {
                client,
                root,
                session,
            } => {
                let part = sftp_target(client, root, &part)?;
                let flags = if offset == 0 {
                    OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUSIVE
                } else {
                    OpenFlags::WRITE
                };
                let mut file = client
                    .open_mode(&part, flags, 0o600, OpenType::File)
                    .map_err(ssh_error)?;
                if file.stat().map_err(ssh_error)?.size != Some(offset) {
                    return Err(invalid("the partial remote file has an unexpected size"));
                }
                file.seek(SeekFrom::Start(offset))
                    .map_err(|error| ssh_io(session, error))?;
                let count = io::copy(input, &mut file).map_err(|error| ssh_io(session, error))?;
                file.close().map_err(ssh_error)?;
                Ok(count)
            }
            Transport::Dav(dav) => {
                if offset != 0 {
                    return Err(invalid("WebDAV uploads cannot be continued"));
                }
                let url = dav.url(&part, false);
                send(
                    dav.request(Method::PUT, url.clone())
                        .header("If-None-Match", "*")
                        .body(""),
                    Some(StatusCode::CREATED),
                )?;
                let count = dav_upload(dav.request(Method::PUT, url.clone()), input, length)?;
                // Some servers accept a body and store less; check before publishing.
                let stored = dav
                    .propfind(&url, "0", &mut |_, _| Ok(()))?
                    .into_iter()
                    .find(|entry| entry.name.is_empty())
                    .and_then(|entry| entry.size);
                if stored != Some(count) {
                    return Err(io::Error::other(
                        "the WebDAV server did not store the complete file",
                    ));
                }
                Ok(count)
            }
            Transport::Ftp(ftp) => ftp.write_part(&ftp_path(&part)?, offset, input),
            Transport::Smb(smb) => smb.write_part(&ftp_path(&part)?, offset, input),
        }
    }

    pub fn mkdir(&self, path: &Path) -> io::Result<()> {
        let path = mutation_path(path)?;
        match &self.0 {
            Transport::Sftp { client, root, .. } => {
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
            Transport::Ftp(ftp) => ftp.mkdir(&ftp_path(&path)?),
            Transport::Smb(smb) => smb.mkdir(&ftp_path(&path)?),
        }
    }

    pub fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let from = mutation_path(from)?;
        let to = mutation_path(to)?;
        match &self.0 {
            Transport::Sftp { client, root, .. } => {
                let from = sftp_target(client, root, &from)?;
                let to = sftp_target(client, root, &to)?;
                sftp_rename(client, &from, &to)
            }
            Transport::Dav(dav) => dav.rename(&from, &to),
            Transport::Ftp(_) | Transport::Smb(_) => {
                let exists = match Backend::metadata(self, &to, &mut |_, _| Ok(())) {
                    Ok(_) => true,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => false,
                    Err(error) => return Err(error),
                };
                let (from, to) = (ftp_path(&from)?, ftp_path(&to)?);
                match &self.0 {
                    Transport::Ftp(ftp) => ftp.rename(&from, &to, exists),
                    Transport::Smb(smb) => smb.rename(&from, &to, exists),
                    _ => unreachable!(),
                }
            }
        }
    }

    pub fn delete(&self, path: &Path) -> io::Result<()> {
        let path = mutation_path(path)?;
        match &self.0 {
            Transport::Sftp { client, root, .. } => {
                let target = sftp_target(client, root, &path)?;
                if client.lstat(&target).map_err(ssh_error)?.is_dir() {
                    client.rmdir(&target).map_err(ssh_error)
                } else {
                    client.unlink(&target).map_err(ssh_error)
                }
            }
            Transport::Dav(dav) => dav.delete(dav.url(&path, false)),
            Transport::Ftp(_) | Transport::Smb(_) => {
                let directory = Backend::metadata(self, &path, &mut |_, _| Ok(()))?.directory;
                let path = ftp_path(&path)?;
                match &self.0 {
                    Transport::Ftp(ftp) => ftp.delete(&path, directory),
                    Transport::Smb(smb) => smb.delete(&path, directory),
                    _ => unreachable!(),
                }
            }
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

/// Copy one file to the new path `target` through the transfer engine.
fn copy_one(
    from: Side<'_>,
    source: &Path,
    to: Side<'_>,
    target: &Path,
    progress: &mut Progress<'_>,
) -> io::Result<()> {
    let entry = match from {
        Side::Local => crate::local::Local.metadata(source, &mut |_, _| Ok(()))?,
        Side::Remote(remote) => remote.metadata(source, &mut |_, _| Ok(()))?,
    };
    if entry.directory || entry.symlink {
        return Err(invalid("the source is not a regular file"));
    }
    progress(0, entry.size)?;
    let total = entry.size;
    let mut state = transfer::State::default();
    let mut report = |done, _| progress(done, total);
    transfer::copy_as(from, to, source, &entry, target, &mut state, &mut report)
        .inspect_err(|_| transfer::discard(to, &mut state))
}

/// A relative path as text for FTP and SMB, whose names must be UTF-8.
fn ftp_path(path: &Path) -> io::Result<String> {
    let parts = path
        .iter()
        .map(|name| {
            name.to_str()
                .ok_or_else(|| invalid("FTP names must be UTF-8"))
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok(parts.join("/"))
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
    io::Error::new(ssh_kind(error.code()), error)
}

/// The reader and writer of ssh2 files keep only the message of an error; the session still
/// knows its code, which tells a lost connection apart from other failures.
fn ssh_io(session: &Session, error: io::Error) -> io::Error {
    if error.kind() != io::ErrorKind::Other {
        return error;
    }
    match ssh2::Error::last_session_error(session) {
        Some(last) => io::Error::new(ssh_kind(last.code()), error.to_string()),
        None => error,
    }
}

fn ssh_kind(code: ErrorCode) -> io::ErrorKind {
    match code {
        ErrorCode::SFTP(2 | 10) => io::ErrorKind::NotFound,
        ErrorCode::SFTP(3) => io::ErrorKind::PermissionDenied,
        ErrorCode::SFTP(11) => io::ErrorKind::AlreadyExists,
        ErrorCode::Session(-9 | -30) => io::ErrorKind::TimedOut,
        // Socket send, disconnect and receive failures.
        ErrorCode::Session(-7 | -13 | -43) => io::ErrorKind::ConnectionReset,
        _ => io::ErrorKind::Other,
    }
}

fn http_error(error: reqwest::Error) -> io::Error {
    // Keep the kind of an underlying socket failure, so that a dropped connection can be
    // resumed while TLS and protocol failures cannot.
    let mut kind = if error.is_timeout() {
        io::ErrorKind::TimedOut
    } else {
        io::ErrorKind::Other
    };
    let mut source = std::error::Error::source(&error);
    while let Some(cause) = source {
        if let Some(cause) = cause.downcast_ref::<io::Error>()
            && transfer::is_network(cause)
        {
            kind = cause.kind();
        }
        source = cause.source();
    }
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

/// A request body fed with chunks from another thread, so that a borrowed reader can be
/// uploaded by the blocking client.
struct ChannelBody {
    chunks: Receiver<Vec<u8>>,
    current: io::Cursor<Vec<u8>>,
}

impl Read for ChannelBody {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            let count = self.current.read(buffer)?;
            if count > 0 || buffer.is_empty() {
                return Ok(count);
            }
            match self.chunks.recv() {
                Ok(chunk) => self.current = io::Cursor::new(chunk),
                Err(_) => return Ok(0),
            }
        }
    }
}

/// Upload exactly `length` bytes with a Content-Length; some servers reject chunked bodies.
fn dav_upload(request: RequestBuilder, input: &mut dyn Read, length: u64) -> io::Result<u64> {
    let (sender, chunks) = sync_channel::<Vec<u8>>(4);
    let request = request.body(Body::sized(
        ChannelBody {
            chunks,
            current: io::Cursor::new(Vec::new()),
        },
        length,
    ));
    thread::scope(move |scope| {
        let worker =
            thread::Builder::new().spawn_scoped(scope, move || send(request, None).map(drop))?;
        let fed: io::Result<u64> = (|| {
            let mut total = 0;
            loop {
                let mut chunk = vec![0; 64 * 1024];
                let count = input.read(&mut chunk)?;
                if count == 0 {
                    return Ok(total);
                }
                chunk.truncate(count);
                total += count as u64;
                if sender.send(chunk).is_err() {
                    return Ok(total);
                }
            }
        })();
        drop(sender);
        let outcome = worker
            .join()
            .map_err(|_| io::Error::other("WebDAV upload worker failed"))?;
        let total = fed?;
        outcome?;
        Ok(total)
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
