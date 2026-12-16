//! InferMesh: a workload-aware AI inference gateway.
//!
//! Phase 1: request checks, the backend interface, request states, an echo
//! backend and a small HTTP server.

pub mod api;
pub mod backend;
pub mod config;
pub mod envelope;
pub mod error;
pub mod server;
pub mod state;
