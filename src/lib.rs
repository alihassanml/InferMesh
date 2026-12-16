//! InferMesh: a workload-aware AI inference gateway and benchmarking lab.
//!
//! An OpenAI-compatible API in front of model servers, with a bounded waiting line,
//! three routing policies, retries, a circuit breaker and metrics. The library also
//! holds the simulator and the speed test used by the programs in `src/bin`.

pub mod api;
pub mod backend;
pub mod config;
pub mod envelope;
pub mod error;
pub mod loadtest;
pub mod metrics;
pub mod policy;
pub mod scheduler;
pub mod server;
pub mod sim;
pub mod state;
pub mod stream;
pub mod web;
