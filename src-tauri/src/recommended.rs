//! Pack « Recommandé » : les trois leviers d'économie intégrés à l'app (contexte
//! lean avec skills gardées, `--effort` par niveau, routage Haiku/Sonnet/Opus).
//! Actif par défaut, aucun téléchargement. Le désactiver remet les profils
//! claude intégrés aux réglages bruts de la CLI ; le réactiver ne remet que ce
//! que la désactivation avait changé : un réglage personnalisé n'est jamais écrasé.

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::lean::{self, ContextMode, ProfileContext};

fn db_err(e: rusqlite::Error) -> String {
    e.to_string()
}

/// Skill externe qu'un futur run pourrait ajouter au pack (vide aujourd'hui).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExtraSkill {
    pub repo: String,
    pub skill: String,
}

/// Une preuve mesurée au banc : une suite de tâches, comparée à la CLI brute.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Proof {
    /// Identifiant de la suite (traduit côté interface).
    pub suite: &'static str,
    pub tasks: u32,
    /// Variation du coût par tâche face à la CLI brute, en pourcent (négatif = moins cher).
    pub cost_vs_baseline_pct: i32,
    pub success_ok: u32,
    pub success_total: u32,
    pub measured_on: &'static str,
}

/// Réglage ou consigne évalué mais non retenu dans le pack.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Evaluated {
    /// Identifiant (traduit côté interface).
    pub name: &'static str,
    /// `rejected` ou `unmeasured`.
    pub verdict: &'static str,
    pub reason: &'static str,
    pub measured_on: Option<&'static str>,
}

/// Définition (données) du pack recommandé et de sa justification mesurée.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecommendedPack {
    pub id: &'static str,
    /// Leviers intégrés (identifiants, traduits côté interface).
    pub levers: Vec<&'static str>,
    /// Preuves mesurées, de la plus ancienne à la plus récente.
    pub proofs: Vec<Proof>,
    /// Évalués, non retenus.
    pub evaluated: Vec<Evaluated>,
    /// Skills externes optionnelles : vide pour l'instant.
    pub extra_skills: Vec<ExtraSkill>,
    /// Vrai si le pack télécharge quelque chose : l'UI doit alors confirmer.
    pub needs_download_confirm: bool,
}

impl RecommendedPack {
    /// Preuve de référence (première suite mesurée) pour les estimations d'économie.
    pub fn primary(&self) -> &Proof {
        &self.proofs[0]
    }
}

pub fn definition() -> RecommendedPack {
    let extra_skills: Vec<ExtraSkill> = Vec::new();
    RecommendedPack {
        id: "recommended",
        levers: vec!["lean", "effort", "routing"],
        proofs: vec![
            Proof {
                suite: "shop",
                tasks: 7,
                cost_vs_baseline_pct: -92,
                success_ok: 14,
                success_total: 14,
                measured_on: "2026-12-12",
            },
            Proof {
                suite: "ponytail",
                tasks: 19,
                cost_vs_baseline_pct: -81,
                success_ok: 19,
                success_total: 19,
                measured_on: "2026-12-13",
            },
            Proof {
                suite: "swebench",
                tasks: 8,
                cost_vs_baseline_pct: -75,
                success_ok: 8,
                success_total: 8,
                measured_on: "2026-12-13",
            },
        ],
        evaluated: vec![
            Evaluated {
                name: "ponytail",
                verdict: "rejected",
                reason: "ponytail",
                measured_on: Some("2026-12-13"),
            },
            Evaluated {
                name: "compactor",
                verdict: "rejected",
                reason: "compactor",
                measured_on: Some("2026-12-13"),
            },
        ],
        needs_download_confirm: !extra_skills.is_empty(),
        extra_skills,
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecommendedState {
    pub pack: RecommendedPack,
    pub enabled: bool,
}

const ENABLED_KEY: &str = "recommended.enabled";
const CTX_KEY: &str = "recommended.ctxIds";
const MODEL_KEY: &str = "recommended.modelIds";

fn ensure(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
        [],
    )
    .map_err(db_err)?;
    Ok(())
}

fn read(conn: &Connection, key: &str) -> Result<Option<String>, String> {
    conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        params![key],
        |r| r.get(0),
    )
    .optional()
    .map_err(db_err)
}

fn write(conn: &Connection, key: &str, value: &str) -> Result<(), String> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = ?2",
        params![key, value],
    )
    .map_err(db_err)?;
    Ok(())
}

fn ids_of(conn: &Connection, key: &str) -> Result<Vec<i64>, String> {
    Ok(read(conn, key)?
        .unwrap_or_default()
        .split(',')
        .filter_map(|s| s.parse().ok())
        .collect())
}

fn join(ids: &[i64]) -> String {
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}

/// Actif par défaut : seule une désactivation explicite l'éteint.
pub fn is_enabled(conn: &Connection) -> Result<bool, String> {
    ensure(conn)?;
    Ok(read(conn, ENABLED_KEY)?.as_deref() != Some("false"))
}

fn builtin_claude_ids(conn: &Connection, only_dev: bool) -> Result<Vec<i64>, String> {
    let sql = if only_dev {
        "SELECT id FROM profiles WHERE builtin = 1 AND cli_id = 'claude' AND role = 'dev'"
    } else {
        "SELECT id FROM profiles WHERE builtin = 1 AND cli_id = 'claude'"
    };
    let mut stmt = conn.prepare(sql).map_err(db_err)?;
    let rows = stmt.query_map([], |r| r.get(0)).map_err(db_err)?;
    rows.collect::<Result<_, _>>().map_err(db_err)
}

fn ctx(id: i64, context: ContextMode, effort_by_tier: bool) -> ProfileContext {
    ProfileContext {
        profile_id: id,
        context,
        effort_by_tier,
    }
}

fn model_of(conn: &Connection, id: i64) -> Result<Option<String>, String> {
    let m: Option<Option<String>> = conn
        .query_row(
            "SELECT model FROM profiles WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_err)?;
    Ok(m.flatten().filter(|s| !s.trim().is_empty()))
}

fn set_model(conn: &Connection, id: i64, model: Option<&str>) -> Result<(), String> {
    conn.execute(
        "UPDATE profiles SET model = ?1 WHERE id = ?2",
        params![model, id],
    )
    .map_err(db_err)?;
    Ok(())
}

/// Active ou désactive le pack. Désactiver : les profils claude intégrés encore
/// sur le réglage recommandé repassent au brut (contexte `off`, effort coupé,
/// modèle du Dev vidé) et sont mémorisés. Activer : seuls les profils mémorisés
/// qui sont toujours au réglage brut reviennent au recommandé.
pub fn set_enabled(conn: &Connection, enabled: bool) -> Result<(), String> {
    ensure(conn)?;
    let was = is_enabled(conn)?;
    if enabled {
        for id in ids_of(conn, CTX_KEY)? {
            if lean::get(conn, id)? == ctx(id, ContextMode::Off, false) {
                lean::set(conn, &ctx(id, ContextMode::Lean, true))?;
            }
        }
        for id in ids_of(conn, MODEL_KEY)? {
            if model_of(conn, id)?.is_none() {
                set_model(conn, id, Some(crate::routing::AUTO))?;
            }
        }
        write(conn, CTX_KEY, "")?;
        write(conn, MODEL_KEY, "")?;
        write(conn, ENABLED_KEY, "true")
    } else {
        if !was {
            return Ok(());
        }
        let mut touched = Vec::new();
        for id in builtin_claude_ids(conn, false)? {
            if lean::get(conn, id)? == ctx(id, ContextMode::Lean, true) {
                lean::set(conn, &ctx(id, ContextMode::Off, false))?;
                touched.push(id);
            }
        }
        let mut models = Vec::new();
        for id in builtin_claude_ids(conn, true)? {
            if crate::routing::is_auto(model_of(conn, id)?.as_deref()) {
                set_model(conn, id, None)?;
                models.push(id);
            }
        }
        write(conn, CTX_KEY, &join(&touched))?;
        write(conn, MODEL_KEY, &join(&models))?;
        write(conn, ENABLED_KEY, "false")
    }
}

pub fn state(conn: &Connection) -> Result<RecommendedState, String> {
    Ok(RecommendedState {
        pack: definition(),
        enabled: is_enabled(conn)?,
    })
}

#[tauri::command]
pub fn recommended_pack(db: tauri::State<crate::projects::Db>) -> Result<RecommendedState, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    state(&conn)
}

#[tauri::command]
pub fn recommended_pack_set(
    db: tauri::State<crate::projects::Db>,
    enabled: bool,
) -> Result<RecommendedState, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    set_enabled(&conn, enabled)?;
    state(&conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::profiles::init(&c, "claude").unwrap();
        lean::init(&c).unwrap();
        lean::migrate_defaults(&c).unwrap();
        c
    }

    fn dev_id(c: &Connection) -> i64 {
        builtin_claude_ids(c, true).unwrap()[0]
    }

    #[test]
    fn actif_par_defaut_avec_reglages_recommandes() {
        let c = db();
        assert!(is_enabled(&c).unwrap());
        for id in builtin_claude_ids(&c, false).unwrap() {
            assert_eq!(lean::get(&c, id).unwrap(), ctx(id, ContextMode::Lean, true));
        }
        assert!(crate::routing::is_auto(
            model_of(&c, dev_id(&c)).unwrap().as_deref()
        ));
    }

    #[test]
    fn definition_sans_skill_externe_ni_telechargement() {
        let d = definition();
        assert!(d.extra_skills.is_empty());
        assert!(!d.needs_download_confirm);
        assert_eq!(d.levers.len(), 3);
        assert_eq!(d.proofs.len(), 3);
        assert_eq!(d.proofs[2].suite, "swebench");
        assert_eq!(d.proofs[2].cost_vs_baseline_pct, -75);
        assert_eq!(d.evaluated.len(), 2);
    }

    #[test]
    fn desactiver_puis_reactiver() {
        let c = db();
        set_enabled(&c, false).unwrap();
        assert!(!is_enabled(&c).unwrap());
        for id in builtin_claude_ids(&c, false).unwrap() {
            assert_eq!(lean::get(&c, id).unwrap(), ctx(id, ContextMode::Off, false));
        }
        assert_eq!(model_of(&c, dev_id(&c)).unwrap(), None);
        set_enabled(&c, true).unwrap();
        assert!(is_enabled(&c).unwrap());
        for id in builtin_claude_ids(&c, false).unwrap() {
            assert_eq!(lean::get(&c, id).unwrap(), ctx(id, ContextMode::Lean, true));
        }
        assert_eq!(
            model_of(&c, dev_id(&c)).unwrap().as_deref(),
            Some(crate::routing::AUTO)
        );
    }

    #[test]
    fn reglage_personnalise_jamais_ecrase() {
        let c = db();
        let ids = builtin_claude_ids(&c, false).unwrap();
        // Un profil réglé à la main (bare) ne bouge ni à la désactivation ni à la réactivation.
        lean::set(&c, &ctx(ids[0], ContextMode::Bare, false)).unwrap();
        // Le Dev reçoit un modèle explicite : le routage n'est pas touché non plus.
        let dev = dev_id(&c);
        set_model(&c, dev, Some("opus")).unwrap();
        set_enabled(&c, false).unwrap();
        assert_eq!(
            lean::get(&c, ids[0]).unwrap(),
            ctx(ids[0], ContextMode::Bare, false)
        );
        assert_eq!(model_of(&c, dev).unwrap().as_deref(), Some("opus"));
        // Pendant la désactivation, l'utilisateur règle un autre profil à la main.
        let other = *ids.iter().find(|i| **i != ids[0] && **i != dev).unwrap();
        lean::set(&c, &ctx(other, ContextMode::Minimal, false)).unwrap();
        set_enabled(&c, true).unwrap();
        assert_eq!(
            lean::get(&c, ids[0]).unwrap(),
            ctx(ids[0], ContextMode::Bare, false)
        );
        assert_eq!(
            lean::get(&c, other).unwrap(),
            ctx(other, ContextMode::Minimal, false)
        );
        assert_eq!(model_of(&c, dev).unwrap().as_deref(), Some("opus"));
    }

    #[test]
    fn profil_personnalise_non_integre_intact() {
        let c = db();
        c.execute(
            "INSERT INTO profiles (name, role, cli_id, permission_mode, builtin)
             VALUES ('Perso', 'dev', 'claude', 'ask', 0)",
            [],
        )
        .unwrap();
        let custom = c.last_insert_rowid();
        lean::set(&c, &ctx(custom, ContextMode::Lean, true)).unwrap();
        set_enabled(&c, false).unwrap();
        assert_eq!(
            lean::get(&c, custom).unwrap(),
            ctx(custom, ContextMode::Lean, true)
        );
        set_enabled(&c, true).unwrap();
        assert_eq!(
            lean::get(&c, custom).unwrap(),
            ctx(custom, ContextMode::Lean, true)
        );
    }
}
