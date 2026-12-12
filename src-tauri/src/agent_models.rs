//! Modèle affiché sur la carte d'un agent. Ordre : modèle RÉEL du direct OTLP
//! (attribut `model`), puis dernière entrée de consommation des journaux, sinon
//! modèle DEMANDÉ (profil ou routage), marqué « prévu ».

use crate::otel::OtelState;
use crate::projects::Db;
use crate::usage::paths::Resolver;
use serde::Serialize;
use std::collections::HashMap;
use tauri::Manager;

/// Fenêtre de recherche dans les journaux (30 jours, en millisecondes).
const WINDOW_MS: i64 = 30 * 24 * 3600 * 1000;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentModel {
    pub agent_id: i64,
    /// Identifiant brut (`claude-sonnet-5-5`, `sonnet`…).
    pub model: Option<String>,
    /// Libellé lisible (« Sonnet 5.5 »).
    pub label: Option<String>,
    /// Vrai : modèle demandé, pas encore vu en consommation.
    pub planned: bool,
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// « claude-sonnet-5-5 » devient « Sonnet 5.5 », « gpt-6-luna » « GPT-6 Luna ».
/// Les identifiants inconnus restent tels quels.
pub fn format_model(id: &str) -> String {
    let raw = id.trim();
    // Suffixe de contexte (`[1m]`) : sans intérêt sur la carte.
    let base = raw.split('[').next().unwrap_or(raw);
    let lower = base.to_lowercase();
    if matches!(lower.as_str(), "haiku" | "sonnet" | "opus") {
        return capitalize(&lower);
    }
    if let Some(rest) = lower.strip_prefix("claude-") {
        let parts: Vec<&str> = rest.split('-').collect();
        if let Some((family, tail)) = parts.split_first()
            && matches!(*family, "haiku" | "sonnet" | "opus")
        {
            // Version : segments numériques courts ; une date (8 chiffres) est ignorée.
            let ver: Vec<&str> = tail
                .iter()
                .copied()
                .take_while(|p| {
                    !p.is_empty() && p.len() <= 2 && p.chars().all(|c| c.is_ascii_digit())
                })
                .collect();
            let rest_ok = tail[ver.len()..]
                .iter()
                .all(|p| p.len() == 8 && p.chars().all(|c| c.is_ascii_digit()) || *p == "latest");
            if rest_ok {
                let name = capitalize(family);
                return if ver.is_empty() {
                    name
                } else {
                    format!("{name} {}", ver.join("."))
                };
            }
        }
        return raw.to_string();
    }
    if let Some(rest) = lower.strip_prefix("gpt-") {
        let mut parts = rest.split('-');
        let version = parts.next().unwrap_or("");
        let valid = !version.is_empty()
            && version.chars().next().is_some_and(|c| c.is_ascii_digit())
            && version
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.');
        if valid {
            let tail: Vec<String> = parts.map(capitalize).collect();
            return if tail.is_empty() {
                format!("GPT-{version}")
            } else {
                format!("GPT-{version} {}", tail.join(" "))
            };
        }
    }
    raw.to_string()
}

/// Choisit la source du modèle : (identifiant, prévu).
pub fn pick_model(
    live: Option<&str>,
    logged: Option<&str>,
    requested: Option<&str>,
) -> Option<(String, bool)> {
    if let Some(m) = usable(live).or(usable(logged)) {
        return Some((m.to_string(), false));
    }
    usable(requested).map(|m| (m.to_string(), true))
}

fn usable(m: Option<&str>) -> Option<&str> {
    m.map(str::trim)
        .filter(|m| !m.is_empty() && !m.starts_with('<'))
}

/// Dernier modèle vu dans les journaux, par agent.
fn logged_models(
    conn: &rusqlite::Connection,
    resolver: &Resolver,
    since: i64,
) -> Result<HashMap<i64, String>, String> {
    let e = |e: rusqlite::Error| format!("Base de données : {e}");
    let mut stmt = conn
        .prepare("SELECT cwd, model, MAX(ts) FROM usage_events WHERE ts >= ?1 GROUP BY cwd, model")
        .map_err(e)?;
    let rows = stmt
        .query_map([since], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .map_err(e)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(e)?;
    let mut best: HashMap<i64, (i64, String)> = HashMap::new();
    for (cwd, model, ts) in rows {
        if model.trim().is_empty() || model.starts_with('<') {
            continue;
        }
        let Some(agent) = resolver.owner(&cwd).agent_id else {
            continue;
        };
        let cur = best.entry(agent).or_insert((i64::MIN, String::new()));
        if ts > cur.0 {
            *cur = (ts, model);
        }
    }
    Ok(best.into_iter().map(|(k, (_, m))| (k, m)).collect())
}

/// Modèles des agents d'un projet.
#[tauri::command]
pub async fn agent_models(
    app: tauri::AppHandle,
    project_id: i64,
) -> Result<Vec<AgentModel>, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let agents = crate::agents::list(&conn, project_id)?;
        let settings = crate::settings::load(&conn)?;
        let resolver = Resolver::load(&conn)?;
        let since = crate::usage::ingest::now_ms() - WINDOW_MS;
        let logged = logged_models(&conn, &resolver, since).unwrap_or_default();
        let live: HashMap<i64, Option<String>> = app
            .state::<OtelState>()
            .all()
            .into_iter()
            .map(|l| (l.agent_id, l.model))
            .collect();
        let mut out = Vec::new();
        for a in agents {
            let requested = match (a.profile_id, a.cli_id.as_deref()) {
                (Some(pid), Some(cli)) => crate::profiles::get(&conn, pid)?.and_then(|p| {
                    let tier = a.tier.as_deref().and_then(crate::routing::Tier::parse);
                    crate::routing::effective_model(
                        p.model.as_deref(),
                        tier,
                        cli,
                        &settings.routing,
                    )
                }),
                _ => None,
            };
            let picked = pick_model(
                live.get(&a.id).and_then(|m| m.as_deref()),
                logged.get(&a.id).map(String::as_str),
                requested.as_deref(),
            );
            out.push(AgentModel {
                agent_id: a.id,
                label: picked.as_ref().map(|(m, _)| format_model(m)),
                planned: picked.as_ref().is_some_and(|(_, p)| *p),
                model: picked.map(|(m, _)| m),
            });
        }
        Ok(out)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formate_les_modeles() {
        assert_eq!(format_model("claude-sonnet-5-5"), "Sonnet 5.5");
        assert_eq!(format_model("claude-opus-5-5"), "Opus 5.5");
        assert_eq!(format_model("claude-haiku-5-5"), "Haiku 5.5");
        assert_eq!(format_model("claude-sonnet-4-5-20250929"), "Sonnet 4.5");
        assert_eq!(format_model("claude-opus-5-5[1m]"), "Opus 5.5");
        assert_eq!(format_model("claude-opus-5"), "Opus 5");
        assert_eq!(format_model("gpt-6-luna"), "GPT-6 Luna");
        assert_eq!(format_model("gpt-5.6-luna"), "GPT-5.6 Luna");
        assert_eq!(format_model("gpt-6"), "GPT-6");
        assert_eq!(format_model("sonnet"), "Sonnet");
        assert_eq!(format_model("opus"), "Opus");
        // Inconnus : tels quels.
        assert_eq!(format_model("grok-4.7-build-fast"), "grok-4.7-build-fast");
        assert_eq!(format_model("claude-fable-1"), "claude-fable-1");
        assert_eq!(format_model("gpt-oss"), "gpt-oss");
        assert_eq!(format_model(""), "");
    }

    #[test]
    fn source_du_modele() {
        let some = |m: &str| Some((m.to_string(), false));
        assert_eq!(pick_model(Some("a"), Some("b"), Some("c")), some("a"));
        assert_eq!(pick_model(None, Some("b"), Some("c")), some("b"));
        assert_eq!(
            pick_model(Some(" "), Some("<synthetic>"), Some("c")),
            Some(("c".into(), true))
        );
        assert_eq!(pick_model(None, None, None), None);
    }

    #[test]
    fn dernier_modele_des_journaux_par_agent() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE usage_events (cwd TEXT, model TEXT, ts INTEGER);
             INSERT INTO usage_events VALUES ('C:/w/a', 'claude-haiku-5-5', 10);
             INSERT INTO usage_events VALUES ('C:/w/a/sub', 'claude-sonnet-5-5', 20);
             INSERT INTO usage_events VALUES ('C:/w/a', '<synthetic>', 30);
             INSERT INTO usage_events VALUES ('C:/w/b', 'gpt-6-luna', 5);
             INSERT INTO usage_events VALUES ('C:/ailleurs', 'x', 99);
             INSERT INTO usage_events VALUES ('C:/w/b', 'vieux', -5);",
        )
        .unwrap();
        let r = Resolver::new(
            false,
            [("C:/w/a".to_string(), 1, 1), ("C:/w/b".to_string(), 2, 1)],
            [("C:/p".to_string(), 1)],
        );
        let m = logged_models(&c, &r, 0).unwrap();
        assert_eq!(m.get(&1).map(String::as_str), Some("claude-sonnet-5-5"));
        assert_eq!(m.get(&2).map(String::as_str), Some("gpt-6-luna"));
        assert_eq!(m.len(), 2);
    }
}
