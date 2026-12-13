//! FTP and explicit FTPS (AUTH TLS) transport.
//!
//! Commands on one connection are serialized; a transfer holds the connection until its data
//! stream is finished. FTP cannot rename without replacing, so publication checks that the
//! target is absent first and a concurrent writer can still win that race.

use crate::vfs::{Entry, invalid};
use std::{
    io::{self, Read},
    net::{TcpStream, ToSocketAddrs},
    str::FromStr,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use suppaftp::{
    Encoding, FtpError, RustlsConnector, RustlsFtpStream,
    list::{File as Listed, ListParser},
    types::FileType,
};

/// Marks a server name that is not valid UTF-8; such entries are skipped because the name
/// could not be sent back unchanged.
const UNDECODABLE: char = '\0';

pub struct Ftp {
    stream: Mutex<RustlsFtpStream>,
    root: String,
    mlsd: bool,
}

/// UTF-8 that refuses to send line breaks or NUL, which would inject further commands.
#[derive(Debug)]
struct StrictUtf8;

impl Encoding for StrictUtf8 {
    fn decode(&self, bytes: &[u8]) -> String {
        match std::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            Err(_) => format!("{UNDECODABLE}{}", String::from_utf8_lossy(bytes)),
        }
    }

    fn encode(&self, text: &str) -> io::Result<Vec<u8>> {
        // Commands arrive with their own trailing CRLF.
        let body = text.strip_suffix("\r\n").unwrap_or(text);
        if body.contains(['\r', '\n', '\0']) {
            return Err(invalid("FTP names cannot contain line breaks or NUL"));
        }
        Ok(text.as_bytes().to_vec())
    }
}

impl Ftp {
    /// Connect, secure the session unless `plain`, log in and select binary transfers.
    pub fn connect(
        host: &str,
        port: u16,
        plain: bool,
        root: String,
        username: &str,
        password: Option<&str>,
        timeout: (Duration, Duration),
    ) -> io::Result<Self> {
        let (connect, io_timeout) = timeout;
        let mut last = io::Error::new(io::ErrorKind::NotFound, "FTP host resolved to no addresses");
        let mut socket = None;
        for address in (host, port).to_socket_addrs()? {
            match TcpStream::connect_timeout(&address, connect) {
                Ok(stream) => {
                    socket = Some(stream);
                    break;
                }
                Err(error) => last = error,
            }
        }
        let socket = socket.ok_or(last)?;
        socket.set_read_timeout(Some(io_timeout))?;
        socket.set_write_timeout(Some(io_timeout))?;
        let mut stream = RustlsFtpStream::connect_with_stream(socket)
            .map_err(ftp_error)?
            .passive_stream_builder(move |address| {
                let data = TcpStream::connect_timeout(&address, connect)
                    .map_err(FtpError::ConnectionError)?;
                data.set_read_timeout(Some(io_timeout))
                    .and_then(|_| data.set_write_timeout(Some(io_timeout)))
                    .map_err(FtpError::ConnectionError)?;
                Ok(data)
            });
        stream.set_encoding(StrictUtf8);
        // Open data connections to the control peer, never to an address the server names.
        stream.set_passive_nat_workaround(true);
        if !plain {
            stream = stream
                .into_secure(RustlsConnector::from(tls_config()?), host)
                .map_err(ftp_error)?;
        }
        let (user, secret) = if username.is_empty() {
            ("anonymous", "anonymous@")
        } else {
            (username, password.unwrap_or(""))
        };
        stream.login(user, secret).map_err(|error| match error {
            FtpError::UnexpectedResponse(_) => {
                io::Error::new(io::ErrorKind::PermissionDenied, "FTP login failed")
            }
            error => ftp_error(error),
        })?;
        stream.transfer_type(FileType::Binary).map_err(ftp_error)?;
        let mlsd = stream
            .feat()
            .map(|features| features.keys().any(|key| key.eq_ignore_ascii_case("MLST")))
            .unwrap_or(false);
        let ftp = Self {
            stream: Mutex::new(stream),
            root,
            mlsd,
        };
        let start = ftp.path("");
        ftp.lock()?.cwd(&start).map_err(|_| {
            io::Error::new(
                io::ErrorKind::NotADirectory,
                "FTP endpoint is not a directory",
            )
        })?;
        Ok(ftp)
    }

    fn lock(&self) -> io::Result<MutexGuard<'_, RustlsFtpStream>> {
        self.stream
            .lock()
            .map_err(|_| io::Error::other("FTP connection is unavailable"))
    }

    /// The absolute server path of a path relative to the root.
    fn path(&self, relative: &str) -> String {
        let root = self.root.trim_end_matches('/');
        if relative.is_empty() {
            return if root.is_empty() {
                "/".into()
            } else {
                root.into()
            };
        }
        format!("{root}/{relative}")
    }

    pub fn list(&self, relative: &str) -> io::Result<Vec<Entry>> {
        let path = self.path(relative);
        let mut stream = self.lock()?;
        let lines = if self.mlsd {
            stream.mlsd(Some(&path))
        } else {
            stream.list(Some(&path))
        }
        .map_err(ftp_error)?;
        Ok(lines
            .iter()
            .filter_map(|line| {
                let file = if self.mlsd {
                    ListParser::parse_mlsd(line).ok()?
                } else {
                    Listed::from_str(line).ok()?
                };
                let name = file.name();
                if name.contains(UNDECODABLE)
                    || name.contains('/')
                    || matches!(name, "" | "." | "..")
                {
                    return None;
                }
                Some(entry(&file, name))
            })
            .collect())
    }

    /// One entry by MLST, or `None` when the server lacks it.
    pub fn stat(&self, relative: &str) -> io::Result<Option<Entry>> {
        if !self.mlsd {
            return Ok(None);
        }
        let line = self
            .lock()?
            .mlst(Some(&self.path(relative)))
            .map_err(ftp_error)?;
        let file = ListParser::parse_mlst(&line)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid MLST reply"))?;
        Ok(Some(entry(
            &file,
            relative.rsplit('/').next().unwrap_or(""),
        )))
    }

    /// Pass the file contents from `offset` to `read`.
    pub fn read_from(
        &self,
        relative: &str,
        offset: u64,
        read: &mut dyn FnMut(&mut dyn Read) -> io::Result<u64>,
    ) -> io::Result<u64> {
        let path = self.path(relative);
        let mut stream = self.lock()?;
        if offset > 0 {
            stream.resume_transfer(offset as usize).map_err(ftp_error)?;
        }
        let mut data = stream.retr_as_stream(&path).map_err(ftp_error)?;
        let count = read(&mut data)?;
        data.finish().map_err(ftp_error)?;
        Ok(count)
    }

    /// Write `input` to the part file, appending when `offset` matches its current size.
    pub fn write_part(&self, relative: &str, offset: u64, input: &mut dyn Read) -> io::Result<u64> {
        let path = self.path(relative);
        let mut stream = self.lock()?;
        let mut data = if offset == 0 {
            stream.put_with_stream(&path)
        } else {
            let size = stream.size(&path).map_err(ftp_error)?;
            if size as u64 != offset {
                return Err(invalid("the partial remote file has an unexpected size"));
            }
            stream.append_with_stream(&path)
        }
        .map_err(ftp_error)?;
        let count = io::copy(input, &mut data)?;
        data.finish().map_err(ftp_error)?;
        Ok(count)
    }

    pub fn mkdir(&self, relative: &str) -> io::Result<()> {
        self.lock()?.mkdir(self.path(relative)).map_err(ftp_error)
    }

    pub fn delete(&self, relative: &str, directory: bool) -> io::Result<()> {
        let path = self.path(relative);
        let mut stream = self.lock()?;
        if directory {
            stream.rmdir(path)
        } else {
            stream.rm(path)
        }
        .map_err(ftp_error)
    }

    /// Rename when `to` is absent. The check and the rename are separate commands.
    pub fn rename(&self, from: &str, to: &str, target_exists: bool) -> io::Result<()> {
        if target_exists {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        self.lock()?
            .rename(self.path(from), self.path(to))
            .map_err(ftp_error)
    }
}

fn entry(file: &Listed, name: &str) -> Entry {
    Entry {
        name: name.into(),
        inode: None,
        directory: file.is_directory(),
        symlink: file.is_symlink(),
        size: file.is_file().then_some(file.size() as u64),
        modified: Some(file.modified()),
    }
}

// The ring provider is what reqwest uses for WebDAV; aws-lc-rs would add a C toolchain to the
// build for post-quantum key exchange.
#[allow(deprecated)]
fn tls_config() -> io::Result<Arc<rustls::ClientConfig>> {
    let mut roots = rustls::RootCertStore::empty();
    for certificate in rustls_native_certs::load_native_certs().certs {
        let _ = roots.add(certificate);
    }
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(io::Error::other)?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(Arc::new(config))
}

fn ftp_error(error: FtpError) -> io::Error {
    match error {
        FtpError::ConnectionError(error) => error,
        FtpError::UnexpectedResponse(response) => {
            let kind = match response.status.code() {
                421 | 426 => io::ErrorKind::ConnectionReset,
                530 | 532 => io::ErrorKind::PermissionDenied,
                550 | 450 => io::ErrorKind::NotFound,
                553 => io::ErrorKind::InvalidInput,
                _ => io::ErrorKind::Other,
            };
            io::Error::new(kind, format!("FTP server replied {response}"))
        }
        error => io::Error::other(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_cannot_carry_line_breaks_and_undecodable_names_are_marked() {
        assert!(StrictUtf8.encode("RETR /a\r\n").is_ok());
        assert!(StrictUtf8.encode("RETR /a\r\nDELE /b\r\n").is_err());
        assert!(StrictUtf8.encode("RETR /a\nb\r\n").is_err());
        assert!(StrictUtf8.encode("RETR /a\0\r\n").is_err());
        assert!(StrictUtf8.decode(b"name\xff").starts_with(UNDECODABLE));
        assert_eq!(StrictUtf8.decode("schön".as_bytes()), "schön");
    }
}
