# Performance measurements

Measured with the optimized CortexIO build on CachyOS, Linux 7.3.8, Qt 6.12.1 and an AMD Ryzen 7 9800X3D. Temporary fixtures were on tmpfs. Numbers are from one machine and will vary with storage, compositor and Qt rendering backend.

## Offscreen desktop

Qt used its software backend without opening any window on the interactive desktop. Values are medians of three warm runs after an initial run. Window time ends when QML creates the window. Listing time ends when its initial sorted model is published. These are milestones within the program, separate from first presented frame latency. CPU is sampled across two idle seconds and expressed as a percentage of one core.

| Entries | Window | Listing | RSS | PSS | Sampled idle CPU |
|---:|---:|---:|---:|---:|---:|
| 128 | 59.2 ms | 68.7 ms | 91.5 MiB | 41.7 MiB | 0.00% |
| 100,000 | 64.7 ms | 115.6 ms | 104.8 MiB | 51.5 MiB | 0.00% |
| 1,000,000 | 65.0 ms | 489.2 ms | 208.9 MiB | 159.0 MiB | 0.00% |

RSS includes shared Qt and other library mappings. The 80 MB idle RSS goal was missed even in the small directory. PSS apportions the shared mappings. Large directories use more memory because the active listing keeps entry names and the complete sort order. Delegate virtualization bounds the number of loaded visual rows, and workers take enumeration and sorting off the GUI thread. The measurements do not measure worst-case interactive latency during enumeration.

## Isolated Wayland

A separate virtual KWin compositor with the default Qt graphics backend showed a 102.4 ms window milestone and a 126.8 ms ready listing for 128 entries. The median RSS was 195.3 MiB and the PSS was 80.2 MiB. Sampled idle CPU was 1.00% of one core. This setup includes graphics/backend overhead that the offscreen software run avoids.

## Core

| Workload | Result |
|---|---:|
| Enumerate 100,000 entries without full metadata | 19.4 ms |
| Enumerate 100,000 entries with full metadata | 57.0 ms |
| Enumerate 1,000,000 entries without full metadata | 233.3 ms |
| Enumerate 1,000,000 entries with full metadata | 606.5 ms |
| Create TAR.ZST from 512 MiB of incompressible input, tmpfs | 0.12 s |
| Extract that TAR.ZST, tmpfs | 0.11 s |

Enumeration excludes fixture creation, sorting and UI updates. Peak RSS is the running maximum for the standalone benchmark process.

## Copies, archive indexes and thumbnails

Measured on the same machine with warm page caches; dropping caches needs root. The streaming benchmark now uses incompressible data and flushes its fixture before timing. `TMPDIR` selects the filesystem.

| Workload | Before | After |
|---|---:|---:|
| Copy 512 MiB, btrfs | 0.12 s | 0.005 s (reflink, shared extents) |
| Copy 512 MiB, tmpfs | 0.08 s | 0.085 s (`copy_file_range`) |
| Copy 5,000 small files in 50 folders, btrfs | 27.43 s | 0.074 s |
| Copy 5,000 small files in 50 folders, tmpfs | 0.05 s | 0.049 s |
| Reopen 512 MiB + 5,000-member TAR.ZST index | 0.075 s scan | 0.001 s saved index |
| Open a 4.7 MB TAR.XZ of 250 MB text and 3,000 files in the app, offscreen, to ready listing | 1,061 ms first start | 77 ms second start |

The small-file copy was dominated by one `fsync` per file; one `syncfs` before publication gives the same durability for the published tree. Peak RSS of the archive steps is about 185 MiB, from multithreaded zstd on incompressible input.

Thumbnails for 24 JPEG images of 3440×1440 and 24 PNG images of 1000×563 in the grid, measured from delegate creation to the last ready image in the isolated KWin compositor. Two cores means `taskset -c 0,1`.

| | 16 cores | 2 cores |
|---|---:|---:|
| Before (Qt image loader, no persistent cache) | 330 ms | 324 ms |
| After, empty thumbnail cache | 92 ms | 358 ms |
| After, filled thumbnail cache | 31 ms | 33 ms |

io_uring was prototyped for the metadata pass of a listing: `IORING_OP_STATX` in batches of 1,024 against the `statx` loop for 100,000 entries on btrfs. It took 47 ms instead of 53 ms on 16 cores and 63 ms instead of 55 ms on two cores, below the 25% threshold set in advance, and was not adopted.

## Reproduce

```sh
cargo build --release --frozen
python3 benches/desktop.py --entries 128
python3 benches/desktop.py --entries 100000
python3 benches/desktop.py --entries 1000000
cargo bench --locked --no-default-features --bench enumeration -- 100000
cargo bench --locked --no-default-features --bench enumeration -- 1000000
TMPDIR=/path/on/btrfs cargo bench --locked --no-default-features --bench streaming
TMPDIR=/path/on/tmpfs cargo bench --locked --no-default-features --bench streaming
```

The desktop benchmark defaults to Offscreen and uses temporary configuration and runtime directories. Its optional `--virtual-wayland-socket` accepts a socket in a separate compositor runtime directory.
