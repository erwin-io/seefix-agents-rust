# Performance benchmark

## Authenticated report status read

| Service | Measured requests | Median | P95 |
| --- | ---: | ---: | ---: |
| Python (Uvicorn, CPython 3.12) | 300 | 6.135 ms | 10.431 ms |
| Rust (Linux release build) | 300 | 0.969 ms | 2.426 ms |

Both services read the same seeded report through persistent HTTP connections over loopback. The test alternated call order, discarded 30 warmup calls per service and measured elapsed request and response decoding time. Python worker startup was disabled. Rust used SQLx connection reuse while the source Python implementation opened a psycopg connection per request. PostgreSQL was an isolated local 19 beta instance initialized with the supplied schema.

The Rust median was approximately 6.3 times faster in this test. This benchmark covers a single serial database read path. End-to-end assessment speed, Qwen generation and image preparation latency, cold model costs, throughput under concurrent load and quality parity remain unmeasured.
