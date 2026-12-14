use crate::projects::Db;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use tauri::Manager;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    System,
    Fr,
    En,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct CliSetting {
    pub enabled: bool,
    pub custom_path: Option<String>,
}

impl Default for CliSetting {
    fn default() -> Self {
        Self {
            enabled: true,
            custom_path: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum BudgetUnit {
    #[default]
    Tokens,
    Usd,
}

/// Budget optionnel d'un CLI sans quota dans ses journaux (ex. Claude Code),
/// par fenêtre glissante de 5 h et de 7 jours.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Budget {
    pub unit: BudgetUnit,
    pub five_hour: Option<f64>,
    pub week: Option<f64>,
}

/// Alertes : fin de session, attente probable, dérive de consommation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Notifications {
    pub session_end: bool,
    pub waiting: bool,
    pub drift: bool,
    /// Silence (en secondes) avant de signaler une attente probable.
    pub waiting_seconds: u32,
    /// Seuil de débit (hors lecture cache) sur 10 minutes glissantes.
    pub drift_tokens_per_10_min: u64,
    /// Notification Windows avec boutons pour répondre à une demande d'agent
    /// (`ask_user`) sans ouvrir l'app (M9.2).
    pub toast_actions: bool,
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            session_end: true,
            waiting: true,
            drift: true,
            waiting_seconds: 30,
            drift_tokens_per_10_min: 2_000_000,
            toast_actions: true,
        }
    }
}

/// Télémétrie locale des CLI (coût en direct, M6.2).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Telemetry {
    /// Injecte les variables OpenTelemetry (métriques seulement) dans les
    /// terminaux claude pour alimenter le coût en direct.
    pub inject_otel: bool,
}

impl Default for Telemetry {
    fn default() -> Self {
        Self { inject_otel: true }
    }
}

/// Compacteur de sorties (`compact.rs`) : désactivé par défaut tant que le
/// banc (variante `lean-effort-routed-compact`) ne l'a pas validé.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Compact {
    pub enabled: bool,
    /// Taille (octets) en dessous de laquelle une sortie est renvoyée telle quelle.
    pub threshold_bytes: usize,
}

impl Default for Compact {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_bytes: crate::compact::DEFAULT_THRESHOLD,
        }
    }
}

/// Politique de mise à jour. `Notify` : on prévient, rien n'est installé sans clic.
/// `Auto` : téléchargement en arrière-plan, installation au prochain redémarrage.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum UpdateMode {
    Off,
    #[default]
    Notify,
    Auto,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub language: Language,
    pub default_cli_id: Option<String>,
    pub clis: BTreeMap<String, CliSetting>,
    pub budgets: BTreeMap<String, Budget>,
    /// Quota hebdo de référence par CLI, en $ estimés : sert à exprimer les
    /// coûts en % quand aucun quota réel n'est connu. Absent : valeur par
    /// défaut (`DEFAULT_REFERENCE_WEEK_USD`) ; 0 : estimation désactivée.
    pub reference_week_usd: BTreeMap<String, f64>,
    pub notifications: Notifications,
    /// Modèle par CLI et par niveau de tâche (M6.1).
    pub routing: crate::routing::Routing,
    pub telemetry: Telemetry,
    /// Compacteur de sorties d'outils (hook PostToolUse + outils MCP).
    pub compact: Compact,
    /// Reprend seuls les agents interrompus au démarrage (M8.3).
    pub auto_resume: bool,
    /// Mises à jour : ne pas vérifier, prévenir (défaut) ou installer seul.
    pub update_mode: UpdateMode,
    /// La prise en main (onboarding) a été faite ou passée (M9.2).
    pub onboarding_done: bool,
    /// Dossier de travail et de cache du banc (suites externes, images, dépôts) ;
    /// vide : sous le dossier de données de l'application.
    pub bench_work_dir: Option<String>,
}

/// Quota hebdo de référence par défaut (en $ estimés, ordre de grandeur d'un
/// abonnement courant) : une estimation, pas une valeur lue chez le fournisseur.
pub const DEFAULT_REFERENCE_WEEK_USD: f64 = 100.0;

impl Settings {
    /// Quota hebdo de référence (USD estimés) d'un CLI ; `None` si désactivé.
    pub fn reference_week(&self, cli: &str) -> Option<f64> {
        let v = self
            .reference_week_usd
            .get(cli)
            .copied()
            .unwrap_or(DEFAULT_REFERENCE_WEEK_USD);
        (v.is_finite() && v > 0.0).then_some(v)
    }

    /// Ajoute une entrée par CLI connue et retire les identifiants inconnus.
    fn normalized(mut self) -> Self {
        let ids = crate::clis::known_ids();
        self.clis.retain(|k, _| ids.contains(&k.as_str()));
        self.budgets.retain(|k, _| ids.contains(&k.as_str()));
        self.reference_week_usd
            .retain(|k, v| ids.contains(&k.as_str()) && v.is_finite() && *v >= 0.0);
        for id in &ids {
            self.clis.entry((*id).to_string()).or_default();
        }
        self.routing.normalize(&ids);
        // La CLI Gemini a été remplacée par Antigravity.
        if self.default_cli_id.as_deref() == Some("gemini") {
            self.default_cli_id = Some("agy".into());
        }
        self
    }
}

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

pub fn init(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        )",
        [],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Relit les réglages : une ligne par clé de premier niveau (valeur JSON).
/// Une valeur illisible retombe sur le défaut de sa clé.
pub fn load(conn: &Connection) -> Result<Settings, String> {
    let mut stmt = conn
        .prepare("SELECT key, value FROM settings")
        .map_err(db_err)?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(db_err)?;
    let mut obj = Map::new();
    for row in rows {
        let (k, v) = row.map_err(db_err)?;
        if let Ok(v) = serde_json::from_str::<Value>(&v) {
            obj.insert(k, v);
        }
    }
    // Migration de l'ancien interrupteur : activé -> prévenir, désactivé -> ne pas vérifier.
    if !obj.contains_key("updateMode")
        && let Some(old) = obj.get("updateCheckOnStart").and_then(Value::as_bool)
    {
        let mode = if old { "notify" } else { "off" };
        obj.insert("updateMode".into(), Value::String(mode.into()));
    }
    let mut candidate = obj.clone();
    loop {
        match serde_json::from_value::<Settings>(Value::Object(candidate.clone())) {
            Ok(s) => return Ok(s.normalized()),
            Err(_) => {
                // Retire les clés invalides une à une pour garder le reste.
                let bad = candidate.keys().find(|k| {
                    let mut single = Map::new();
                    single.insert((*k).clone(), candidate[*k].clone());
                    serde_json::from_value::<Settings>(Value::Object(single)).is_err()
                });
                match bad.cloned() {
                    Some(k) => {
                        candidate.remove(&k);
                    }
                    None => return Ok(Settings::default().normalized()),
                }
            }
        }
    }
}

fn merge(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(b), Value::Object(p)) => {
            for (k, v) in p {
                match b.get_mut(k) {
                    Some(slot) if v.is_object() => merge(slot, v),
                    _ => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (b, p) => *b = p.clone(),
    }
}

/// Fusionne un patch partiel (objets fusionnés récursivement, `null` efface)
/// puis enregistre. Un patch invalide est refusé sans rien modifier.
pub fn update(conn: &Connection, patch: &Value) -> Result<Settings, String> {
    if !patch.is_object() {
        return Err("Réglages invalides : objet attendu".into());
    }
    let current = load(conn)?;
    let mut value = serde_json::to_value(&current).map_err(|e| e.to_string())?;
    merge(&mut value, patch);
    // `null` retire le budget d'un CLI.
    if let Some(Value::Object(b)) = value.get_mut("budgets") {
        b.retain(|_, v| !v.is_null());
    }
    // `null` rétablit la valeur par défaut du quota de référence.
    if let Some(Value::Object(b)) = value.get_mut("referenceWeekUsd") {
        b.retain(|_, v| !v.is_null());
    }
    let next: Settings =
        serde_json::from_value(value).map_err(|e| format!("Réglages invalides : {e}"))?;
    let next = next.normalized();
    let Value::Object(map) = serde_json::to_value(&next).map_err(|e| e.to_string())? else {
        return Err("Réglages invalides".into());
    };
    for (k, v) in map {
        conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![k, v.to_string()],
        )
        .map_err(db_err)?;
    }
    Ok(next)
}

#[tauri::command]
pub async fn get_settings(app: tauri::AppHandle) -> Result<Settings, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        load(&conn)
    })
    .await
}

#[tauri::command]
pub async fn update_settings(app: tauri::AppHandle, patch: Value) -> Result<Settings, String> {
    crate::blocking(move || {
        let (before, after) = {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            let before = load(&conn)?;
            (before, update(&conn, &patch)?)
        };
        if before.clis != after.clis {
            crate::clis::invalidate(&app);
        }
        if before.reference_week_usd != after.reference_week_usd {
            // Les parts de quota (%) se recalculent sur l'événement d'usage.
            let _ = tauri::Emitter::emit(&app, "usage-changed", ());
        }
        Ok(after)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn mem() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        c
    }

    #[test]
    fn mode_de_mise_a_jour_defaut_et_migration() {
        assert_eq!(load(&mem()).unwrap().update_mode, UpdateMode::Notify);
        for (old, expected) in [("true", UpdateMode::Notify), ("false", UpdateMode::Off)] {
            let c = mem();
            c.execute(
                "INSERT INTO settings (key, value) VALUES ('updateCheckOnStart', ?1)",
                [old],
            )
            .unwrap();
            assert_eq!(load(&c).unwrap().update_mode, expected);
        }
        // Le nouveau réglage l'emporte sur l'ancien.
        let c = mem();
        c.execute(
            "INSERT INTO settings (key, value) VALUES ('updateCheckOnStart', 'false'), ('updateMode', '\"auto\"')",
            [],
        )
        .unwrap();
        assert_eq!(load(&c).unwrap().update_mode, UpdateMode::Auto);
    }

    #[test]
    fn defauts() {
        let s = load(&mem()).unwrap();
        assert_eq!(s.language, Language::System);
        assert_eq!(s.default_cli_id, None);
        assert_eq!(s.clis.len(), crate::clis::known_ids().len());
        assert!(
            s.clis
                .values()
                .all(|c| c.enabled && c.custom_path.is_none())
        );
    }

    #[test]
    fn mise_a_jour_partielle_et_relecture() {
        let c = mem();
        update(&c, &json!({ "language": "fr" })).unwrap();
        update(
            &c,
            &json!({ "clis": { "codex": { "enabled": false } }, "defaultCliId": "claude" }),
        )
        .unwrap();
        let s = update(
            &c,
            &json!({ "clis": { "codex": { "customPath": "C:/x/codex.exe" } } }),
        )
        .unwrap();
        assert_eq!(s.language, Language::Fr);
        assert_eq!(s.default_cli_id.as_deref(), Some("claude"));
        let codex = &s.clis["codex"];
        assert!(!codex.enabled);
        assert_eq!(codex.custom_path.as_deref(), Some("C:/x/codex.exe"));
        assert!(s.clis["claude"].enabled);
        assert_eq!(load(&c).unwrap(), s);
    }

    #[test]
    fn notifications_defauts_et_patch() {
        let c = mem();
        let n = load(&c).unwrap().notifications;
        assert!(n.session_end && n.waiting && n.drift);
        assert_eq!(
            (n.waiting_seconds, n.drift_tokens_per_10_min),
            (30, 2_000_000)
        );
        let s = update(
            &c,
            &json!({ "notifications": { "waiting": false, "waitingSeconds": 5 } }),
        )
        .unwrap();
        assert!(!s.notifications.waiting && s.notifications.session_end);
        assert_eq!(s.notifications.waiting_seconds, 5);
        assert!(update(&c, &json!({ "notifications": { "waitingSeconds": -1 } })).is_err());
    }

    #[test]
    fn routage_defauts_et_patch() {
        let c = mem();
        let r = load(&c).unwrap().routing;
        assert_eq!(
            r.model("claude", crate::routing::Tier::Light).as_deref(),
            Some("haiku")
        );
        assert_eq!(r.model("codex", crate::routing::Tier::Light), None);
        let s = update(
            &c,
            &json!({ "routing": { "codex": { "light": "gpt-6-luna" }, "claude": { "heavy": "" } } }),
        )
        .unwrap();
        let t = crate::routing::Tier::Heavy;
        assert_eq!(s.routing.model("claude", t), None);
        assert_eq!(
            s.routing
                .model("claude", crate::routing::Tier::Light)
                .as_deref(),
            Some("haiku")
        );
        assert_eq!(
            s.routing
                .model("codex", crate::routing::Tier::Light)
                .as_deref(),
            Some("gpt-6-luna")
        );
        assert_eq!(load(&c).unwrap(), s);
    }

    #[test]
    fn budget_optionnel() {
        let c = mem();
        assert!(load(&c).unwrap().budgets.is_empty());
        let s = update(
            &c,
            &json!({ "budgets": { "claude": { "unit": "usd", "fiveHour": 12.5 }, "inconnu": {} } }),
        )
        .unwrap();
        let b = &s.budgets["claude"];
        assert_eq!(
            (b.unit, b.five_hour, b.week),
            (BudgetUnit::Usd, Some(12.5), None)
        );
        assert!(!s.budgets.contains_key("inconnu"));
        let s = update(&c, &json!({ "budgets": { "claude": { "week": 1000 } } })).unwrap();
        assert_eq!(s.budgets["claude"].five_hour, Some(12.5));
        let s = update(&c, &json!({ "budgets": { "claude": null } })).unwrap();
        assert!(s.budgets.is_empty());
    }

    #[test]
    fn quota_hebdo_de_reference() {
        let c = mem();
        let s = load(&c).unwrap();
        assert_eq!(s.reference_week("claude"), Some(DEFAULT_REFERENCE_WEEK_USD));
        let s = update(
            &c,
            &json!({ "referenceWeekUsd": { "claude": 250, "codex": 0, "inconnu": 5 } }),
        )
        .unwrap();
        assert_eq!(s.reference_week("claude"), Some(250.0));
        assert_eq!(s.reference_week("codex"), None);
        assert!(!s.reference_week_usd.contains_key("inconnu"));
        let s = update(&c, &json!({ "referenceWeekUsd": { "claude": null } })).unwrap();
        assert_eq!(s.reference_week("claude"), Some(DEFAULT_REFERENCE_WEEK_USD));
    }

    #[test]
    fn null_efface_et_invalide_refuse() {
        let c = mem();
        update(&c, &json!({ "defaultCliId": "claude" })).unwrap();
        let s = update(&c, &json!({ "defaultCliId": null })).unwrap();
        assert_eq!(s.default_cli_id, None);
        assert!(update(&c, &json!({ "language": "de" })).is_err());
        assert!(update(&c, &json!("x")).is_err());
        assert_eq!(load(&c).unwrap().language, Language::System);
    }

    #[test]
    fn valeur_illisible_retombe_sur_le_defaut() {
        let c = mem();
        c.execute("INSERT INTO settings VALUES ('language', '\"de\"')", [])
            .unwrap();
        c.execute(
            "INSERT INTO settings VALUES ('defaultCliId', '\"grok\"')",
            [],
        )
        .unwrap();
        let s = load(&c).unwrap();
        assert_eq!(s.language, Language::System);
        assert_eq!(s.default_cli_id.as_deref(), Some("grok"));
    }
}
