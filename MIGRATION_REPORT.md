# Migration status

**Development only. Production readiness is pending.**

The baseline is Rust commit `08fe750ecbb63606903809d50d89774b1f904f48`. The Python behavior examined comes from `ff2af6459985d82290bedd8838c43adb99e06862`.

The native service uses Axum and Tokio on loopback port 8000 by default, one reusable Reqwest client for Ollama, and a lazy SQLx PostgreSQL pool. It implements the root and health routes and the authenticated report and completion status reads. The standalone image preprocessing module accepts JPEG, PNG and WebP, applies orientation and resizes to bounded dimensions. Inference workflows have yet to integrate it. The local launcher requires diagnostic mode and health always reports degraded.

## Validation

| Gate | Result |
| --- | --- |
| Rust test suite | 9 passed on Linux |
| Locked release build | Passed on Linux |
| HTTP contract and mock Ollama | Passed for authentication, UUID rejection status, bounded DB failure, health, model lookup and structured transport options |
| Disposable PostgreSQL and Python parity | Eight matching HTTP status and JSON comparisons using the supplied schema, including populated report and completion status responses, microsecond timestamps, missing records, and rejected authentication |
| API tests | 136 passed, 12 skipped by the suite |
| Worker tests | 44 passed, 3 skipped by the suite |
| Web admin tests | 216 passed |
| Mobile reporter tests | 202 passed |
| Windows startup | CI smoke test defined, execution pending |
| Queue concurrency and attempt fencing | Pending native queue consumers |
| Real Qwen benchmark and model parity | Pending native inference workflows |

The HTTP parity sample used PostgreSQL with a UTC session setting. Exact malformed-UUID error-body parity remains unverified. The populated completion fixture isolated status serialization from work-order lifecycle triggers. SQLx uses UTC for returned timestamps, so an existing non-UTC PostgreSQL session can produce a different offset string in Python. PostgreSQL URI configuration is supported in this increment. Libpq keyword DSNs and TLS against a configured production-equivalent certificate chain are unverified.

## Remaining production scope

- Port report and completion processing, maintenance drafting, assessment regeneration and all four polling workers with durable transactions, retries and attempt fences.
- Port procurement and clarification, work-order previews and review, workflow assistant, and monitoring.
- Integrate validated image download, preprocessing, typed inspection safety policies, inference scheduling and corrective retries. Add stage and inference timing metrics and verify report prioritization against source fixtures.
- Validate API-to-Agent calls and the full web and mobile workflows against the replacement. Validate current migrated database contracts and queue semantics with the API and worker suites against isolated databases.
- Execute native Windows startup and end-to-end performance tests on the retained Qwen model. See [PERFORMANCE_BENCHMARK.md](PERFORMANCE_BENCHMARK.md) for the read-path baseline.
