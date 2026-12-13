# Changelog

## Unreleased

- Archive submenu in the item menu: compress the selection, extract archives here or into a named folder.
- 7Z browsing, creation and extraction. AES-256 encryption for new 7Z (including names) and ZIP archives; extraction of encrypted 7Z and ZIP archives with a password prompt.
- Multithreaded compression for 7Z, TAR.GZ and TAR.ZST.
- FTP/FTPS and SMB connections; copy and paste between local folders and connections, including server to server.
- Folder transfers with Resume and Discard after a lost connection.
- Offline listings for visited network folders and read-only offline copies.
- Local copies use reflinks (btrfs, XFS) or in-kernel copies, and flush once before publishing instead of once per file.
- Thumbnails for every image format Qt reads, shared with Dolphin through the freedesktop thumbnail cache.
- Archive indexes are kept on disk between sessions.
- Listing caches size themselves by available memory and survive changes to other folders.
- File icons and type names from the shared MIME database, dates as "Today" and "Yesterday" or in the system format.
- Devices named "System", "Boot" or by label and size, with a fill level and details on hover.
- Grid names wrap over two lines; thumbnails have a hairline frame. The status bar shows the size of the selection and the free space.
- Cut, Copy, Rename and Delete appear in the command bar when items are selected.
- CachyOS green accent (#00aa88, mint #00d4a8 in dark mode) for selection, focus, fill levels and the icon size slider.
- Folder icons in the accent color, derived from Breeze (LGPL-3.0-or-later); other icons follow the system theme.
- Listed as file manager and archive manager in Plasma's Default Applications.
- Connection addresses copied from Dolphin work: `webdavs://` and `davs://` mean HTTPS and a user name in the address moves to the username field; errors name the actual problem.
- Explorer/Dolphin-style interface using the system color palette, with an icon size slider.

## 0.1.0

- Initial native Qt Quick desktop and Rust VFS for local, archive, SFTP and WebDAV locations.
- Local editing, clipboard, transfers, Trash, bookmarks and system integration.
- ZIP and TAR family browsing, verification, creation and staged extraction.
- External action manifests with explicit enablement, including an optional ClamAV example.
- Arch package recipe and Linux CI.
