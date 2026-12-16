# Contributing

1. Open an issue before a large change.
2. Before sending a change, run:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

3. Add a test for each behaviour and each lifecycle bug.
4. For a scheduler change, repeat the comparison in [the report](results/simulation/REPORT.md). Give the
   policy a new version number, and do not tune it on the same random seeds you judge it with.
5. Never invent results. Say whether numbers are simulated or real.
