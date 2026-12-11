//! « CLI factice » pour les tests et l'E2E : aucune CLI réelle n'est lancée,
//! aucun quota consommé. Réservée aux builds debug. Elle applique la solution
//! décrite par la tâche, puis renvoie une sortie JSON au format de Claude Code
//! avec des tokens synthétiques (moins nombreux pour `optimized`).

use super::tasks::{Task, write_files};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const FAKE_ID: &str = "fake";

pub fn enabled() -> bool {
    cfg!(debug_assertions)
}

/// Durée simulée d'une exécution, réglable par `PSAS_BENCH_FAKE_DELAY_MS`.
pub fn default_delay() -> Duration {
    let ms = std::env::var("PSAS_BENCH_FAKE_DELAY_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(1200);
    Duration::from_millis(ms)
}

/// Tokens synthétiques : `optimized` consomme environ 40 % de moins.
pub fn synthetic_tokens(task: &Task, variant: &str, rep: u32) -> (i64, i64, i64, i64) {
    let base = task.est_tokens as f64 / 10.0;
    let f = if variant == "optimized" { 0.6 } else { 1.0 };
    let jitter = 1.0 + (rep % 3) as f64 * 0.02;
    let k = base * f * jitter;
    (
        (k * 0.1) as i64,
        (k * 0.05) as i64,
        (k * 0.8) as i64,
        (k * 0.05) as i64,
    )
}

/// Renvoie la sortie standard simulée, ou `Err("cancelled")`.
pub fn run(
    task: &Task,
    variant: &str,
    rep: u32,
    dir: &Path,
    cancel: &AtomicBool,
    total: Duration,
) -> Result<String, String> {
    let start = Instant::now();
    while start.elapsed() < total {
        if cancel.load(Ordering::SeqCst) {
            return Err("cancelled".into());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let skip = task.fake.baseline_fails && variant == "baseline";
    if !skip {
        write_files(dir, &task.fake.solution)?;
    }
    let (i, o, cr, cw) = synthetic_tokens(task, variant, rep);
    let answer = if skip {
        "I could not do it.".to_string()
    } else {
        task.fake.answer.clone()
    };
    Ok(serde_json::json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "result": answer,
        "total_cost_usd": (i + o + cr + cw) as f64 / 1_000_000.0 * 2.0,
        "usage": {
            "input_tokens": i,
            "output_tokens": o,
            "cache_read_input_tokens": cr,
            "cache_creation_input_tokens": cw
        }
    })
    .to_string())
}
