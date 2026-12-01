# Performance benchmark

## Authenticated report status read

| Service | Measured requests | Median | P95 |
| --- | ---: | ---: | ---: |
| Python (Uvicorn, CPython 3.12), run 1 | 300 | 6.135 ms | 10.431 ms |
| Python (Uvicorn, CPython 3.12), run 2 | 300 | 4.366 ms | 7.129 ms |
| Rust (Linux release build), run 1 | 300 | 0.969 ms | 2.426 ms |
| Rust (Linux release build), run 2 | 300 | 0.626 ms | 1.303 ms |
| Python (Uvicorn, CPython 3.12), run 3 | 300 | 4.016 ms | 5.795 ms |
| Rust (Linux release build), run 3 | 300 | 0.536 ms | 0.827 ms |

Both services read the same seeded report through persistent HTTP connections over loopback. The test alternated call order, discarded 30 warmup calls per service and measured elapsed request and response decoding time. Python worker startup was disabled. Rust used SQLx connection reuse while the source Python implementation opened a psycopg connection per request. PostgreSQL was an isolated local 19 beta instance initialized with the supplied schema.

The Rust median was approximately 6.3 to 7.5 times faster across the three runs. This benchmark covers a single serial database read path. End-to-end assessment speed, Qwen generation and image preparation latency, cold model costs, throughput under concurrent load and quality parity remain unmeasured.
