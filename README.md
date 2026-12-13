# CortexIO

CortexIO is a Linux-native file manager built in Rust and Qt 6 Quick. Browse local folders, archives and network connections through the same tabbed window.

## Build and launch

Install a recent stable Rust toolchain, a C++ compiler, pkg-config, Qt 6 Core/Gui, Qt Declarative and Qt SVG, and the development packages for libssh2, OpenSSL, xz, zlib and zstd. Qt's Wayland platform plugin is needed for a native Wayland session. For desktop actions, the application uses GLib's `gio`, util-linux's `lsblk`, UDisks and a supported terminal when installed. Password-backed connections use `secret-tool` and a running Secret Service provider.

On Arch-based systems:

```sh
sudo pacman -S --needed base-devel rust qt6-base qt6-declarative qt6-svg qt6-wayland breeze-icons glib2 libssh2 openssl smbclient xz zlib zstd
cargo fetch --locked
cargo build --release --frozen
./target/release/cortexio
./target/release/cortexio /path/to/folder
```

An archive path or local `file://` URL can also be supplied as the initial location. The lockfile fixes Rust dependencies. With the dependencies fetched and the native toolchain installed, `--frozen` builds offline. On systems with multiple Qt versions set `QMAKE` to the Qt 6 qmake executable.

## Install and uninstall

For an Arch package, run `cargo fetch --locked` in the checkout, then run `makepkg` from `packaging/`. Install the resulting `cortexio-*.pkg.tar.zst` with `sudo pacman -U <package>`, and uninstall it with `sudo pacman -R cortexio`.

To install for a single user, keep `~/.local/bin` on your PATH and run:

```sh
install -Dm755 target/release/cortexio ~/.local/bin/cortexio
install -Dm644 packaging/cortexio.desktop ~/.local/share/applications/cortexio.desktop
install -Dm644 packaging/cortexio.svg ~/.local/share/icons/hicolor/scalable/apps/cortexio.svg
```

Remove those three files to uninstall. Settings and approved plugins are under `${XDG_CONFIG_HOME:-$HOME/.config}/cortexio` and can be removed separately. Remove saved passwords through the system keyring. CortexIO registers as an available application for its desktop associations and leaves existing defaults in place. In KDE Plasma it then appears under System Settings → Default Applications as a file manager and as an archive manager.

## Usage

- Double-click a folder or archive to enter it. Click a breadcrumb to jump to a parent, or press Ctrl+L to type an address. Ctrl+F filters entries in the current folder. Use Ctrl+T and Ctrl+W to manage tabs.
- Use Ctrl+C, Ctrl+X and Ctrl+V for the desktop clipboard, Ctrl+A to select all, F2 to rename, F5 to refresh, Delete for Trash and Shift+Delete for confirmed permanent deletion. Item menus expose properties, permissions, archive actions and enabled plugins.
- Open 7Z, ZIP, TAR, TAR.GZ, TAR.XZ and TAR.ZST directly. The **Archive** submenu of the item menu compresses the selection, extracts selected archives next to them or into a named **new folder**, and verifies archive contents. Relative extraction paths start next to the archive. Compression takes a name, a format and a level of 0–9.
- 7Z and ZIP archives can be created with a password (AES-256). 7Z also encrypts file names; ZIP file names stay visible. Encrypted archives ask for the password when extracted; it is not stored. 7Z, TAR.GZ and TAR.ZST compress on multiple threads; ZIP and TAR.XZ use one.
- Add an `sftp://host[/path]`, `ftps://host[/path]`, `smb://host/share[/path]` or `https://host/webdav/` connection from Network. SFTP requires an independently verified host key already in OpenSSH `known_hosts`, with authentication via an SSH agent or system keyring. WebDAV and FTPS (explicit TLS) use the system TLS trust store and optional keyring-backed passwords; an FTP connection without a username logs in anonymously. SMB uses SMB 2 or later and asks for encryption; a username may carry a domain as `DOMAIN\user`, and without one the share is accessed as guest. Only Kerberos authenticates an SMB server. Unencrypted `ftp://` must be confirmed when the connection is added because it sends the password and files in clear text. Connect by opening the saved location. Use its menu to disconnect.
- Copy items in one location and paste them into another tab to transfer between local folders and connections, including between two servers. Upload and Download transfer files and folders as well. When a connection drops during a transfer, **Resume** continues from the bytes already written if the source is unchanged, and **Discard** removes what the transfer created. Cancelling removes partial output.
- Visited network folders stay browsable when the server is unreachable, read-only and marked with the time they were saved. **Make available offline** keeps read-only copies of files and folders, which then also open with a double-click; **Remove offline copy** deletes them. Offline data lives in `${XDG_CACHE_HOME:-$HOME/.cache}/cortexio/offline`, is limited to 10 GiB of copies per connection and is removed when the connection is forgotten. Edits to offline copies are not synchronised back.

## External actions

Place a JSON manifest in `${XDG_CONFIG_HOME:-$HOME/.config}/cortexio/plugins/` and restart CortexIO. System packages may install manifests in `/usr/share/cortexio/plugins/`. Each manifest defines an `id`, a menu `label`, an absolute `executable`, optional fixed `arguments`, optional `extensions` without leading dots, and optional `min_selection` and `max_selection`. The process receives absolute selected paths after the fixed arguments. Use an end-of-options marker where the executable supports it.

Open the plugin settings and explicitly enable the action. Approval is tied to the manifest content and resets if the manifest changes. Actions run as normal user processes with access to the user's files and environment. There is no plugin sandbox. A process cannot use a Rust plugin ABI.

For ClamAV, copy [the example](examples/clamav.json) into the user plugin directory and approve it after installing ClamAV and its signature data separately. CortexIO runs local scans without adding a ClamAV runtime dependency.

## Verification and limits

See [ARCHITECTURE.md](ARCHITECTURE.md), [CONTRIBUTING.md](CONTRIBUTING.md) and [BENCHMARKS.md](BENCHMARKS.md).

- Copies and archives use staged publication. Local moves use atomic same-filesystem rename and report an error on cross-filesystem moves. Multi-item local copies are published together after every item is staged; moves, and a destination that appears during publication, can leave earlier items finished. Transfers to or from network locations remove what they created when they are cancelled, fail or are discarded.
- Search filters the current listing. XDG user folders are shown when configured. Open With takes an application executable. Native file metadata is loaded for visible rows or when sorting requires it. ZIP supports stored and deflated members. Archive creation and extraction reject links and special files. It enforces member, path and uncompressed size limits documented in the code.
- Remote transfers cover regular files and folders; links are not transferred. SFTP requires server support for exclusive creation and no-replace rename. WebDAV write safety depends on server support for HTTP/WebDAV preconditions, and WebDAV uploads restart instead of resuming. FTP cannot rename without replacing, so CortexIO checks that the destination is absent immediately before publishing; a concurrent writer on the server can still replace it in between. SMB renames delete an existing target, so transfers create SMB files exclusively under their final name, visible while they are written; renaming an SMB item checks the target first and has the same race as FTP. FTP names must be UTF-8, other names are hidden. Implicit FTPS (port 990) is not supported. Unsupported or failed server operations produce an error. Cancellation is cooperative and a current network request can wait for its timeout.
- Archive modification, browsing 7Z archives with encrypted names, RAR, an extension marketplace and WASM plugins are deferred.

License: GPL-3.0-only.
