//! « CLI factice » pour les tests et l'E2E : aucune CLI réelle n'est lancée,
//! aucun quota consommé. Réservée aux builds debug. Elle applique la solution
//! décrite par la tâche, puis renvoie une sortie JSON au format de Claude Code
//! avec des tokens synthétiques (moins nombreux pour `optimized`).

use super::tasks::{Task, write_files};
use crate::usage::pricing;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const FAKE_ID: &str = "fake";

pub fn enabled() -> bool {
    cfg!(debug_assertions)
}

/// La démo (`demo.rs`) réutilise cette CLI factice (solutions de tâches, tokens
/// synthétiques, prix) y compris en release. Le banc, lui, ne l'expose qu'en
/// debug (`enabled`) : la démo n'écrit jamais dans ses résultats.
pub fn enabled_for_demo() -> bool {
    true
}

/// Durée simulée d'une exécution, réglable par `PSAS_BENCH_FAKE_DELAY_MS`.
pub fn default_delay() -> Duration {
    let ms = std::env::var("PSAS_BENCH_FAKE_DELAY_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(1200);
    Duration::from_millis(ms)
}

/// Modèle de la CLI factice quand aucun `--model` n'est demandé.
pub const DEFAULT_MODEL: &str = "claude-sonnet-5-5";

/// Tokens synthétiques : les variantes autres que `baseline` consomment
/// environ 40 % de moins (le routage change le modèle, pas le nombre de tokens).
pub fn synthetic_tokens(task: &Task, variant: &str, rep: u32) -> (i64, i64, i64, i64) {
    let base = task.est_tokens as f64 / 10.0;
    let f = if variant == "baseline" { 1.0 } else { 0.6 };
    let jitter = 1.0 + (rep % 3) as f64 * 0.02;
    let k = base * f * jitter;
    (
        (k * 0.1) as i64,
        (k * 0.05) as i64,
        (k * 0.8) as i64,
        (k * 0.05) as i64,
    )
}

/// Solution de référence d'une suite externe, appliquée au dossier de travail.
pub type Gold<'a> = &'a dyn Fn(&Path) -> Result<(), String>;

/// Options d'une exécution factice.
#[derive(Default)]
pub struct Opts<'a> {
    /// Modèle demandé (`--model`), s'il y en a un.
    pub model: Option<&'a str>,
    /// Suites externes : solution de référence à jouer.
    pub gold: Option<Gold<'a>>,
}

/// Renvoie la sortie standard simulée, ou `Err("cancelled")`.
pub fn run(
    task: &Task,
    variant: &str,
    rep: u32,
    dir: &Path,
    cancel: &AtomicBool,
    total: Duration,
    opts: Opts<'_>,
) -> Result<String, String> {
    let Opts { model, gold } = opts;
    let start = Instant::now();
    while start.elapsed() < total {
        if cancel.load(Ordering::SeqCst) {
            return Err("cancelled".into());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let weak = task.fake.weak_model_fails
        && model.is_some_and(|m| pricing::resolve_alias(m).contains("haiku"));
    let skip = (task.fake.baseline_fails && variant == "baseline") || weak;
    if !skip {
        write_files(dir, &task.fake.solution)?;
        // Suites externes : la solution de référence vient du cache épinglé.
        if let Some(apply) = gold {
            apply(dir)?;
        }
    }
    let (i, o, cr, cw) = synthetic_tokens(task, variant, rep);
    // Alias demandé (`haiku`, …) ou modèle par défaut, nom complet dans la sortie.
    let full = model.map_or_else(|| DEFAULT_MODEL.to_string(), pricing::resolve_alias);
    let cost = pricing::cost(&full, i, o, cr, cw).unwrap_or(0.0);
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
        "total_cost_usd": cost,
        "modelUsage": {
            full: {
                "inputTokens": i,
                "outputTokens": o,
                "cacheReadInputTokens": cr,
                "cacheCreationInputTokens": cw,
                "costUSD": cost
            }
        },
        "usage": {
            "input_tokens": i,
            "output_tokens": o,
            "cache_read_input_tokens": cr,
            "cache_creation_input_tokens": cw
        }
    })
    .to_string())
}
