//! InferMesh: a workload-aware AI inference gateway.
//!
//! Built so far: request checks, request states, echo and OpenAI-compatible
//! backends, normal and streaming answers, graceful shutdown, a worker list and one
//! limited waiting line, three routing policies and a simulator.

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
