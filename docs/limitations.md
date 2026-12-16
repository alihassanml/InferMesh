# Limitations

- Comparison results are **simulated**, and depend on an assumed slowdown between requests.
- The workload-aware policy did not beat least in-flight. See [the report](../results/simulation/REPORT.md).
- Magnitude: only basic use has been tried. Not tested against vLLM.
- One short speed test on an NVIDIA GPU: one model, 20 requests per level, answers of up to 64
  tokens.
- One model server only allows a speed measurement, not a comparison of policies.
- Model servers must use plain `http` and need no API key.
- Only chat messages with text. No tools, images or `stop` sequences.
- A token count is estimated as characters divided by four.
- See [SECURITY.md](../SECURITY.md) for security limits.
