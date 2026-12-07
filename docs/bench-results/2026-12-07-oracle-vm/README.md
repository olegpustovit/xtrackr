# Benchmark run, 7 December 2026

Host: oracle-vm, Oracle Cloud Ampere A1, 2 Neoverse-N1 cores, 12 GB RAM, Linux 6.8.0-1067-oracle, PostgreSQL 18.6 on the same host. Other services were running on the host. Binary: xtrackr 83aef72, aarch64 release build (cargo zigbuild, glibc 2.35, LTO fat, codegen-units 1, panic abort), 3.0 MB.

| File | Command | Result |
| --- | --- | --- |
| core.json | `xtrackr bench --mode core --events 200000 --concurrency 4 --batch 500 --queue 10000 --flush 50 --seed 1` | 53,023 events/s written to PostgreSQL; flush-group latency p50 33.7 ms, p95 37.9 ms, p99 134.5 ms (500 events per group); RSS 4.3 MB idle, 6.4 MB peak |
| http-50-per-request.json | server with `XTRACKR_QUEUE=100000 XTRACKR_BATCH=1000`; `xtrackr bench --mode http --events 100000 --concurrency 4 --per-request 50` | 261,135 events/s accepted; request latency p50 0.58 ms, p95 1.72 ms, p99 2.86 ms; server RSS 4.4 MB idle, 40.5 MB peak with the queue full |
| http-1-per-request.json | default server settings; `--events 20000 --concurrency 4 --per-request 1` | 17,218 requests/s; p50 0.14 ms, p95 0.67 ms, p99 2.22 ms; server RSS 9.2 MB |

HTTP throughput counts events the server accepted into its queue, not rows written. The durable write rate is the core figure. With the default queue (10,000) and 50 events per request, the HTTP benchmark fills the queue and the server answers 503, which is the intended back-pressure.

CPU fields: `cpu_model` is null because ARM /proc/cpuinfo has no model name; `lscpu` reports Neoverse-N1.
