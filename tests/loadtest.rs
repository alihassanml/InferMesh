//! The speed test against a real listening gateway with the fake backend. This is
//! also the quick benchmark check that runs on GitHub. It checks that the tool
//! works, not how fast the gateway is.

use std::sync::Arc;

use infermesh::{
    backend::echo::EchoBackend,
    config::{Config, Secret},
    loadtest::{client, csv, first_model, report, run_level, status, summarize, Target},
    server::{router, AppState},
};

async fn start(config: Config) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let state = AppState::new(Arc::new(EchoBackend::default()), config);
    tokio::spawn(async move { axum::serve(listener, router(state)).await.unwrap() });
    url
}

fn target(url: String, model: &str, api_key: Option<&str>) -> Target {
    Target {
        url,
        model: model.to_string(),
        api_key: api_key.map(str::to_string),
    }
}

#[tokio::test]
async fn measures_every_request() {
    let url = start(Config::default()).await;
    let client = client().unwrap();
    assert_eq!(first_model(&client, &url, None).await.unwrap(), "echo");
    let target = target(url, "echo", None);

    let level = run_level(&client, &target, 12, 4, 32).await;

    assert_eq!(level.samples.len(), 12);
    let summary = summarize(&level);
    assert_eq!((summary.ok, summary.failed), (12, 0));
    assert!(summary.first_token_p50.is_some());
    assert!(level.samples.iter().all(|sample| sample.pieces > 0));

    let about = status(&client, &target).await.expect("status");
    let text = report("echo", Some(&about), 32, std::slice::from_ref(&level));
    assert!(text.contains("least-in-flight"), "{text}");
    assert_eq!(csv(&[level]).lines().count(), 13);
}

#[tokio::test]
async fn says_why_a_request_failed() {
    let url = start(Config::default()).await;
    let level = run_level(&client().unwrap(), &target(url, "missing", None), 2, 1, 8).await;

    assert_eq!(summarize(&level).failed, 2);
    assert_eq!(level.samples[0].outcome, "http 404 model_not_found");
}

#[tokio::test]
async fn sends_the_api_key() {
    let key = "a-long-enough-test-key";
    let url = start(Config {
        api_key: Some(Secret::new(key)),
        ..Config::default()
    })
    .await;
    let client = client().unwrap();

    let refused = run_level(&client, &target(url.clone(), "echo", None), 1, 1, 8).await;
    let allowed = run_level(&client, &target(url, "echo", Some(key)), 1, 1, 8).await;

    assert_eq!(refused.samples[0].outcome, "http 401 invalid_api_key");
    assert_eq!(allowed.samples[0].outcome, "ok");
}
