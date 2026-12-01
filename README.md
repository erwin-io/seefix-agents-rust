# SEEFIX Agents Rust

The development service provides diagnostics, report and completion status, the fact-only assistant, procurement package preview and clarification drafting, work-order previews and review, workflow monitoring, and an opt-in completion worker. Initial report assessment, maintenance drafting, and reassessment are available through opt-in workers. See [MIGRATION_REPORT.md](MIGRATION_REPORT.md).

## Start on an isolated test environment

1. Install stable Rust. On Windows, install the Visual Studio C++ build tools.
2. Copy `.env.example` to `.env`, set `DATABASE_URL` to an isolated SEEFIX test database and set `SEEFIX_AGENT_API_KEY` to a test key.
3. On Windows, run `run_windows.bat`. On Linux, set `SEEFIX_RUST_DEVELOPMENT_ONLY=1` and run `cargo run --release --locked`.
4. Check `http://127.0.0.1:8000/health`. Read-only diagnostics report `degraded`. With all workers enabled, health also checks database connectivity, Ollama, and the configured model. Set `SEEFIX_RUST_PORT=8001` if port 8000 is occupied.

Run `cargo test --locked` and `cargo build --release --locked`, or run `validate_windows.bat` on Windows. The Windows validation command uses port 8000 for a smoke test and requires that port to be free.

To test review persistence and workflow monitoring, set `SEEFIX_RUST_ALLOW_WORKFLOW_WRITES=1` with an isolated test database. `SEEFIX_WORKFLOW_MONITOR_ENABLED` controls the background monitor and `SEEFIX_WORKFLOW_MONITOR_SECONDS` sets its polling interval. The manual monitor route also requires the write opt-in. Set `SEEFIX_RUST_ENABLE_COMPLETION_WORKER=1` as well to test completion processing on the isolated database. Set `SEEFIX_RUST_ENABLE_REPORT_WORKERS=1` to test initial report processing, draft generation, and reassessment. Apply the baseline schema and current API migrations to the isolated database before enabling workers. Use a single Agent service per test queue.

The PostgreSQL test needs a newly created loopback database named `seefix_workflow_test`. Set `SEEFIX_WORKFLOW_TEST_DATABASE_URL` and run `cargo test --locked --test postgres_workflows -- --ignored`. CI provisions its own PostgreSQL service for this test.

The compatible API schema and interactive documentation are available at `/openapi.json`, `/docs`, and `/redoc`.

## Production cutover and rollback

Cutover requires the full route and database parity suite, isolated queue concurrency and fencing tests, Windows startup, and a measured comparison with the Python service on the shared Qwen model. Keep the production service on Python while those gates are open.

After those gates pass, stop the Python Agent and verify its workers have exited before starting Rust on loopback port 8000. Verify database, Ollama and worker health, then exercise the production API health check. On rollback, stop Rust and verify its workers have exited before restarting Python with its existing settings. Use the established stale-attempt recovery for any job interrupted while processing.
