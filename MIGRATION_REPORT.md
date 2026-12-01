# Migration status

**Development only. Production readiness is pending.**

This migration continues from Rust commit `08fe750ecbb63606903809d50d89774b1f904f48`. The reference Python behavior comes from `ff2af6459985d82290bedd8838c43adb99e06862`.

## Native implementations

- Axum and Tokio on loopback port 8000 by default, shared Reqwest client, and SQLx PostgreSQL pooling.
- Root and health, authenticated report and completion status, assistant, procurement package preview, both work-order previews, work-order review, and manual workflow monitoring.
- The assistant uses API-supplied facts, validates model output, removes links from model prose, and supplies fallback responses. Ollama supports bounded context retries, prioritizes queued job calls over interactive calls, and logs load, prompt, and generation timings. The default model remains `qwen3-vl:2b-instruct-q4_K_M`.
- Workflow monitor SQL runs in one transaction and serializes concurrent native passes. Work-order review writes variance and a deduplicated outbox event in the same transaction. Both writes require a development opt-in. The background monitor respects its existing enabled and interval settings once writes are enabled.
- Standalone JPEG, PNG, and WebP preprocessing accepts orientation metadata and resizes images. Report and completion inference have yet to integrate it.

## Validation

| Gate | Result |
| --- | --- |
| Rust validation | 14 unit and HTTP tests passed, and the Linux release build passed |
| Disposable PostgreSQL | Dedicated test passed for procurement package and work-order previews, overlapping Work Order reviews, deduplicated outbox writes, overlapping monitor calls, and rollback after a late SQL failure |
| Python–Rust HTTP parity | Eight earlier read-path comparisons passed on the supplied schema. Eleven newer comparisons passed against isolated workflow fixtures and a mock Ollama server, excluding clock-dependent fields |
| API-to-Rust compatibility | The unchanged Node API Agent client successfully called assistant, procurement package preview, procurement work-order preview, and monitoring |
| Dependent baseline suites | API 136 passed and 12 skipped. Worker 44 passed and 3 skipped. Web admin 216 passed. Mobile reporter 202 passed. Live full-stack compatibility remains pending |
| Windows startup | The original startup probe timed out. The corrected probe passed in GitHub Actions run 46569584942 for the diagnostic build |
| Performance | The previous serial report-status benchmark passed. See [PERFORMANCE_BENCHMARK.md](PERFORMANCE_BENCHMARK.md). Real Qwen and full workflow performance remain unmeasured |

The attached September schema predates `dbo.MaintenanceReviews` and newer work-order columns. Workflow validation used disposable fixtures matching the current query columns. Full-schema tests still require a current production-equivalent schema in an isolated database. Status timestamp parity was tested with UTC, and PostgreSQL keyword DSNs, exact malformed-UUID error-body parity, and deployment TLS are pending.

## Remaining production scope

- Port initial report and completion processing, maintenance drafting, assessment regeneration, and all four queue workers. Verify claims, stale recovery, backoff, retries, and attempt fencing against the migrated database.
- Port procurement clarification and integrate image downloading, preprocessing, typed inspection and completion safety policy, prioritization, corrective structured-output prompts, and end-to-end metrics.
- Validate the current database contracts and full API, worker, web, and mobile workflows with the replacement. Benchmark the retained Qwen model with the same inputs and settings on both services.
- Keep the existing Python service in production pending those cutover gates.
