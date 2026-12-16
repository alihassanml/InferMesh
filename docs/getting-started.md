# Getting started

## Install Rust

On macOS or Linux:

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
```

On Windows, install Rust from [rustup.rs](https://rustup.rs) and the Visual Studio Build
Tools with "Desktop development with C++" (on Arm, add the ARM64 build tools).

## Try it without a model

```sh
cargo run
```

This starts a fake model called `echo`, which repeats your message. Open
<http://127.0.0.1:8080> for the web page, or send a request:

```sh
curl http://127.0.0.1:8080/v1/chat/completions \
  -H 'content-type: application/json' \
  -d '{"model":"echo","messages":[{"role":"user","content":"hello"}]}'
```

## With Magnitude on Windows

Keep Magnitude running, then:

```powershell
.\scripts\start-magnitude.ps1
```

It lists the models, asks which one to use and starts the gateway. To run 4 requests at
once, first set `$env:INFERMESH_MAX_IN_FLIGHT = "4"`.

## With Ollama

```sh
INFERMESH_BACKEND=ollama INFERMESH_MODEL=qwen3.5:4b cargo run
```

To force the CPU, make a copy of the model once (no new download) and use
`INFERMESH_MODEL=qwen-cpu:4b`:

```sh
printf 'FROM qwen3.5:4b\nPARAMETER num_gpu 0\n' > Modelfile
ollama create qwen-cpu:4b -f Modelfile
```

## Checks

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```
