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
restore two-pass visual inference (the safer draft and planning rules remain active). No completion inference, model, concurrency or database schema is changed.
The reporter-only transport opts out of automatic context expansion.

The v27 compact fast path requests three fields (defect findings, category,
and certainty). Each finding contains the affected component/location and
concrete observed condition. No scope, severity or risk labels are requested.
Rust derives scope from concrete observations and retains v25 urgency and
priority rules, including category floors. Valid defects are not discarded
because an old-format response contains a contradictory scope label; such
disagreement reduces certainty and requires human review. A missing or
contradictory category is derived where possible from the observed defect.
No extra visual or severity request is issued on this path. V27 prioritizes
whole-scene access/safety evidence over small cosmetic findings. Rubble piles
covering steps or other walking routes elevate to High; recorded breakage of
walking surfaces can also elevate to High without asserting instability or
blocked exits. Leading summary/draft facts are ordered by evidence-based risk.
Localized chips and cracks at rail-post bases retain the previous Medium floor
and field-safety-review rule when actual displacement is not observed. Critical
still requires a concrete immediate-danger observation, not a severity label.

Actual visible imminent hazards can still warrant Critical; visibly compromised
protective supports or serious access hazards warrant High. Localized chips,
cracks or separation near a railing post without observed post/support
displacement are preliminary maintenance concerns, not proof of imminent
danger; retain the category floor (Medium for structural/surface damage) and
separately mark prompt qualified field safety review, with inspection-only
planning estimates and visible warnings. This is not a safety clearance.
The deterministic text rules apply to model observations, not measured
engineering conditions or independent visual verification.

Supplemental image descriptions generated by DeepAI are excluded from the
visual request using the existing exact metadata delimiter. Human notes remain
as bounded untrusted data. Original report content is not changed.

**Priority recurrence:** count prior completed facility-issue assessments in
the same category and matching room/area (floor when provided) resolved before
the current report, within the configured lookback. Building-only matches are
duplicate candidates, not evidence of recurrence. The category safety floors,
urgency weights (25/50/75/100), age, verification and public exposure weights
are unchanged. Existing snapshots are not retroactively changed. Public
exposure points require a recorded concrete observation of exposure.

**Multi-photo optimization:** the compact path presents 2–9 distinct photos as
one numbered contact sheet by default. Exact duplicate prepared images are
deduplicated; all distinct views are included without cropping. Three photos
use a tightly packed sheet at the default 256-pixel tile size. Three 3:4 portrait panels use approximately 579 × 276 rather than 768 × 276, removing padding without reducing photo detail. The original
prepared views remain available for verification and the stored report photos
are unchanged. Positive overview assessments require Maintenance Office review
and disclose reduced panel resolution in their limitations. Smaller defects may
be less visible; this is a preliminary screening path, not a guarantee of
equivalent visual accuracy.

- `SEEFIX_REPORT_CONTACT_SHEET_ENABLED=1` (default when single-pass is enabled)
  uses the overview; set to `0` to send individual photos.
- `SEEFIX_REPORT_CONTACT_SHEET_TILE_DIMENSION=256` (192–384) controls panel size.
- `SEEFIX_REPORT_MULTI_PHOTO_DEADLINE_SECONDS=75` (30–600) controls the
  multi-photo inference deadline. In fast mode, single- and multi-photo
  inference (including Ollama slot waiting) is capped at 75 seconds or the
  configured deadline, whichever is shorter. The explicit legacy mode
  remains available for comparison.

The laptop's v25 three-photo report (two distinct prepared images) spent
48.5 seconds on compact inference, 92.0 seconds re-encoding the originals
for legacy screening, then hit the 150-second deadline during detailed
assessment. The external worker later retried. V26 eliminates automatic
legacy fallback and context expansion in the fast path. A valid ambiguous
or non-positive contact-sheet response is referred to human review as
insufficient evidence, without inventing a damage assessment or maintenance
draft. Invalid/truncated responses, transport failures and timeouts still
fail the attempt; external worker retry and stale recovery policies continue
to apply. The fast path does not guarantee positive defect detection or
equivalence to the legacy visual assessment. Actual end-to-end latency and
visual quality must be measured on the AI laptop; completion inference is
unchanged.

**Grounded Maintenance Request drafts:** draft generation now uses the recorded
defect findings directly, without an extra text-only Qwen call. For old or
fallback assessments, defect-like recorded observations are inspection targets,
not repair authorizations. The draft includes specific scope, conditional
corrective work, required capability, risk-linked safety guidance, and existing
category/historical skills and material references. It does not add irrelevant
visible objects or model-invented material suggestions. Labor and crew ranges
are always populated for Facility Issue drafts, including regeneration:
- For elevated/uncertain cases, reserve 4–8 person-hours and 2–3 personnel
  as an initial inspection/coordination planning allowance ONLY. These are
  administrative placeholders, not empirically measured estimates, repair
  requirements, safe staffing limits or authorization to enter a hazard area.
  Actual repair labor, qualifications, crew and duration require field review.
- For lower-risk cases, use a valid category labor-hours range; if absent, use
  the interquartile range of actual completed-work labor hours (3+ records).
  Use historical crew references (2+ records) or a provisional 1–2 person
  scheduling allowance. When no labor reference is available, reserve 2–4
  person-hours and 1–2 personnel for initial inspection only.
- Historical elapsed hours are used for calendar-duration references only,
  never as labor hours. Duration may remain unknown.
The same planning routine populates report and draft fields; the numeric
basis and scope are in the recommendation JSON, scope of work and draft notes.
No estimate certifies labor or repair requirements. Human routing and approval
remain unchanged. Audit mode is `defect_grounded`; regenerated drafts also
use the new grounding logic.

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
and misleading captions. Benchmark the same labeled photos in two-pass and
compact modes, with cold/warm timings separated and independent review of
defect location, risk recall, urgency, unsupported repairs and scope. Include
the staircase rail-anchor case with nearby intact pipe/fence, an actually
damaged pipe, blocked exits, a severe structural hazard, normal stairs and
mixed views. Require at least baseline safety-hazard recall and case-level
accuracy, no unsupported repair targets, and improved end-to-end latency.
Automated mock tests verify contract and grounding, not actual model accuracy;
a real laptop benchmark is required before enabling by default.
