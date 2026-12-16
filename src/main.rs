use std::{sync::Arc, time::Duration};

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
    let mut backends: Vec<Arc<dyn InferenceBackend>> = Vec::new();
    match config.backend {
        BackendKind::Echo => backends.push(Arc::new(EchoBackend::default())),
        BackendKind::Ollama => {
            for url in config.backend_urls() {
                backends.push(Arc::new(OpenAiBackend::new(
                    url,
                    &config.model,
                    &config.reasoning_effort,
                )?));
            }
        }
    }
    tracing::info!(
        address = %config.bind,
        backend = ?config.backend,
        workers = backends.len(),
        api_key_required = config.api_key.is_some(),
        policy = ?config.policy,
        costs = ?config.costs,
        slots_per_worker = config.slots_per_worker(),
        queue_size = config.queue_size,
        "InferMesh is listening"
    );
    tracing::info!("web page: http://{}", config.bind);

    let drain = config.shutdown_drain;
    let health_interval = config.health_interval;
    let state = AppState::with_workers(backends, config);
    state.scheduler.start_health_checks(health_interval);
    let shutdown = state.shutdown.clone();
    tokio::spawn({
        let draining = shutdown.draining.clone();
        async move {
            stop_signal().await;
            tracing::info!("stopping: no new requests");
            draining.cancel();
        }
    });

    let server = axum::serve(listener, router(state))
        .with_graceful_shutdown(shutdown.draining.clone().cancelled_owned());
    let force = async {
        shutdown.draining.cancelled().await;
        tokio::time::sleep(drain).await;
        tracing::warn!("drain time is over: cancelling the remaining requests");
        shutdown.abort.cancel();
        // A moment to send the error to clients, then exit anyway.
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    tokio::select! {
        result = server => result?,
        _ = force => {}
    }
    Ok(())
}

/// Returns on Ctrl-C or, on Unix, on the normal stop signal.
async fn stop_signal() {
    let ctrl_c = async {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut stream) => {
                stream.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}
