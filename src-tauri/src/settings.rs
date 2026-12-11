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

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub language: Language,
    pub default_cli_id: Option<String>,
    pub clis: BTreeMap<String, CliSetting>,
}

impl Settings {
    /// Ajoute une entrée par CLI connue et retire les identifiants inconnus.
    fn normalized(mut self) -> Self {
        let ids = crate::clis::known_ids();
        self.clis.retain(|k, _| ids.contains(&k.as_str()));
        for id in ids {
            self.clis.entry(id.to_string()).or_default();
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
