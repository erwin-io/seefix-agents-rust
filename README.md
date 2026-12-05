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

### Experimental reporter-only single-pass assessment

`SEEFIX_REPORT_SINGLE_PASS_ENABLED=1` enables the guarded reporter optimization.
It is **off by default** until a paired benchmark on the AI laptop confirms that
the same image corpus retains acceptable scope, category, urgency, risks and
readable evidence at lower latency. Set it back to `0` and restart the agent to
restore the existing two-pass behavior. No completion inference, shared Ollama
transport, model, concurrency or database schema is changed.

The compact fast path replaces the previous verbose combined schema, which
generated 403–412 tokens and triggered the legacy recheck in two real laptop
tests. It asks for nine short fields (scope, category, urgency, certainty, review,
risk codes, subject, observations and preliminary repair-hour range), with a
224-token budget for one photo and 256 for multiple photos (never above the
configured output limit). Rust maps these fields to the existing response,
constructs the summary from observations, expands risk codes and applies
the existing deterministic policy. Unsupported cause hypotheses are not invented.

**Multi-photo optimization:** the compact path presents 2–9 distinct photos as
one numbered contact sheet by default. Exact duplicate prepared images are
deduplicated; all distinct views are included without cropping. Three photos
use a 768 × 276 pixel sheet at the default 256-pixel tile size. The original
prepared views remain available for verification and the stored report photos
are unchanged. Positive overview assessments require Maintenance Office review
and disclose reduced panel resolution in their limitations. Smaller defects may
be less visible; this is a preliminary screening path, not a guarantee of
equivalent visual accuracy.

- `SEEFIX_REPORT_CONTACT_SHEET_ENABLED=1` (default when single-pass is enabled)
  uses the overview; set to `0` to send individual photos.
- `SEEFIX_REPORT_CONTACT_SHEET_TILE_DIMENSION=256` (192–384) controls panel size.
- `SEEFIX_REPORT_MULTI_PHOTO_DEADLINE_SECONDS=150` (30–600) limits one complete
  multi-photo inference attempt, including fallback and Ollama slot waiting.
  Attempts exceeding it fail without accepting an assessment. Existing job
  retry and stale recovery policies still apply.

This change addresses the observed three-photo compact request failure, followed
by a 166.7-second expanded-context screening and a 110.1-second detailed request.
The actual speed and accuracy must be measured on the laptop.

The fast path accepts only valid positive facility evidence with medium/high
certainty and a complete assessment. A confidently positive compact scope with
incomplete detail reuses that scope and requests only the detailed
visual pass using the same visual input, with human review. Negative, low-certainty, malformed or truncated
responses fall back to the existing screening/detailed assessment on the distinct prepared photos. Earlier
positive evidence and risk flags are retained for human review if a subsequent
recheck disagrees. Fallback can take longer than the old path. Priority policy
and Maintenance Request generation are unchanged.

**Mobile caption integration contract:** the reporter app
can obtain the image description alongside its authenticity check and send the
description as supplemental report metadata through the existing HTTP submission
to seefix-api. The existing `description` and `notes` fields are persisted in
Reports and read by Rust. Preserve the reporter's own text; a labeled bounded
caption can be appended to notes rather than overwriting the reporter's
description. The caption is untrusted input, not authenticity evidence or proof
of damage. Qwen must independently inspect the report photos. No DeepAI
network calls, credentials or client-side integration are added here.

Measure logs with `report contact_sheet`, `inference_path=single_pass compact=true contact_sheet=true`,
`inference_path=detail_recheck`, or `inference_path=legacy_recheck` and the
`compact_recheck_reason` diagnostic and existing Ollama timing metrics. Test clear
hazards, normal intact facilities, unrelated and unclear images, multiple photos,
and misleading captions. A real benchmark is required before enabling by default.
