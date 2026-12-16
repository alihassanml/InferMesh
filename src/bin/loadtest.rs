//! Speed test for a running gateway with a real model.
//!
//! Start the gateway first, then run in a second terminal:
//! `cargo run --release --bin loadtest`
//!
//! Options: `--url`, `--model`, `--requests` (per level), `--concurrency`
//! (such as `1,4,8`), `--max-tokens` and `--out` (folder for the results).
//!
//! To see what the gateway costs, give the model server's own address with
//! `--direct` (without `/v1`). Both paths are then measured in turn, `--rounds`
//! times. `--reasoning` must match the gateway's `INFERMESH_REASONING_EFFORT`.

use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
};

use infermesh::loadtest::{
    client, compare, compare_csv, compare_report, csv, first_model, report, run_level, send_one,
    status, summarize, Target,
};

const USAGE: &str = "usage: loadtest [--url URL] [--model NAME] [--requests N] \
                     [--concurrency 1,4,8] [--max-tokens N] [--out FOLDER] \
                     [--direct URL] [--rounds N] [--reasoning VALUE]";

struct Options {
    url: String,
    model: Option<String>,
    requests: usize,
    concurrency: Vec<usize>,
    max_tokens: u32,
    out: PathBuf,
    direct: Option<String>,
    rounds: usize,
    reasoning: String,
}

fn options() -> Result<Options, Box<dyn Error>> {
    let mut options = Options {
        url: "http://127.0.0.1:8080".to_string(),
        model: None,
        requests: 20,
        concurrency: Vec::new(),
        max_tokens: 64,
        out: PathBuf::new(),
        direct: None,
        rounds: 3,
        reasoning: "none".to_string(),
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
            "--direct" => options.direct = Some(value.trim_end_matches('/').to_string()),
            "--rounds" => options.rounds = value.parse()?,
            "--reasoning" => options.reasoning = value,
            _ => return Err(USAGE.into()),
        }
    }
    // A comparison stays within the usual 4 slots by default.
    if options.concurrency.is_empty() {
        options.concurrency = if options.direct.is_some() {
            vec![1, 4]
        } else {
            vec![1, 4, 8]
        };
    }
    if options.out.as_os_str().is_empty() {
        options.out = PathBuf::from(if options.direct.is_some() {
            "results/compare"
        } else {
            "results/real"
        });
    }
    if options.requests == 0 || options.rounds == 0 || options.concurrency.contains(&0) {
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
        reasoning_effort: None,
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

    if let Some(url) = options.direct.clone() {
        let direct = Target {
            url,
            model: target.model.clone(),
            api_key: None,
            reasoning_effort: Some(options.reasoning.clone()),
        };
        let warm_up = send_one(&client, &direct, 0, options.max_tokens).await;
        if warm_up.outcome != "ok" {
            return Err(format!(
                "the first direct request failed: {}. Check the --direct address.",
                warm_up.outcome
            )
            .into());
        }
        let mut comparisons = Vec::new();
        for (index, &concurrency) in options.concurrency.iter().enumerate() {
            println!(
                "{concurrency} at once: {} rounds of {} requests, each way...",
                options.rounds, options.requests
            );
            let comparison = compare(
                &client,
                &direct,
                &target,
                // Different prompts for every level.
                (index + 1) * 1_000_000,
                options.rounds,
                options.requests,
                concurrency,
                options.max_tokens,
            )
            .await;
            comparisons.push(comparison);
        }
        let text = compare_report(
            &target.model,
            about.as_ref(),
            options.max_tokens,
            &comparisons,
        );
        return save(&options.out, &text, &compare_csv(&comparisons));
    }

    let mut levels = Vec::new();
    for &concurrency in &options.concurrency {
        println!(
            "Sending {} requests, {concurrency} at once...",
            options.requests
        );
        let level = run_level(
            &client,
            &target,
            0,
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

    let text = report(&target.model, about.as_ref(), options.max_tokens, &levels);
    save(&options.out, &text, &csv(&levels))
}

fn save(folder: &Path, summary: &str, samples: &str) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(folder)?;
    fs::write(folder.join("summary.md"), summary)?;
    fs::write(folder.join("samples.csv"), samples)?;
    println!("\n{summary}\nSaved in {}", folder.display());
    Ok(())
}
