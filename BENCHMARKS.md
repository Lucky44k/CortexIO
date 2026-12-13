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
| Copy a 512 MiB input | 0.06 s, 3,488 KiB peak RSS |
| Create TAR.ZST from a 512 MiB input | 0.08 s, 7,336 KiB peak RSS |
| Extract TAR.ZST to 512 MiB | 0.09 s, 7,336 KiB peak RSS |

Enumeration excludes fixture creation, sorting and UI updates. Streaming uses a sparse zero-filled input on tmpfs, so the timings are unsuitable as estimates for physical disks or incompressible data. Peak RSS is the running maximum for the standalone benchmark process.

## Reproduce

```sh
cargo build --release --frozen
python3 benches/desktop.py --entries 128
python3 benches/desktop.py --entries 100000
python3 benches/desktop.py --entries 1000000
cargo bench --locked --no-default-features --bench enumeration -- 100000
cargo bench --locked --no-default-features --bench enumeration -- 1000000
cargo bench --locked --no-default-features --bench streaming
```

The desktop benchmark defaults to Offscreen and uses temporary configuration and runtime directories. Its optional `--virtual-wayland-socket` accepts a socket in a separate compositor runtime directory.
