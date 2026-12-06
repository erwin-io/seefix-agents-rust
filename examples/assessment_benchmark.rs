//! Local-only benchmark; no database connection or workflow writes.
use seefix_agents_rust::{
    image_processing::prepare_image,
    inspection,
    ollama::Ollama,
    report_engine::{contact_sheet, distinct_evidence, Result},
    scoring::Context,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{env, fs, path::Path, time::{Duration, Instant}};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    images: Vec<String>,
    expected_min_urgency: String,
}

fn rank(value: &str) -> Option<u8> {
    match value {
        "Low" => Some(1),
        "Medium" => Some(2),
        "High" => Some(3),
        "Critical" => Some(4),
        _ => None,
    }
}

fn percentile(values: &[u128], fraction: f64) -> Option<u128> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    Some(sorted[((sorted.len() as f64 * fraction).ceil() as usize).saturating_sub(1)])
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.len() != 3 {
        return Err("Usage: cargo run --release --example assessment_benchmark -- MANIFEST.json OUTPUT.json REPEATS".into());
    }
    let repeats: usize = args[2].parse()?;
    if !(1..=20).contains(&repeats) {
        return Err("REPEATS must be 1–20.".into());
    }
    let cases: Vec<Case> = serde_json::from_slice(&fs::read(&args[0])?)?;
    if cases.is_empty() || cases.len() > 100 || cases.iter().any(|c| {
        c.id.trim().is_empty() || !(1..=5).contains(&c.images.len()) || rank(&c.expected_min_urgency).is_none()
    }) {
        return Err("Use 1–100 labeled cases with 1–5 local images and a valid minimum urgency.".into());
    }
    let dir = Path::new(&args[0]).parent().unwrap_or_else(|| Path::new("."));
    let model = env::var("SEEFIX_OLLAMA_MODEL").unwrap_or_else(|_| "qwen3-vl:2b-instruct-q4_K_M".into());
    let ollama = Ollama::new("http://127.0.0.1:11434".into(), model.clone(), 1, Duration::from_secs(75))?;
    if ollama.ping().await != (true, true) {
        return Err("Local Ollama or configured model unavailable.".into());
    }
    let mut samples: Vec<Value> = Vec::new();
    let mut times = Vec::new();
    let mut passed = 0usize;
    for case in &cases {
        for repeat in 1..=repeats {
            let started = Instant::now();
            let prepared = case.images.iter().map(|path| {
                let path = dir.join(path);
                if fs::metadata(&path)?.len() > 10 * 1024 * 1024 {
                    return Err("Image exceeds 10 MB.".into());
                }
                Ok(prepare_image(&fs::read(path)?, 10 * 1024 * 1024, if case.images.len()>1 {384} else {512})?)
            }).collect::<Result<Vec<_>>>()?;
            let images = distinct_evidence(&prepared);
            let sheet = contact_sheet(&prepared, 256)?;
            let preparation_ms = started.elapsed().as_millis();
            let response = tokio::time::timeout(
                Duration::from_secs(75),
                inspection::infer_with_overview(&ollama, &images, &json!({}), 4096, 768, "15m", true, sheet.as_ref().map(|(s,_,_)| s.as_str()))
            ).await;
            let mut sample = json!({"case":case.id,"repeat":repeat,"submitted_images":case.images.len(),"distinct_images":images.len(),"preparation_ms":preparation_ms,"expected_min_urgency":case.expected_min_urgency});
            match response {
                Ok(Ok(mut result)) => {
                    inspection::apply_policy(&mut result,&json!({}),&Context::default())?;
                    let urgency = result["assessment"]["recommended_urgency"].as_str().unwrap_or("");
                    let meets = rank(urgency).is_some_and(|actual| actual >= rank(&case.expected_min_urgency).unwrap());
                    if meets { passed += 1; }
                    sample["observed_urgency"] = json!(urgency);
                    sample["meets_minimum"] = json!(meets);
                    sample["risk_flags"] = result["assessment"]["risk_flags"].clone();
                    sample["assessment"] = result["assessment"].clone();
                    sample["status"] = json!("ASSESSED");
                }
                Ok(Err(_)) => sample["status"] = json!("ASSESSMENT_FAILED"),
                Err(_) => sample["status"] = json!("TIMEOUT"),
            }
            let elapsed = started.elapsed().as_millis();
            times.push(elapsed);
            sample["total_ms"] = json!(elapsed);
            println!("case={} repeat={} status={} total_ms={elapsed}",case.id,repeat,sample["status"]);
            samples.push(sample);
        }
    }
    let report = json!({
        "benchmark":"local_visual_assessment_only",
        "model":model,
        "sample_count":samples.len(),
        "minimum_urgency_pass_count":passed,
        "p50_ms":percentile(&times,0.5),
        "p95_ms":percentile(&times,0.95),
        "limitations":"No database, network image download, detector, service queue or real operational approval. Expected labels must be independently reviewed. Not an end-to-end acceptance result.",
        "samples":samples
    });
    fs::write(&args[1],serde_json::to_vec_pretty(&report)?)?;
    if passed != cases.len()*repeats {
        return Err("At least one case failed the minimum urgency or assessment gate. See output.".into());
    }
    Ok(())
}
