//! InferMesh: a workload-aware AI inference gateway.
//!
//! Built so far: request checks, request states, echo and OpenAI-compatible
//! backends, normal and streaming answers, graceful shutdown, a worker list and one
//! limited waiting line.

pub mod api;
pub mod backend;
pub mod config;
pub mod envelope;
pub mod error;
pub mod scheduler;
pub mod server;
pub mod state;
pub mod stream;
