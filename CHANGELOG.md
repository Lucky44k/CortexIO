# Changelog

## 0.1.0 — 2026-12-13

First public release.

- Tabbed Qt Quick interface in the style of Explorer and Dolphin: breadcrumbs, search, places sidebar, details and icon views with an icon size slider, light and dark mode with a Nordic green accent.
- Local file operations with the desktop clipboard, drag and drop, Trash, bookmarks, permissions and properties. Copies use reflinks or in-kernel copies and are published from staging without overwriting.
- Archives: browse, verify, create and extract 7Z, ZIP, TAR, TAR.GZ, TAR.XZ and TAR.ZST; AES-256 encryption for 7Z (including names) and ZIP; multithreaded compression; archive indexes kept on disk between sessions.
- Connections: SFTP, FTP/FTPS, SMB and WebDAV, with keyring passwords and verified host keys and certificates. Copy and paste between folders and servers, including server to server; Resume and Discard after a lost connection; offline listings and offline copies.
- Thumbnails for all image formats Qt reads, shared with Dolphin through the freedesktop cache. File icons and type names from the MIME database, device names with fill levels, selection size and free space in the status bar.
- Listing caches sized by available memory and kept valid by folder modification time.
- Listed as file manager and archive manager in Plasma's Default Applications.
- External actions from JSON manifests with explicit approval, including an optional ClamAV example.
- Arch package recipe, user install script and Linux CI.
