# Architecture

## Desktop toolkit decision

CortexIO uses Qt 6 Quick Controls with CXX-Qt. Qt provides Wayland integration, high-DPI scaling, themed icons, keyboard focus and desktop accessibility. QML provides custom layouts with virtualized list and grid delegates. CXX-Qt keeps the controller and filesystem code in Rust. This choice adds generated C++ glue, Qt build tools and distribution dependencies. Release resources are embedded in the binary.

Slint supports Wayland through winit and Qt and has a straightforward Rust API. Its winit backend can reduce system dependencies, while its Qt backend can use native styling. Qt Quick was selected for its established KDE desktop integration, mature item views and accessibility tooling. Performance and accessibility still require validation on the target desktop.

- [KDAB CXX-Qt documentation](https://kdab.github.io/cxx-qt/book/)
- [Slint rendering and windowing backends](https://docs.slint.dev/latest/docs/slint/guide/backends-and-renderers/backends_and_renderers/)
- [Qt Quick accessibility API](https://doc.qt.io/qt-6/qml-qtquick-accessible.html)

## Implementation order

1. Define the VFS contracts and local operation engine.
2. Connect Qt Quick to the Rust controller and deliver the local browsing flow.
3. Attach archive and network backends to the same entry model.
4. Add caching, extension discovery, verification, benchmarks and packaging.

The controller owns tab histories and dispatches blocking filesystem and protocol APIs to bounded workers. Qt consumes a virtualized model and sends user actions to the controller. Paths use native bytes in the Rust core. The UI receives display strings and acts on row indices.

Backends expose only operations they can implement safely. Local operations publish copied trees from a same-directory staging area with atomic no-replace semantics. Files are cloned with FICLONE where the filesystem shares extents, else copied with `copy_file_range` in 16 MiB steps, else through a buffer; one `syncfs` before publication replaces a sync per file. Network transfers encrypt in the process, so they gain nothing from in-kernel copies. Archive extraction stages all output and rejects unsafe entry types. Remote operations preserve transport trust checks. Listings and indexes can be cached in memory. Mutations use current backend state.

Transfers between locations run through `transfer.rs`, which needs only a few primitives per transport in `remote.rs`: list, read from an offset, write a part from an offset, create a folder, delete and a no-replace rename. SFTP and WebDAV write a hidden part and publish it with an atomic no-replace rename. FTP (`ftp.rs`) has no such rename, so it checks the target immediately before renaming. SMB (`smb.rs`) cannot be renamed safely because libsmbclient deletes an existing target, so its files are created exclusively under their final name. Each transfer opens its own connections, which FTP needs for its single data channel. The engine records the folders it created, the files it published and the parts in progress. A lost connection keeps that record for Resume, which continues a part when the source size and modification time are unchanged. Cancellation, other failures and Discard remove only what the record lists.

`offline.rs` keeps per-connection data under the XDG cache directory in a 0700 folder named after a hash of endpoint and username. It saves every remote listing that was read online and shows it read-only when the server cannot be reached, never for authentication, certificate or input errors. Files made available offline are read-only copies, limited to 10 GiB per connection.

## Runtime and limits

The controller keeps directory histories and view settings, with one active listing shared by the virtualized Qt delegates. Local and remote listing workers have separate latest-request mailboxes so a network timeout does not block navigation to local files. Workers discard obsolete results. The filesystem watcher invalidates local listings, with refresh deferred while an item selection is active. Visible rows request metadata asynchronously. Thumbnails come from an asynchronous image provider (`thumbnails.h`) on a pool of at most half the cores, capped at four. It reads and writes the freedesktop cache in `${XDG_CACHE_HOME}/thumbnails` at 128 or 256 pixels, validated by URI and modification time, so Dolphin and CortexIO share their work. PostScript and PDF are excluded because their readers run Ghostscript or render documents.

Listing caches take 1/256 of the available memory within 4 to 64 MiB per listing worker, and the minimum while less than a tenth of the memory is available. Name listings are keyed by the folder modification time; listings sorted by size or date and remote listings expire after six seconds. A refresh drops only the refreshed location. Archive indexes are keyed by file identity, length and modification time, with a budget of 4 to 32 MiB chosen the same way, and are saved under `${XDG_CACHE_HOME}/cortexio/archives` (64 MiB, least recently used removed first). Listing never takes a password, so saved indexes hold only names an archive shows without one. An io_uring prototype for batched `statx` was measured and dropped: 11% faster on 16 cores and 15% slower on two. Oversized indexes are skipped and that archive remains browsable through streaming scans. The 8 GiB TAR expanded-stream and archive extraction limits, 100,000-member cap and bounded decoder window sizes constrain archive processing. Archive passwords live only in the request that uses them; a password error keeps the extraction request, without the password, for one retry. A displayed large directory owns its complete entry set and sort order independently of its cache budget.

Linux file changes dispatch on a single foreground operation worker. Std blocking APIs and protocol-specific clients run off the Qt thread. The remote HTTP library uses Tokio internally. Filesystem progress and cancellation are cooperative. Deletion uses descriptor-relative traversal to avoid following symlinks or crossing mount boundaries. A batch that stops partway can leave earlier items committed. Configuration writes are staged, atomic and flushed at shutdown.
