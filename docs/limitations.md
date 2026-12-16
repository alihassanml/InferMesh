# Limitations

- Comparison results are **simulated**, and depend on an assumed slowdown between requests.
- The workload-aware policy did not beat least in-flight. See [the report](../results/REPORT.md).
- Not tested against vLLM or Magnitude. No measurement on an NVIDIA GPU yet.
- Model servers must use plain `http` and need no API key.
- Only chat messages with text. No tools, images or `stop` sequences.
- A token count is estimated as characters divided by four.
- See [SECURITY.md](../SECURITY.md) for security limits.
