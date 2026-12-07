# RQ3 core benchmark

| Run | Seed | Committed | Seconds | Events/s | p50 ms | p95 ms | p99 ms |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 1 | 1000 | 0.026359 | 37938.40 | 4.306 | 8.921 | 8.921 |
| 2 | 2 | 1000 | 0.023116 | 43260.70 | 3.816 | 6.509 | 6.509 |
| 3 | 3 | 1000 | 0.041168 | 24290.65 | 5.037 | 15.568 | 15.568 |
| 4 | 4 | 1000 | 0.028895 | 34608.64 | 4.132 | 10.584 | 10.584 |
| 5 | 5 | 1000 | 0.017429 | 57374.08 | 3.195 | 4.626 | 4.626 |

| Metric | Mean | Min | Max |
|---|---:|---:|---:|
| committed_events_per_second | 39494.494 | 24290.652 | 57374.085 |
| p50_ms | 4.097 | 3.195 | 5.037 |
| p95_ms | 9.242 | 4.626 | 15.568 |
| p99_ms | 9.242 | 4.626 | 15.568 |

PostgreSQL settings: {"fsync":"on","full_page_writes":"on","server_version":"18.7 (Debian 18.7-1.pgdg13+2)","synchronous_commit":"on","wal_sync_method":"fdatasync"}

Latency unit: submit_group_to_flush. PostgreSQL memory: Docker stats container memory usage. JSON contains per-run host load and process samples.
