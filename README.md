# CortexIO

**A fast, Linux-native file manager for local folders, archives and network shares.**
Built with Rust and Qt 6 Quick, with the familiar layout of Windows Explorer and the KDE integration of Dolphin.

![Details view in dark mode](docs/screenshots/details-dark.png)

## Highlights

- **One window for everything.** Local folders, ZIP/7Z/TAR archives and SFTP, FTP(S), SMB and WebDAV connections open in the same tabbed view, with breadcrumbs, search and a places sidebar.
- **Archives built in.** Browse, extract, verify and create 7Z, ZIP, TAR, TAR.GZ, TAR.XZ and TAR.ZST. AES-256 encryption for 7Z and ZIP, multithreaded compression.
- **Network transfers that survive drops.** Copy between folders and servers, even server to server. Interrupted transfers resume from the last byte; visited folders stay browsable offline.
- **Fast on any disk.** Reflink copies on btrfs and XFS, one flush per copy instead of one per file, a persistent archive index and thumbnails shared with Dolphin. Caches size themselves to the free memory.
- **Safe by design.** Nothing is overwritten silently, cancelled work leaves no partial files, TLS certificates and SSH host keys are verified, and passwords stay in the system keyring.
- **At home on Plasma.** System icons and palette, Nordic green accent, light and dark mode, and an entry under *Default Applications* for files and archives.

![Icon view in light mode](docs/screenshots/icons-light.png)

## Install

**Arch Linux and derivatives:** download `cortexio-0.1.0-1-x86_64.pkg.tar.zst` from the [latest release](https://github.com/Lucky44k/CortexIO/releases/latest) and run

```sh
sudo pacman -U cortexio-0.1.0-1-x86_64.pkg.tar.zst
```

**Other distributions:** the release also contains `cortexio-0.1.0-x86_64-linux.tar.gz` with the binary, desktop entry and icon. It needs Qt 6 (base, declarative, svg, wayland), libssh2, OpenSSL, smbclient, xz, zlib and zstd. Run `./install.sh` inside the extracted folder to install for the current user.

## Build from source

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

### Install a local build

For an Arch package, run `cargo fetch --locked` in the checkout, then run `makepkg` from `packaging/`. Install the resulting `cortexio-*.pkg.tar.zst` with `sudo pacman -U <package>`, and uninstall it with `sudo pacman -R cortexio`.

To install for a single user, keep `~/.local/bin` on your PATH and run:

```sh
install -Dm755 target/release/cortexio ~/.local/bin/cortexio
install -Dm644 packaging/cortexio.desktop ~/.local/share/applications/cortexio.desktop
install -Dm644 packaging/cortexio.svg ~/.local/share/icons/hicolor/scalable/apps/cortexio.svg
```

Remove those three files to uninstall. Settings and approved plugins are under `${XDG_CONFIG_HOME:-$HOME/.config}/cortexio` and can be removed separately. Remove saved passwords through the system keyring. CortexIO registers as an available application for its desktop associations and leaves existing defaults in place. In KDE Plasma it then appears under System Settings → Default Applications as a file manager and as an archive manager.

## Documentation

- [Using CortexIO](docs/USAGE.md): navigation, archives, connections, transfers, offline use and external actions
- [Architecture](ARCHITECTURE.md), [Benchmarks](BENCHMARKS.md), [Philosophy](PHILOSOPHY.md)
- [Contributing](CONTRIBUTING.md) and [Changelog](CHANGELOG.md)

## License

GPL-3.0-only. The bundled folder icons are derived from KDE's Breeze icons (LGPL-3.0-or-later).
