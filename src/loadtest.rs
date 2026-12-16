//! Sends chat requests to a running gateway and measures how fast it answers.
//!
//! Used by the `loadtest` program to measure real model servers. All times are
//! seen from the client, so they include the waiting line.

use std::{fmt::Write as _, pin::pin, time::Duration};

use futures_util::{stream, StreamExt};
use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};
use tokio::time::Instant;

/// The gateway to test.
#[derive(Debug, Clone)]
pub struct Target {
    /// Gateway address, such as `http://127.0.0.1:8080`.
    pub url: String,
    pub model: String,
    pub api_key: Option<String>,
}

/// One request.
#[derive(Debug, Clone)]
pub struct Sample {
    pub number: usize,
    /// "ok", or why it failed.
    pub outcome: String,
    pub queue_wait_ms: Option<u64>,
    pub first_token_ms: Option<f64>,
    pub total_ms: f64,
    /// Pieces of text received. Servers send about one token in each.
    pub pieces: u64,
}

/// All requests sent with one number of requests at once.
#[derive(Debug)]
pub struct Level {
    pub concurrency: usize,
    pub samples: Vec<Sample>,
    pub wall: Duration,
}

/// The numbers for one level. Times count successful requests only.
#[derive(Debug)]
pub struct Summary {
    pub concurrency: usize,
    pub ok: usize,
    pub failed: usize,
    pub first_token_p50: Option<f64>,
    pub first_token_p95: Option<f64>,
    pub total_p50: Option<f64>,
    pub total_p95: Option<f64>,
    pub pieces_per_second: f64,
}

pub fn client() -> reqwest::Result<Client> {
    Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(600))
        .build()
}

fn with_key(request: RequestBuilder, key: Option<&String>) -> RequestBuilder {
    match key {
        Some(key) => request.bearer_auth(key),
        None => request,
    }
}

async fn get_json(client: &Client, url: String, key: Option<&String>) -> Result<Value, String> {
    let response = with_key(client.get(url), key)
        .send()
        .await
        .map_err(|error| format!("no answer from the gateway: {error}"))?;
    if !response.status().is_success() {
        return Err(format!("the gateway answered {}", response.status()));
    }
    response.json().await.map_err(|error| error.to_string())
}

/// The first model the gateway offers.
pub async fn first_model(
    client: &Client,
    url: &str,
    key: Option<&String>,
) -> Result<String, String> {
    let reply = get_json(client, format!("{url}/v1/models"), key).await?;
    reply["data"][0]["id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "the gateway offers no model: is the model server running?".to_string())
}

/// What the gateway says about itself: policy, workers and limits.
pub async fn status(client: &Client, target: &Target) -> Option<Value> {
    let url = format!("{}/v1/status", target.url);
    get_json(client, url, target.api_key.as_ref()).await.ok()
}

/// A mix of short and longer prompts. The number comes first, so that a model
/// server cannot reuse much of an earlier prompt.
fn prompt(number: usize) -> String {
    match number % 3 {
        0 => format!("Request {number}. Say hello in one short sentence."),
        1 => format!("Request {number}. Explain in a few sentences why the sky looks blue."),
        _ => format!(
            "Request {number}. Sum up this text in one sentence: {}",
            "A gateway receives requests, checks them, puts them in a waiting line \
             and sends each one to a model server. "
                .repeat(20)
        ),
    }
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// Sends one streaming request and times it.
pub async fn send_one(client: &Client, target: &Target, number: usize, max_tokens: u32) -> Sample {
    let started = Instant::now();
    let mut sample = Sample {
        number,
        outcome: String::new(),
        queue_wait_ms: None,
        first_token_ms: None,
        total_ms: 0.0,
        pieces: 0,
    };
    let result = exchange(client, target, max_tokens, started, &mut sample).await;
    sample.total_ms = millis(started.elapsed());
    sample.outcome = match result {
        Ok(()) => "ok".to_string(),
        Err(reason) => reason,
    };
    sample
}

async fn exchange(
    client: &Client,
    target: &Target,
    max_tokens: u32,
    started: Instant,
    sample: &mut Sample,
) -> Result<(), String> {
    let body = json!({
        "model": target.model,
        "stream": true,
        "max_tokens": max_tokens,
        "messages": [{ "role": "user", "content": prompt(sample.number) }],
    });
    let request = client
        .post(format!("{}/v1/chat/completions", target.url))
        .json(&body);
    let response = with_key(request, target.api_key.as_ref())
        .send()
        .await
        .map_err(|_| "no answer".to_string())?;

    let status = response.status();
    sample.queue_wait_ms = response
        .headers()
        .get("x-queue-wait-ms")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok());
    if !status.is_success() {
        let body: Value = response.json().await.unwrap_or_default();
        let code = body["error"]["code"].as_str().unwrap_or("unknown");
        return Err(format!("http {} {code}", status.as_u16()));
    }

    let mut bytes = pin!(response.bytes_stream());
    let mut buffer: Vec<u8> = Vec::new();
    while let Some(piece) = bytes.next().await {
        let piece = piece.map_err(|_| "connection lost".to_string())?;
        buffer.extend_from_slice(&piece);
        while let Some(end) = buffer.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            let Some(data) = line.trim_ascii().strip_prefix(b"data:") else {
                continue;
            };
            let data = data.trim_ascii();
            if data == b"[DONE]" {
                return Ok(());
            }
            let value: Value = serde_json::from_slice(data).map_err(|_| "bad data".to_string())?;
            if let Some(code) = value["error"]["code"].as_str() {
                return Err(format!("stream error {code}"));
            }
            let text = value["choices"][0]["delta"]["content"].as_str();
            if text.is_some_and(|text| !text.is_empty()) {
                sample
                    .first_token_ms
                    .get_or_insert_with(|| millis(started.elapsed()));
                sample.pieces += 1;
            }
        }
    }
    Err("answer cut off".to_string())
}

/// Sends `requests` requests, `concurrency` of them at once.
pub async fn run_level(
    client: &Client,
    target: &Target,
    requests: usize,
    concurrency: usize,
    max_tokens: u32,
) -> Level {
    let started = Instant::now();
    let mut samples: Vec<Sample> = stream::iter(0..requests)
        .map(|number| {
            let (client, target) = (client.clone(), target.clone());
            async move { send_one(&client, &target, number, max_tokens).await }
        })
        .buffer_unordered(concurrency.max(1))
        .collect()
        .await;
    samples.sort_by_key(|sample| sample.number);
    Level {
        concurrency,
        samples,
        wall: started.elapsed(),
    }
}

/// Nearest-rank percentile. `None` when there are no values.
pub fn percentile(mut values: Vec<f64>, percent: f64) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    let rank = (percent / 100.0 * values.len() as f64).ceil() as usize;
    values.get(rank.clamp(1, values.len().max(1)) - 1).copied()
}

pub fn summarize(level: &Level) -> Summary {
    let ok: Vec<&Sample> = level.samples.iter().filter(|s| s.outcome == "ok").collect();
    let first: Vec<f64> = ok.iter().filter_map(|s| s.first_token_ms).collect();
    let total: Vec<f64> = ok.iter().map(|s| s.total_ms).collect();
    let pieces: u64 = ok.iter().map(|s| s.pieces).sum();
    Summary {
        concurrency: level.concurrency,
        ok: ok.len(),
        failed: level.samples.len() - ok.len(),
        first_token_p50: percentile(first.clone(), 50.0),
        first_token_p95: percentile(first, 95.0),
        total_p50: percentile(total.clone(), 50.0),
        total_p95: percentile(total, 95.0),
        pieces_per_second: pieces as f64 / level.wall.as_secs_f64().max(0.001),
    }
}

fn number_or_dash(value: Option<f64>) -> String {
    value.map_or_else(|| "-".to_string(), |v| format!("{v:.0}"))
}

/// A Markdown report. `about` is the answer of `/v1/status`, when there is one.
pub fn report(model: &str, about: Option<&Value>, max_tokens: u32, levels: &[Level]) -> String {
    let mut out = String::from("# Speed test\n\n");
    let _ = writeln!(out, "- Model: `{model}`");
    let _ = writeln!(out, "- Longest answer asked for: {max_tokens} tokens");
    if let Some(about) = about {
        let _ = writeln!(
            out,
            "- Policy: {}, model servers: {}, requests at once per server: {}",
            about["policy"].as_str().unwrap_or("unknown"),
            about["workers"].as_array().map_or(0, Vec::len),
            about["slots_per_worker"],
        );
    }
    out.push_str(
        "\n| At once | OK | Failed | First word p50 (ms) | First word p95 (ms) \
         | Total p50 (ms) | Total p95 (ms) | Tokens/s |\n\
         |---:|---:|---:|---:|---:|---:|---:|---:|\n",
    );
    for s in levels.iter().map(summarize) {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} | {} | {:.1} |",
            s.concurrency,
            s.ok,
            s.failed,
            number_or_dash(s.first_token_p50),
            number_or_dash(s.first_token_p95),
            number_or_dash(s.total_p50),
            number_or_dash(s.total_p95),
            s.pieces_per_second,
        );
    }

    let failures: Vec<&Sample> = levels
        .iter()
        .flat_map(|level| &level.samples)
        .filter(|sample| sample.outcome != "ok")
        .collect();
    if let Some(first) = failures.first() {
        let _ = writeln!(
            out,
            "\n{} requests failed. The first reason: {}.",
            failures.len(),
            first.outcome
        );
    }
    out.push_str(
        "\nTimes are seen by the client and include the waiting line. Tokens are counted \
         as pieces of text, so they are approximate. With few requests, p95 is close to \
         the slowest one.\n",
    );
    out
}

/// One line for each request.
pub fn csv(levels: &[Level]) -> String {
    let mut out =
        String::from("concurrency,request,outcome,queue_wait_ms,first_token_ms,total_ms,pieces\n");
    for level in levels {
        for s in &level.samples {
            let _ = writeln!(
                out,
                "{},{},{},{},{},{:.0},{}",
                level.concurrency,
                s.number,
                s.outcome,
                s.queue_wait_ms.map_or(String::new(), |v| v.to_string()),
                s.first_token_ms
                    .map_or(String::new(), |v| format!("{v:.0}")),
                s.total_ms,
                s.pieces,
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_use_the_nearest_rank() {
        let values: Vec<f64> = (1..=20).map(f64::from).collect();
        assert_eq!(percentile(values.clone(), 50.0), Some(10.0));
        assert_eq!(percentile(values, 95.0), Some(19.0));
        assert_eq!(percentile(vec![7.0], 95.0), Some(7.0));
        assert_eq!(percentile(Vec::new(), 50.0), None);
    }
}
