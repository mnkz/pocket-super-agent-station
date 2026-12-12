//! Consommation de tokens et quotas, lus dans les journaux locaux des CLI.
//! Lecture seule : rien ne quitte le PC.
//!
//! CLI suivies : Claude Code, Codex, Grok Build (`usage.json` par session) et
//! Gemini CLI (`chats/session-*.jsonl`). OpenCode n'est pas suivi : ses sessions
//! sont dans une base SQLite (`~/.local/share/opencode/opencode.db`) dont le
//! schéma change d'une version à l'autre (`session` puis `session_v2`) et qui
//! n'a pas pu être vérifiée sans la CLI installée ; aucun format n'est deviné.
//! Antigravity (`agy`) n'est pas suivi non plus : ses conversations sont des
//! bases SQLite par conversation (`~/.gemini/antigravity-cli/conversations/<id>.db`,
//! tables `steps`, `gen_metadata`…) dont les colonnes utiles sont des blobs
//! protobuf non documentés ; aucun compteur de tokens en JSON (relevé de la
//! structure seule, contenu jamais lu). `agy usage` ne donne que le quota.

pub mod by_cli;
pub mod claude;
pub mod codex;
pub mod dashboard;
pub mod gemini;
pub mod grok;
pub mod ingest;
pub mod pace;
pub mod paths;
pub mod pricing;
pub mod query;
pub mod quota;
pub mod store;
pub mod time;
pub mod waste;

use serde::{Deserialize, Serialize};

/// CLI dont les journaux sont lus.
pub const SUPPORTED: [&str; 4] = ["claude", "codex", "grok", "gemini"];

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
