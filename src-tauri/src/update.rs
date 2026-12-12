//! Mise à jour automatique signée (M12.1, idée 82).
//!
//! Aucune requête réseau sans action de l'utilisateur : la vérification
//! n'a lieu qu'au clic sur « Rechercher une mise à jour » ou, si le réglage
//! `updateCheckOnStart` est activé (désactivé par défaut), au démarrage.
//! Tant que la clé publique de `tauri.conf.json` est le gabarit
//! (`PLACEHOLDER_*`), tout est inerte : aucune requête, message clair.

use serde::Serialize;
use tauri::{Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;

/// Préfixe de la clé publique de gabarit dans `tauri.conf.json`.
const PLACEHOLDER_PREFIX: &str = "PLACEHOLDER_";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", tag = "status")]
pub enum UpdateStatus {
    /// Clé publique non renseignée : mises à jour désactivées.
    Disabled,
    /// Déjà à jour.
    UpToDate,
    /// Version plus récente disponible.
    Available {
        version: String,
        current: String,
        notes: Option<String>,
    },
}

/// Vrai si la clé publique est absente, vide ou le gabarit.
pub fn is_placeholder(pubkey: Option<&str>) -> bool {
    pubkey.is_none_or(|k| {
        let k = k.trim();
        k.is_empty() || k.starts_with(PLACEHOLDER_PREFIX)
    })
}

fn configured_pubkey(app: &tauri::AppHandle) -> Option<String> {
    app.config()
        .plugins
        .0
        .get("updater")
        .and_then(|v| v.get("pubkey"))
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

fn enabled(app: &tauri::AppHandle) -> bool {
    !is_placeholder(configured_pubkey(app).as_deref())
}

async fn check(app: &tauri::AppHandle) -> Result<UpdateStatus, String> {
    if !enabled(app) {
        return Ok(UpdateStatus::Disabled);
    }
    let updater = app.updater().map_err(|e| e.to_string())?;
    let found = updater.check().await.map_err(|e| e.to_string())?;
    Ok(match found {
        None => UpdateStatus::UpToDate,
        Some(u) => UpdateStatus::Available {
            version: u.version,
            current: u.current_version,
            notes: u.body,
        },
    })
}

/// Recherche une mise à jour (clic de l'utilisateur).
#[tauri::command]
pub async fn update_check(app: tauri::AppHandle) -> Result<UpdateStatus, String> {
    check(&app).await
}

/// Télécharge, vérifie la signature et installe. L'UI a demandé confirmation.
#[tauri::command]
pub async fn update_install(app: tauri::AppHandle) -> Result<(), String> {
    if !enabled(&app) {
        return Err("Mises à jour désactivées (clé publique non renseignée)".into());
    }
    let updater = app.updater().map_err(|e| e.to_string())?;
    let Some(update) = updater.check().await.map_err(|e| e.to_string())? else {
        return Err("Aucune mise à jour disponible".into());
    };
    update
        .download_and_install(|_, _| {}, || {})
        .await
        .map_err(|e| e.to_string())
}

/// Au démarrage, si l'utilisateur l'a demandé : vérifie en arrière-plan et
/// prévient l'interface (événement `update-available`) sans rien installer.
pub fn check_on_start(app: &tauri::AppHandle) {
    let on = {
        let db = app.state::<crate::projects::Db>();
        db.0.lock()
            .ok()
            .and_then(|c| crate::settings::load(&c).ok())
            .is_some_and(|s| s.update_check_on_start)
    };
    if !on || !enabled(app) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Ok(UpdateStatus::Available { version, .. }) = check(&app).await {
            let _ = app.emit("update-available", version);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gabarit_detecte() {
        assert!(is_placeholder(None));
        assert!(is_placeholder(Some("  ")));
        assert!(is_placeholder(Some("PLACEHOLDER_COLLER_LA_CLE_PUBLIQUE")));
        assert!(!is_placeholder(Some(
            "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWdu"
        )));
    }

    #[test]
    fn gabarit_du_depot() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let key = conf["plugins"]["updater"]["pubkey"].as_str();
        assert!(key.is_some(), "clé publique absente de tauri.conf.json");
    }
}
