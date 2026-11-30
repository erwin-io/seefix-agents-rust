# SEEFIX Agents Rust

This migration increment provides read-only diagnostics and the report and work order completion status endpoints. The native workers and the remaining business endpoints are pending. See [MIGRATION_REPORT.md](MIGRATION_REPORT.md).

## Start on an isolated test environment

1. Install stable Rust. On Windows, install the Visual Studio C++ build tools.
2. Copy `.env.example` to `.env`, set `DATABASE_URL` to an isolated SEEFIX test database and set `SEEFIX_AGENT_API_KEY` to a test key.
3. On Windows, run `run_windows.bat`. On Linux, set `SEEFIX_RUST_DEVELOPMENT_ONLY=1` and run `cargo run --release --locked`.
4. Check `http://127.0.0.1:8000/health`. Diagnostics report `degraded` because the workers are inactive. Set `SEEFIX_RUST_PORT=8001` if port 8000 is occupied.

Run `cargo test --locked` and `cargo build --release --locked`, or run `validate_windows.bat` on Windows.

## Production cutover and rollback

Cutover requires the full route and database parity suite, isolated queue concurrency and fencing tests, Windows startup, and a measured comparison with the Python service on the shared Qwen model. Keep the production service on Python while those gates are open.

After those gates pass, stop the Python Agent and verify its workers have exited before starting Rust on loopback port 8000. Verify database, Ollama and worker health, then exercise the production API health check. On rollback, stop Rust and verify its workers have exited before restarting Python with its existing settings. Use the established stale-attempt recovery for any job interrupted while processing.
