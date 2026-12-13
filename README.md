# CortexIO

**A fast, Linux-native file manager for local folders, archives and network shares.**
Built with Rust and Qt 6 Quick, with the familiar layout of Windows Explorer and the KDE integration of Dolphin.

![Details view in dark mode](docs/screenshots/details-dark.png)

## Highlights

- **One window for everything.** Local folders, ZIP/7Z/TAR archives and SFTP, FTP(S), SMB and WebDAV connections open in the same tabbed view, with breadcrumbs, search and a places sidebar.
- **Archives built in.** Browse, extract, verify and create 7Z, ZIP, TAR, TAR.GZ, TAR.XZ and TAR.ZST. AES-256 encryption for 7Z and ZIP, multithreaded compression.
- **Network transfers that survive drops.** Copy between folders and servers, even server to server. Interrupted transfers resume from the last byte; visited folders stay browsable offline.
- **Fast on any disk.** Reflink copies on btrfs and XFS, a persistent archive index and thumbnails shared with Dolphin. Caches size themselves to the free memory.
- **Safe by design.** Nothing is overwritten silently, cancelled work leaves no partial files, TLS certificates and SSH host keys are verified, and passwords stay in the system keyring.
- **At home on Plasma.** System icons and palette, Nordic green accent, light and dark mode, and an entry under *Default Applications* for files and archives.

![Icon view in light mode](docs/screenshots/icons-light.png)

## Install

Download the package for your system from the [latest release](https://github.com/Lucky44k/CortexIO/releases/latest).

| System | Package | Install |
|---|---|---|
| Arch Linux, CachyOS, Manjaro | `cortexio-0.1.0-1-x86_64.pkg.tar.zst` | `sudo pacman -U cortexio-0.1.0-1-x86_64.pkg.tar.zst` |
| Fedora 43, 44, 45 | `cortexio-0.1.0-1.fcXX.x86_64.rpm` (XX = your Fedora version) | `sudo dnf install ./cortexio-0.1.0-1.fcXX.x86_64.rpm` |
| Other distributions | `cortexio-0.1.0-x86_64-linux.tar.gz` | extract, then `./install.sh` (current user only) |

The archive is built on Arch Linux and needs a similarly current system: glibc 2.39, OpenSSL 4, Qt 6 (base, declarative, svg, wayland), libssh2, smbclient, xz, zlib and zstd. `./install.sh --uninstall` removes it again. After installing, CortexIO can be chosen as file manager and archive manager in your desktop's default applications.

## Usage

| Action | Keys |
|---|---|
| Address bar, search | Ctrl+L, Ctrl+F |
| New tab, close tab | Ctrl+T, Ctrl+W |
| Copy, cut, paste, select all | Ctrl+C, Ctrl+X, Ctrl+V, Ctrl+A |
| Rename, refresh | F2, F5 |
| Move to Trash, delete permanently | Delete, Shift+Delete |

- **Archives:** double-click to browse. The **Archive** entry of the item menu compresses the selection (optionally with a password) and extracts archives here or into a new folder.
- **Connections:** choose **Add connection…** in the sidebar and enter `sftp://host/path`, `ftps://host`, `smb://host/share` or `https://host/webdav/`. Addresses copied from Dolphin, such as `webdavs://user@host/…`, work as well. SFTP uses your SSH agent and requires the host key in `~/.ssh/known_hosts`; passwords are stored in the system keyring. Plain `ftp://` must be confirmed because it is unencrypted.
- **Transfers:** copy in one tab and paste in another, between any two locations. If a connection drops, **Resume** continues and **Discard** removes the partial copy.
- **Offline:** visited network folders remain browsable without a connection. **Make available offline** keeps read-only copies of files and folders.

## Build from source

On Arch-based systems:

```sh
sudo pacman -S --needed base-devel rust qt6-base qt6-declarative qt6-svg qt6-wayland breeze-icons glib2 libssh2 openssl smbclient xz zlib zstd
cargo build --release --locked
./target/release/cortexio
```

`makepkg` in `packaging/` builds the Arch package. Run the tests with `cargo test --locked`.

## License

GPL-3.0-only. The bundled folder icons are derived from KDE's Breeze icons (LGPL-3.0-or-later).
