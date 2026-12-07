# RQ3 http benchmark

| Run | Seed | Committed | Seconds | Events/s | p50 ms | p95 ms | p99 ms |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 11 | 1000 | 0.016109 | 62076.03 | 0.212 | 0.337 | 0.345 |
| 2 | 12 | 1000 | 0.029725 | 33641.37 | 0.177 | 0.307 | 0.310 |
| 3 | 13 | 1000 | 0.015724 | 63596.76 | 0.187 | 0.294 | 0.309 |
| 4 | 14 | 1000 | 0.039454 | 25345.76 | 0.283 | 1.019 | 1.036 |
| 5 | 15 | 1000 | 0.017639 | 56693.72 | 0.252 | 0.319 | 0.323 |

| Metric | Mean | Min | Max |
|---|---:|---:|---:|
| committed_events_per_second | 48270.729 | 25345.762 | 63596.762 |
| p50_ms | 0.222 | 0.177 | 0.283 |
| p95_ms | 0.455 | 0.294 | 1.019 |
| p99_ms | 0.465 | 0.309 | 1.036 |

PostgreSQL settings: {"fsync":"on","full_page_writes":"on","server_version":"18.7 (Debian 18.7-1.pgdg13+2)","synchronous_commit":"on","wal_sync_method":"fdatasync"}

Latency unit: http_request. PostgreSQL memory: Docker stats container memory usage. JSON contains per-run host load and process samples.
