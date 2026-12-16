## Simulated results

Middle value of 5 runs, with the range.

### equal workers, 50% load (0.37 requests per second)

| Policy | TTFT p50 s | TTFT p95 s | Total p95 s | Queue p95 s | Failed % | Tokens/s |
|---|---|---|---|---|---|---|
| round-robin | 1.0 (1.0-1.2) | 23.8 (22.3-26.4) | 45.1 (42.6-49.2) | 0.0 (0.0-0.0) | 0.0 (0.0-0.0) | 28.5 (25.1-29.6) |
| least-in-flight | 0.9 (0.8-1.0) | 22.0 (20.5-23.8) | 39.3 (37.3-42.4) | 0.0 (0.0-0.0) | 0.0 (0.0-0.0) | 28.4 (25.1-30.5) |

### equal workers, 80% load (0.59 requests per second)

| Policy | TTFT p50 s | TTFT p95 s | Total p95 s | Queue p95 s | Failed % | Tokens/s |
|---|---|---|---|---|---|---|
| round-robin | 1.7 (1.4-4.2) | 36.3 (31.4-45.6) | 64.0 (60.2-77.5) | 5.2 (0.0-10.7) | 0.0 (0.0-0.0) | 43.2 (39.9-45.3) |
| least-in-flight | 1.5 (1.2-2.3) | 33.3 (27.4-41.7) | 57.7 (49.1-74.7) | 3.8 (0.0-9.4) | 0.0 (0.0-0.0) | 43.3 (39.4-46.5) |

### one half-speed worker, 50% load (0.31 requests per second)

| Policy | TTFT p50 s | TTFT p95 s | Total p95 s | Queue p95 s | Failed % | Tokens/s |
|---|---|---|---|---|---|---|
| round-robin | 1.8 (1.6-2.3) | 26.8 (23.0-31.8) | 51.7 (44.7-54.8) | 0.0 (0.0-0.0) | 0.0 (0.0-0.4) | 23.0 (20.4-25.3) |
| least-in-flight | 1.2 (1.1-1.5) | 24.6 (21.2-27.8) | 44.1 (40.9-46.5) | 0.0 (0.0-0.0) | 0.0 (0.0-0.2) | 23.5 (20.7-25.0) |

### one half-speed worker, 80% load (0.49 requests per second)

| Policy | TTFT p50 s | TTFT p95 s | Total p95 s | Queue p95 s | Failed % | Tokens/s |
|---|---|---|---|---|---|---|
| round-robin | 3.1 (2.0-3.6) | 44.7 (28.1-46.3) | 73.1 (53.7-77.6) | 7.1 (0.0-13.4) | 0.2 (0.0-0.4) | 34.3 (30.8-38.2) |
| least-in-flight | 2.7 (1.9-3.0) | 35.5 (27.7-44.7) | 63.7 (51.5-78.4) | 5.3 (0.0-12.8) | 0.0 (0.0-0.0) | 34.4 (32.7-39.1) |

## Time to choose a worker (16 workers, p99)

- round-robin: 0.4 microseconds
- least-in-flight: 0.4 microseconds
