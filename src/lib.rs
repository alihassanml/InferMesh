//! InferMesh: a workload-aware AI inference gateway.
//!
//! Built so far: request checks, request states, echo and OpenAI-compatible
//! backends, normal and streaming answers, and graceful shutdown.

pub mod api;
pub mod backend;
pub mod config;
pub mod envelope;
pub mod error;
pub mod server;
pub mod state;
pub mod stream;
