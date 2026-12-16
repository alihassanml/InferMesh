use std::sync::Arc;

use infermesh::{
    backend::{echo::EchoBackend, openai::OpenAiBackend, InferenceBackend},
    config::{BackendKind, Config},
    server::{router, AppState},
};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let config = Config::from_env()?;
    let listener = tokio::net::TcpListener::bind(config.bind).await?;
    let backend: Arc<dyn InferenceBackend> = match config.backend {
        BackendKind::Echo => Arc::new(EchoBackend::default()),
        BackendKind::Ollama => Arc::new(OpenAiBackend::new(
            &config.backend_url,
            &config.model,
            &config.reasoning_effort,
        )?),
    };
    tracing::info!(address = %config.bind, backend = ?config.backend, "InferMesh is listening");

    let state = AppState {
        backend,
        config: Arc::new(config),
    };
    axum::serve(listener, router(state)).await?;
    Ok(())
}
