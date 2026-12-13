# Contributing

Build with the dependencies in the README. Keep changes scoped to a user-facing need or a correctness issue. Record the smallest reproduction for any filesystem bug and use temporary directories or disposable remote endpoints.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

## Design rules

- Keep the boundary between the Qt interface, the Rust controller and the capability-aware backends. Resolve operations through the selected backend, keep blocking I/O off the GUI thread and bound worker concurrency and queues.
- Use native Linux path bytes in the core; display text may be lossy. Use raw paths or escaped file URLs for actions and never a display label as an identifier.
- Preserve no-overwrite publication, cancellation cleanup and explicit confirmation of destructive actions. Never use cached entries to authorize changes. Exercise symlinks, existing destinations, failures and cancellation in isolated tests.
- Validate TLS certificates and SSH host keys. Keep credentials in the system keyring and never serialize passwords or pass them as process arguments. External actions stay disabled until the user approves them.
- Prefer the standard library, Qt, existing helpers and maintained focused libraries over new dependencies, background services or speculative options.
- Publish performance numbers together with the command and environment that produced them.
- Test interface changes with `QT_QPA_PLATFORM=offscreen` or a separate virtual Wayland compositor with its own runtime directory, never with your desktop session, configuration or clipboard.

## Testing

Core-only tests can run with `cargo test --locked --no-default-features`. Test UI changes under Wayland when possible. Use an isolated `XDG_CONFIG_HOME` and a temporary directory to test write and delete actions. See the architecture and plugin notes before extending backend or action support. Contributions are licensed GPL-3.0-only.

The remote integration tests tagged `#[ignore]` require disposable fixtures. Set `CORTEXIO_TEST_REMOTE_ENDPOINT` and `CORTEXIO_TEST_REMOTE_USERNAME` and run the intended test explicitly. Use an isolated home, host trust store and SSH agent or keyring. Run the default test suite without those fixtures to check validation, cancellation and handshake failures without production credentials.

For local startup and timing checks, `python3 benches/desktop.py` opens CortexIO offscreen with temporary state. Use a private virtual compositor socket for Wayland-specific checks.
