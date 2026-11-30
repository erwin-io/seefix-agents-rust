# SEEFIX Agents Rust

**Migration in progress. Not a drop-in replacement.** This first increment provides native priority scoring, pooled PostgreSQL diagnostics and an asynchronous Ollama transport. No production queue consumers or business endpoints are implemented yet. The diagnostic listener uses loopback port 8001 and refuses startup unless explicitly enabled. Keep the original Python service on port 8000.

## Development validation
Install stable Rust and the Windows MSVC build tools. Run cargo test. For diagnostics only, configure DATABASE_URL and the existing Ollama settings in a local .env (never commit it), set SEEFIX_RUST_DEVELOPMENT_ONLY=1 and run cargo run --release. GET http://127.0.0.1:8001/health always reports degraded until actual workers exist.

## Release gates
Port all source workflows, typed validation, safety policy, image processing, SQL claim and attempt fences, assistant safety, HTTP status and payload parity, DB SSL settings, inference priority, retries and monitoring. Run original dependent API and UI contract suites, disposable PostgreSQL concurrency tests and real Ollama quality/performance comparisons before enabling port 8000. Never run both production queue consumers against the same database.
