## Simulated results

Middle value of 5 runs, with the range.

### equal workers, 50% load (0.37 requests per second)

| Policy | TTFT p50 s | TTFT p95 s | Total p95 s | Queue p95 s | Failed % | Tokens/s |
|---|---|---|---|---|---|---|
| round-robin | 1.0 (1.0-1.2) | 23.8 (22.3-26.4) | 45.1 (42.6-49.2) | 0.0 (0.0-0.0) | 0.0 (0.0-0.0) | 28.5 (25.1-29.6) |
| least-in-flight | 0.9 (0.8-1.0) | 22.0 (20.5-23.8) | 39.3 (37.3-42.4) | 0.0 (0.0-0.0) | 0.0 (0.0-0.0) | 28.4 (25.1-30.5) |
| workload-aware | 1.0 (1.0-1.2) | 26.3 (25.6-29.8) | 47.8 (41.9-50.2) | 0.0 (0.0-0.0) | 0.0 (0.0-0.0) | 28.0 (25.1-30.5) |
| workload-aware-known-lengths | 1.1 (1.0-1.3) | 29.7 (22.7-30.3) | 45.8 (39.6-51.7) | 0.0 (0.0-0.0) | 0.0 (0.0-0.0) | 28.5 (25.1-29.6) |

Rule 1.4, workload-aware: **does not win: p95 TTFT not 10% lower, higher p95 total time**.
Same rule with answer lengths known in advance: **does not win: p95 TTFT not 10% lower, higher p95 total time**.

### equal workers, 80% load (0.59 requests per second)

| Policy | TTFT p50 s | TTFT p95 s | Total p95 s | Queue p95 s | Failed % | Tokens/s |
|---|---|---|---|---|---|---|
| round-robin | 1.7 (1.4-4.2) | 36.3 (31.4-45.6) | 64.0 (60.2-77.5) | 5.2 (0.0-10.7) | 0.0 (0.0-0.0) | 43.2 (39.9-45.3) |
| least-in-flight | 1.5 (1.2-2.3) | 33.3 (27.4-41.7) | 57.7 (49.1-74.7) | 3.8 (0.0-9.4) | 0.0 (0.0-0.0) | 43.3 (39.4-46.5) |
| workload-aware | 3.2 (1.4-4.5) | 37.0 (34.3-46.7) | 63.0 (60.6-81.8) | 7.7 (0.0-14.6) | 0.0 (0.0-0.0) | 43.2 (39.6-46.1) |
| workload-aware-known-lengths | 3.0 (1.5-4.3) | 39.1 (35.3-47.3) | 69.1 (60.8-77.0) | 5.9 (0.0-15.7) | 0.0 (0.0-0.0) | 42.9 (39.5-47.1) |

Rule 1.4, workload-aware: **no clear difference**.
Same rule with answer lengths known in advance: **no clear difference**.

### one half-speed worker, 50% load (0.31 requests per second)

| Policy | TTFT p50 s | TTFT p95 s | Total p95 s | Queue p95 s | Failed % | Tokens/s |
|---|---|---|---|---|---|---|
| round-robin | 1.8 (1.6-2.3) | 26.8 (23.0-31.8) | 51.7 (44.7-54.8) | 0.0 (0.0-0.0) | 0.0 (0.0-0.4) | 23.0 (20.4-25.3) |
| least-in-flight | 1.2 (1.1-1.5) | 24.6 (21.2-27.8) | 44.1 (40.9-46.5) | 0.0 (0.0-0.0) | 0.0 (0.0-0.2) | 23.5 (20.7-25.0) |
| workload-aware | 1.3 (1.2-1.5) | 27.6 (25.0-33.2) | 48.1 (46.9-54.3) | 0.0 (0.0-0.0) | 0.0 (0.0-0.0) | 23.7 (20.9-25.2) |
| workload-aware-known-lengths | 1.8 (1.5-1.9) | 26.3 (24.3-32.7) | 46.0 (41.7-51.7) | 0.0 (0.0-0.0) | 0.0 (0.0-0.0) | 23.6 (20.9-25.3) |

Rule 1.4, workload-aware: **no clear difference**.
Same rule with answer lengths known in advance: **no clear difference**.

### one half-speed worker, 80% load (0.49 requests per second)

| Policy | TTFT p50 s | TTFT p95 s | Total p95 s | Queue p95 s | Failed % | Tokens/s |
|---|---|---|---|---|---|---|
| round-robin | 3.1 (2.0-3.6) | 44.7 (28.1-46.3) | 73.1 (53.7-77.6) | 7.1 (0.0-13.4) | 0.2 (0.0-0.4) | 34.3 (30.8-38.2) |
| least-in-flight | 2.7 (1.9-3.0) | 35.5 (27.7-44.7) | 63.7 (51.5-78.4) | 5.3 (0.0-12.8) | 0.0 (0.0-0.0) | 34.4 (32.7-39.1) |
| workload-aware | 3.0 (1.8-4.5) | 45.2 (37.8-50.5) | 73.2 (66.5-76.3) | 8.9 (0.0-11.8) | 0.0 (0.0-0.2) | 36.5 (32.9-38.7) |
| workload-aware-known-lengths | 3.4 (2.1-3.8) | 41.6 (36.2-46.9) | 68.6 (63.9-79.5) | 4.4 (0.0-13.4) | 0.0 (0.0-0.2) | 36.3 (33.1-39.3) |

Rule 1.4, workload-aware: **does not win: p95 TTFT not 10% lower, higher p95 total time**.
Same rule with answer lengths known in advance: **no clear difference**.

## Time to choose a worker (16 workers, p99)

- round-robin: 0.4 microseconds
- least-in-flight: 0.4 microseconds
- workload-aware: 0.4 microseconds
- workload-aware-known-lengths: 0.4 microseconds
