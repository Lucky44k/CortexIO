//! SMB transport through libsmbclient.
//!
//! libsmbclient replaces an existing target on rename by deleting it first, so transfers
//! create their files exclusively under the final name instead of renaming a hidden part.
//! Explicit renames check that the target is absent and keep a race with other writers.

use crate::vfs::{Entry, invalid};
use pavao::{
    SmbClient, SmbCredentials, SmbDialect, SmbEncryptionLevel, SmbError, SmbMode, SmbOpenOptions,
    SmbOptions,
};
use std::{
    io::{self, Read, Seek, SeekFrom},
    time::Duration,
};

const FILE_ATTRIBUTE_DIRECTORY: u16 = 0x10;
const FILE_ATTRIBUTE_REPARSE_POINT: u16 = 0x400;

pub struct Smb {
    client: SmbClient,
    base: String,
}

impl Smb {
    /// Connect to `share` on `host` with SMB 2 or later, asking for transport encryption.
    pub fn connect(
        host: &str,
        share: &str,
        base: String,
        username: &str,
        password: Option<&str>,
        timeout: Duration,
    ) -> io::Result<Self> {
        let mut credentials = SmbCredentials::default()
            .server(format!("smb://{host}"))
            .share(format!("/{share}"));
        if !username.is_empty() {
            let (workgroup, user) = username.split_once('\\').unwrap_or(("", username));
            credentials = credentials.username(user).password(password.unwrap_or(""));
            if !workgroup.is_empty() {
                credentials = credentials.workgroup(workgroup);
            }
        }
        let options = SmbOptions::default()
            .min_protocol(SmbDialect::Smb202)
            .encryption_level(SmbEncryptionLevel::Request)
            .no_auto_anonymous_login(!username.is_empty())
            .one_share_per_server(true);
        let client = SmbClient::new(credentials, options).map_err(smb_error)?;
        client.set_timeout(timeout).map_err(smb_error)?;
        let smb = Self { client, base };
        if !smb
            .client
            .stat(smb.path(""))
            .map_err(smb_error)?
            .mode
            .is_dir()
        {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "SMB endpoint is not a directory",
            ));
        }
        Ok(smb)
    }

    fn path(&self, relative: &str) -> String {
        let base = self.base.trim_end_matches('/');
        if relative.is_empty() {
            return if base.is_empty() {
                "/".into()
            } else {
                base.into()
            };
        }
        format!("{base}/{relative}")
    }

    pub fn list(&self, relative: &str) -> io::Result<Vec<Entry>> {
        Ok(self
            .client
            .list_dirplus(self.path(relative))
            .map_err(smb_error)?
            .into_iter()
            .filter(|item| !item.name.is_empty() && !item.name.contains('/'))
            .map(|item| {
                let directory = item.attrs & FILE_ATTRIBUTE_DIRECTORY != 0;
                Entry {
                    name: item.name.into(),
                    inode: None,
                    directory,
                    symlink: item.attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0,
                    size: (!directory).then_some(item.size),
                    modified: Some(item.mtime),
                }
            })
            .collect())
    }

    pub fn stat(&self, relative: &str) -> io::Result<Entry> {
        let stat = self.client.stat(self.path(relative)).map_err(smb_error)?;
        let directory = stat.mode.is_dir();
        Ok(Entry {
            name: relative.rsplit('/').next().unwrap_or("").into(),
            inode: None,
            directory,
            symlink: false,
            size: (!directory).then_some(stat.size),
            modified: Some(stat.modified),
        })
    }

    pub fn read_from(
        &self,
        relative: &str,
        offset: u64,
        read: &mut dyn FnMut(&mut dyn Read) -> io::Result<u64>,
    ) -> io::Result<u64> {
        let mut file = self
            .client
            .open_with(self.path(relative), SmbOpenOptions::default().read(true))
            .map_err(smb_error)?;
        file.seek(SeekFrom::Start(offset))?;
        read(&mut file)
    }

    /// Offset 0 creates the file exclusively; a larger offset continues a file this transfer
    /// created, which must have exactly that size.
    pub fn write_part(&self, relative: &str, offset: u64, input: &mut dyn Read) -> io::Result<u64> {
        let path = self.path(relative);
        let options = SmbOpenOptions::default().write(true).mode(0o644);
        let options = if offset == 0 {
            options.create(true).exclusive(true)
        } else {
            if self.client.stat(&path).map_err(smb_error)?.size != offset {
                return Err(invalid("the partial remote file has an unexpected size"));
            }
            options
        };
        let mut file = self.client.open_with(&path, options).map_err(smb_error)?;
        file.seek(SeekFrom::Start(offset))?;
        let count = io::copy(input, &mut file)?;
        // Closing reports no errors, so confirm what the server stored.
        drop(file);
        if self.client.stat(&path).map_err(smb_error)?.size != offset + count {
            return Err(io::Error::other(
                "the SMB server did not store the complete file",
            ));
        }
        Ok(count)
    }

    pub fn mkdir(&self, relative: &str) -> io::Result<()> {
        self.client
            .mkdir(self.path(relative), SmbMode::from(0o755))
            .map_err(smb_error)
    }

    pub fn delete(&self, relative: &str, directory: bool) -> io::Result<()> {
        let path = self.path(relative);
        if directory {
            self.client.rmdir(path)
        } else {
            self.client.unlink(path)
        }
        .map_err(smb_error)
    }

    /// Rename when `to` is absent. The check and the rename are separate requests.
    pub fn rename(&self, from: &str, to: &str, target_exists: bool) -> io::Result<()> {
        if target_exists {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        self.client
            .rename(self.path(from), self.path(to))
            .map_err(smb_error)
    }
}

fn smb_error(error: SmbError) -> io::Error {
    match error {
        SmbError::Io(error) => error,
        error => io::Error::other(error.to_string()),
    }
}
