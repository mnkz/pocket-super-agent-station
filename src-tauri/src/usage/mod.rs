//! Consommation de tokens et quotas, lus dans les journaux locaux des CLI.
//! Lecture seule : rien ne quitte le PC.
//!
//! Gemini CLI et Grok CLI ne sont pas pris en charge : leurs journaux locaux
//! n'ont pas de format de compteurs de tokens exploitable de façon stable
//! (Gemini : quelques sessions seulement, sans cwd ; Grok : journaux de debug).

pub mod claude;
pub mod codex;
pub mod dashboard;
pub mod ingest;
pub mod pace;
pub mod paths;
pub mod pricing;
pub mod query;
pub mod quota;
pub mod store;
pub mod time;

use serde::{Deserialize, Serialize};

/// CLI dont les journaux sont lus.
pub const SUPPORTED: [&str; 2] = ["claude", "codex"];

#[derive(Debug, Clone, PartialEq)]
pub struct UsageEvent {
    pub cli_id: String,
    pub session_id: String,
    pub cwd: String,
    pub model: String,
    /// Millisecondes depuis l'epoch.
    pub ts: i64,
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    pub dedup_key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RateWindow {
    pub used_percent: f64,
    pub window_minutes: i64,
    /// Secondes depuis l'epoch.
    pub resets_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RateSnapshot {
    /// Millisecondes depuis l'epoch (date de la ligne du journal).
    pub ts: i64,
    pub primary: Option<RateWindow>,
    pub secondary: Option<RateWindow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Owner {
    pub agent_id: Option<i64>,
    pub project_id: Option<i64>,
}

/// Lance l'ingestion en arrière-plan : scan initial (30 jours) puis surveillance.
pub fn start(app: tauri::AppHandle, db_path: std::path::PathBuf) {
    use tauri::{Emitter, Manager};
    let Ok(home) = app.path().home_dir() else {
        return;
    };
    let roots = ingest::Roots::from_home(&home);
    let handle = app.clone();
    std::thread::spawn(move || {
        ingest::run(&db_path, &roots, move || {
            let _ = handle.emit("usage-changed", ());
            crate::alerts::on_usage_changed(&handle);
        });
    });
}
