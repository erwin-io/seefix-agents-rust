# Migration status

**Development only. Production readiness is pending.**

This migration continues from Rust commit `08fe750ecbb63606903809d50d89774b1f904f48`. The reference Python behavior comes from `ff2af6459985d82290bedd8838c43adb99e06862`.

## Native implementations

- Axum and Tokio on loopback port 8000 by default, shared Reqwest client, and SQLx PostgreSQL pooling.
- Root and health, authenticated report and completion status, assistant, procurement package preview and clarification drafting, both work-order previews, work-order review, and manual workflow monitoring, and opt-in completion processing, initial report assessment, draft generation, and reassessment. This covers all 14 explicit application routes and restores the generated OpenAPI and documentation endpoints.
- The assistant uses API-supplied facts, validates model output, removes links from model prose, and supplies fallback responses. Ollama supports bounded context retries, prioritizes queued job calls over interactive calls, and logs load, prompt, and generation timings. Clarification and completion inference use one corrective text-only attempt when typed validation fails. The default model remains `qwen3-vl:2b-instruct-q4_K_M`.
- Workflow monitor SQL runs in one transaction and serializes concurrent native passes. Work-order review writes variance and a deduplicated outbox event in the same transaction. Clarification drafting also persists its draft and a deduplicated outbox event together. These writes require a development opt-in. The background monitor respects its existing enabled and interval settings once writes are enabled.
- The completion worker downloads HTTPS evidence from allowed hosts, checks MIME and size, normalizes the evidence to JPEG, and applies the human-acceptance policy. Completion persistence fences by attempt and business status and writes the result, outbox event, and notification together. Initial assessment and reassessment use the same bounded image preparation and a dedicated image-only retry on inconsistent screening results. The report worker persists priority, history, duplicate candidates, and outbox/notification writes. Draft generation and reassessment use durable claim fencing.

## Validation

| Gate | Result |
| --- | --- |
| Rust validation | 21 unit and HTTP tests passed. The locked Linux release build, formatting check, and Clippy strict check passed |
| Disposable PostgreSQL | Dedicated test passed for procurement package and work-order previews, overlapping Work Order reviews, deduplicated outbox writes, overlapping monitor calls, rollback after a late SQL failure, clarification fallback, concurrent completion claims, stale recovery, and attempt-fenced completion writes |
| Native report workflow smoke test | Passed HTTPS image download and mock Ollama assessment, safety escalation and priority, automatic and direct draft generation, draft regeneration, reassessment, and two persisted report history records. A cancellation during reassessment preserved the previous assessment. The Python service passed the same assertions sequentially on a separate disposable database |
| Native completion smoke test | Passed HTTP queueing, HTTPS download, image preprocessing, mock Ollama inference, supervisor-review enforcement, and fenced persistence against disposable PostgreSQL |
| Python–Rust HTTP parity | Eight earlier read-path comparisons passed on the supplied schema. Twelve newer comparisons passed against isolated workflow fixtures and a mock Ollama server, excluding clock-dependent fields |
| API-to-Rust compatibility | The unchanged Node API Agent client successfully called assistant, procurement package preview, clarification drafting, procurement work-order preview, and monitoring |
| Dependent baseline suites | API 136 passed and 12 skipped. Worker 44 passed and 3 skipped. Web admin 216 passed. Mobile reporter 202 passed. Live full-stack compatibility remains pending |
| Windows startup | The original startup probe timed out. The corrected probe passed in GitHub Actions run 46569584942 and the Windows, Linux, and PostgreSQL jobs passed in run 46570918093 for the earlier workflow increment |
| Performance | The previous serial report-status benchmark passed. See [PERFORMANCE_BENCHMARK.md](PERFORMANCE_BENCHMARK.md). Real Qwen and full workflow performance remain unmeasured |

The attached September schema predates `dbo.MaintenanceReviews` and newer work-order columns. Workflow validation used disposable fixtures matching the current query columns. Full-schema tests still require a current production-equivalent schema in an isolated database. Status timestamp parity was tested with UTC, and PostgreSQL keyword DSNs, exact malformed-UUID error-body parity, and deployment TLS are pending. The HTTPS smoke test used the operating system trust store and a public sample JPEG. It used a mocked model response.

## Remaining production validation

- Validate on a current production-equivalent schema in an isolated database. The report smoke test applied the API queue migrations to the attached schema with fixture-only additions for the newer review lifecycle and category field.
- Expand real-model quality and throughput testing beyond the single cold-model screening comparison. The full report and completion workflow smoke tests used scripted model responses.
- Run full live API, worker, web, and mobile compatibility, including routing and cancellation races, before cutover. Keep Python in production pending those gates.
