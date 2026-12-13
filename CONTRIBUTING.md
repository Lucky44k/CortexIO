# Contributing

Build with the dependencies in the README. Keep changes scoped to a user-facing need or a correctness issue. Record the smallest reproduction for any filesystem bug and use temporary directories or disposable remote endpoints.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Core-only tests can run with `cargo test --locked --no-default-features`. Test UI changes under Wayland when possible. Use an isolated `XDG_CONFIG_HOME` and a temporary directory to test write and delete actions. See the architecture and plugin notes before extending backend or action support. Contributions are licensed GPL-3.0-only.

The remote integration tests tagged `#[ignore]` require disposable fixtures. Set `CORTEXIO_TEST_REMOTE_ENDPOINT` and `CORTEXIO_TEST_REMOTE_USERNAME` and run the intended test explicitly. Use an isolated home, host trust store and SSH agent or keyring. Run the default test suite without those fixtures to check validation, cancellation and handshake failures without production credentials.

For local startup and timing checks, `python3 benches/desktop.py` opens CortexIO offscreen with temporary state. Use a private virtual compositor socket for Wayland-specific checks.
