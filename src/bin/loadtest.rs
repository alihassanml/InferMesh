//! Speed test for a running gateway with a real model.
//!
//! Start the gateway first, then run in a second terminal:
//! `cargo run --release --bin loadtest`
//!
//! Options: `--url`, `--model`, `--requests` (per level), `--concurrency`
//! (such as `1,4,8`), `--max-tokens` and `--out` (folder for the results).

use std::{error::Error, fs, path::PathBuf};

use infermesh::loadtest::{
    client, csv, first_model, report, run_level, send_one, status, summarize, Target,
};

const USAGE: &str = "usage: loadtest [--url URL] [--model NAME] [--requests N] \
                     [--concurrency 1,4,8] [--max-tokens N] [--out FOLDER]";

struct Options {
    url: String,
    model: Option<String>,
    requests: usize,
    concurrency: Vec<usize>,
    max_tokens: u32,
    out: PathBuf,
}

fn options() -> Result<Options, Box<dyn Error>> {
    let mut options = Options {
        url: "http://127.0.0.1:8080".to_string(),
        model: None,
        requests: 20,
        concurrency: vec![1, 4, 8],
        max_tokens: 64,
        out: PathBuf::from("results/real"),
    };
    let mut args = std::env::args().skip(1);
    while let Some(name) = args.next() {
        let value = args.next().ok_or(USAGE)?;
        match name.as_str() {
            "--url" => options.url = value.trim_end_matches('/').to_string(),
            "--model" => options.model = Some(value),
            "--requests" => options.requests = value.parse()?,
            // PowerShell turns `1,4,8` without quotes into "1 4 8".
            "--concurrency" => {
                options.concurrency = value
                    .split([',', ' '])
                    .filter(|part| !part.is_empty())
                    .map(str::parse::<usize>)
                    .collect::<Result<_, _>>()?;
            }
            "--max-tokens" => options.max_tokens = value.parse()?,
            "--out" => options.out = PathBuf::from(value),
            _ => return Err(USAGE.into()),
        }
    }
    if options.requests == 0 || options.concurrency.is_empty() || options.concurrency.contains(&0) {
        return Err(USAGE.into());
    }
    Ok(options)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let options = options()?;
    let client = client()?;
    let api_key = std::env::var("INFERMESH_API_KEY").ok();
    let model = match options.model {
        Some(model) => model,
        None => first_model(&client, &options.url, api_key.as_ref()).await?,
    };
    let target = Target {
        url: options.url,
        model,
        api_key,
    };
    println!("Model: {}", target.model);

    println!("Warming up (the model may need to load)...");
    let warm_up = send_one(&client, &target, 0, options.max_tokens).await;
    if warm_up.outcome != "ok" {
        return Err(format!(
            "the first request failed: {}. Look at the gateway window for the reason.",
            warm_up.outcome
        )
        .into());
    }
    let about = status(&client, &target).await;

    let mut levels = Vec::new();
    for &concurrency in &options.concurrency {
        println!(
            "Sending {} requests, {concurrency} at once...",
            options.requests
        );
        let level = run_level(
            &client,
            &target,
            options.requests,
            concurrency,
            options.max_tokens,
        )
        .await;
        let summary = summarize(&level);
        println!(
            "  ok {}, failed {}, first word p50 {:.0} ms, total p50 {:.0} ms, {:.1} tokens/s",
            summary.ok,
            summary.failed,
            summary.first_token_p50.unwrap_or_default(),
            summary.total_p50.unwrap_or_default(),
            summary.pieces_per_second,
        );
        levels.push(level);
    }

    fs::create_dir_all(&options.out)?;
    let text = report(&target.model, about.as_ref(), options.max_tokens, &levels);
    fs::write(options.out.join("summary.md"), &text)?;
    fs::write(options.out.join("samples.csv"), csv(&levels))?;
    println!("\n{text}\nSaved in {}", options.out.display());
    Ok(())
}
