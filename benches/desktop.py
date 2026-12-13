"""Measure release startup and listing latency with a disposable directory."""

import argparse
import os
from pathlib import Path
import selectors
import statistics
import subprocess
import tempfile
import time


def counters(pid):
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    rss = next(line.split()[1] for line in Path(f"/proc/{pid}/status").read_text().splitlines()
               if line.startswith("VmRSS:"))
    pss = next(line.split()[1] for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines()
               if line.startswith("Pss:"))
    return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK"), int(rss), int(pss)


def measure(binary, folder, config, runtime, socket):
    env = dict(os.environ, XDG_CONFIG_HOME=str(config), XDG_RUNTIME_DIR=str(runtime), CORTEXIO_MEASURE="1")
    for key in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DBUS_SESSION_BUS_ADDRESS"):
        env.pop(key, None)
    if socket:
        env.update(QT_QPA_PLATFORM="wayland", WAYLAND_DISPLAY=socket)
    else:
        env.update(QT_QPA_PLATFORM="offscreen", QT_QUICK_BACKEND="software")
    with subprocess.Popen([binary, folder], stderr=subprocess.PIPE, env=env) as process:
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(process.stderr, selectors.EVENT_READ)
                events = {}
                output = b""
                while "listing-ready" not in events:
                    if not selector.select(15):
                        raise RuntimeError(f"Timed out waiting for listing: {output!r}")
                    chunk = os.read(process.stderr.fileno(), 4096)
                    if not chunk:
                        raise RuntimeError(f"CortexIO exited: {output!r}")
                    output += chunk
                    for line in output.decode(errors="replace").splitlines():
                        fields = line.split()
                        if len(fields) == 4 and fields[0] == "cortexio" and fields[3] == "ms":
                            events[fields[1]] = float(fields[2])

            time.sleep(0.5)
            first, _, _ = counters(process.pid)
            start = time.monotonic()
            time.sleep(2)
            last, rss_kib, pss_kib = counters(process.pid)
            cpu = (last - first) / (time.monotonic() - start) * 100
            return events["window-loaded"], events["listing-ready"], rss_kib / 1024, pss_kib / 1024, cpu
        finally:
            process.terminate()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--entries", type=int, default=128)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--virtual-wayland-socket", type=Path,
                        help="absolute socket path in a private KWin runtime directory")
    parser.add_argument("--binary", default="target/release/cortexio")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="cortexio-bench-") as root:
        folder = Path(root) / "entries"
        folder.mkdir()
        for number in range(args.entries):
            (folder / f"entry-{number:07}.txt").touch()
        config = Path(root) / "config"
        runtime = Path(root) / "runtime"
        runtime.mkdir(mode=0o700)
        socket = args.virtual_wayland_socket
        if socket:
            current_socket_dir = os.environ.get("XDG_RUNTIME_DIR")
            if not socket.is_absolute() or not socket.is_socket() or (
                current_socket_dir and socket.parent.resolve() == Path(current_socket_dir).resolve()
            ):
                parser.error("Provide a socket within a separate virtual compositor runtime directory")
            runtime = socket.parent
        measure(args.binary, folder, config, runtime, socket.name if socket else None)
        results = [measure(args.binary, folder, config, runtime, socket.name if socket else None)
                   for _ in range(args.runs)]
    window, listing, rss, pss, cpu = map(statistics.median, zip(*results))
    print(f"{args.entries:,} entries, {args.runs} warm runs: window {window:.1f} ms, "
          f"listing {listing:.1f} ms, RSS {rss:.1f} MiB, PSS {pss:.1f} MiB, idle CPU {cpu:.2f}%")


if __name__ == "__main__":
    main()
