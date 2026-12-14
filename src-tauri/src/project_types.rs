//! Configurateur « type de projet » (M11.2, idée 75). Les modèles sont des
//! données embarquées (`project-types.json`) : description, skills conseillées
//! (recherches dans la bibliothèque, facultatives hors ligne), profils d'agents
//! suggérés et un court texte d'instructions. L'application écrit ce texte dans
//! un bloc `<!-- psas:type:start/end -->` d'AGENTS.md, CLAUDE.md ou GEMINI.md,
//! après aperçu et confirmation, sans jamais toucher au contenu hors du bloc
//! (même mécanique que les règles, `rules.rs`).

use crate::projects::Db;
use crate::rules::{FileDiff, TARGETS};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::Manager;

pub const START: &str = "<!-- psas:type:start -->";
pub const END: &str = "<!-- psas:type:end -->";
const MAX_INSTRUCTIONS: usize = 8_000;
const DATA: &str = include_str!("../project-types.json");

#[derive(Debug, Deserialize)]
struct L {
    fr: String,
    en: String,
}

impl L {
    fn pick(&self, lang: &str) -> String {
        if lang == "fr" {
            self.fr.clone()
        } else {
            self.en.clone()
        }
    }
}

#[derive(Debug, Deserialize)]
struct RawSkill {
    query: String,
    label: L,
}

#[derive(Debug, Deserialize)]
struct RawProfile {
    role: String,
    tier: String,
}

#[derive(Debug, Deserialize)]
struct RawType {
    id: String,
    name: L,
    description: L,
    skills: Vec<RawSkill>,
    profiles: Vec<RawProfile>,
    instructions: L,
    combo: String,
    /// Qualité visuelle activée par défaut pour ce type (web / app front).
    #[serde(default, rename = "visualQuality")]
    visual_quality: bool,
}

#[derive(Debug, Deserialize)]
struct RawFile {
    types: Vec<RawType>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SkillHint {
    /// Recherche à lancer dans la bibliothèque de skills.
    pub query: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProfileHint {
    /// `orchestrator`, `dev`, `reviewer` ou `tester`.
    pub role: String,
    /// `light`, `standard` ou `heavy`.
    pub tier: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProjectTypeInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub skills: Vec<SkillHint>,
    pub profiles: Vec<ProfileHint>,
    pub instructions: String,
    /// Combo de skills recommandé (identifiant de `skill-packs.json`).
    pub combo: String,
}

/// Le type de projet active-t-il la qualité visuelle par défaut ?
pub fn default_visual_quality(type_id: &str) -> bool {
    let raw: RawFile = serde_json::from_str(DATA).expect("project-types.json valide");
    raw.types
        .iter()
        .any(|t| t.id == type_id && t.visual_quality)
}

/// Modèles intégrés, textes dans la langue demandée (`fr`, sinon anglais).
pub fn builtin(lang: &str) -> Vec<ProjectTypeInfo> {
    let raw: RawFile = serde_json::from_str(DATA).expect("project-types.json valide");
    raw.types
        .into_iter()
        .map(|t| ProjectTypeInfo {
            id: t.id,
            name: t.name.pick(lang),
            description: t.description.pick(lang),
            skills: t
                .skills
                .into_iter()
                .map(|s| SkillHint {
                    query: s.query,
                    label: s.label.pick(lang),
                })
                .collect(),
            profiles: t
                .profiles
                .into_iter()
                .map(|p| ProfileHint {
                    role: p.role,
                    tier: p.tier,
                })
                .collect(),
            instructions: t.instructions.pick(lang),
            combo: t.combo,
        })
        .collect()
}

// ----------------------------------------------------------- Bloc et aperçu

fn check_instructions(text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("Instructions vides".into());
    }
    if text.chars().count() > MAX_INSTRUCTIONS {
        return Err(format!(
            "Instructions trop longues (maximum {MAX_INSTRUCTIONS} caractères)"
        ));
    }
    if text.contains("psas:type:") {
        return Err("Instructions invalides : marqueur réservé".into());
    }
    Ok(())
}

/// Aperçu (rien n'est écrit).
pub fn preview(
    project: &Path,
    instructions: &str,
    files: &[String],
) -> Result<Vec<FileDiff>, String> {
    check_instructions(instructions)?;
    crate::rules::preview_with(project, START, END, instructions, files)
}

/// Écrit le bloc dans les fichiers choisis ; renvoie ceux qui ont changé.
pub fn apply(project: &Path, instructions: &str, files: &[String]) -> Result<Vec<String>, String> {
    check_instructions(instructions)?;
    crate::rules::sync_with(project, START, END, instructions, files)
}

/// Retire le bloc de tous les fichiers qui le contiennent.
pub fn clear(project: &Path) -> Result<Vec<String>, String> {
    let with: Vec<String> = files_with_block(project);
    let done = crate::rules::sync_with(project, START, END, "", &with)?;
    // Un fichier créé par l'application et vidé par le retrait n'a plus de raison d'exister.
    for f in &done {
        let path = project.join(f);
        if std::fs::read_to_string(&path).is_ok_and(|t| t.trim().is_empty()) {
            let _ = std::fs::remove_file(path);
        }
    }
    Ok(done)
}

/// Fichiers cibles qui contiennent déjà un bloc de type.
pub fn files_with_block(project: &Path) -> Vec<String> {
    TARGETS
        .iter()
        .filter(|f| std::fs::read_to_string(project.join(f)).is_ok_and(|t| t.contains(START)))
        .map(|f| (*f).to_string())
        .collect()
}

// ----------------------------------------------------------------- Mémoire

pub fn init(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS project_types (
            project_id INTEGER PRIMARY KEY,
            type_id TEXT NOT NULL,
            applied_at INTEGER NOT NULL
        )",
        [],
    )
    .map(|_| ())
    .map_err(|e| format!("Base de données : {e}"))
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Applied {
    pub type_id: String,
    pub applied_at: i64,
    /// Fichiers qui contiennent le bloc en ce moment.
    pub files: Vec<String>,
}

pub fn remember(conn: &Connection, project_id: i64, type_id: &str, now: i64) -> Result<(), String> {
    conn.execute(
        "INSERT INTO project_types (project_id, type_id, applied_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(project_id) DO UPDATE SET type_id = excluded.type_id,
           applied_at = excluded.applied_at",
        params![project_id, type_id, now],
    )
    .map(|_| ())
    .map_err(|e| format!("Base de données : {e}"))
}

pub fn forget(conn: &Connection, project_id: i64) -> Result<(), String> {
    conn.execute(
        "DELETE FROM project_types WHERE project_id = ?1",
        params![project_id],
    )
    .map(|_| ())
    .map_err(|e| format!("Base de données : {e}"))
}

pub fn recall(conn: &Connection, project_id: i64) -> Result<Option<(String, i64)>, String> {
    conn.query_row(
        "SELECT type_id, applied_at FROM project_types WHERE project_id = ?1",
        params![project_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map_err(|e| format!("Base de données : {e}"))
}

// --------------------------------------------------------------- Commandes

fn project_dir(app: &tauri::AppHandle, project_id: i64) -> Result<PathBuf, String> {
    let db = app.state::<Db>();
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    crate::projects::list(&conn)?
        .into_iter()
        .find(|p| p.id == project_id)
        .map(|p| PathBuf::from(p.path))
        .ok_or_else(|| "Projet introuvable".to_string())
}

fn check_type(type_id: &str) -> Result<(), String> {
    if builtin("en").iter().any(|t| t.id == type_id) {
        Ok(())
    } else {
        Err(format!("Type de projet inconnu : {type_id}"))
    }
}

#[tauri::command]
pub async fn project_types_list(lang: String) -> Result<Vec<ProjectTypeInfo>, String> {
    Ok(builtin(&lang))
}

#[tauri::command]
pub async fn project_type_get(
    app: tauri::AppHandle,
    project_id: i64,
) -> Result<Option<Applied>, String> {
    crate::blocking(move || {
        let dir = project_dir(&app, project_id)?;
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        Ok(
            recall(&conn, project_id)?.map(|(type_id, applied_at)| Applied {
                type_id,
                applied_at,
                files: files_with_block(&dir),
            }),
        )
    })
    .await
}

#[tauri::command]
pub async fn project_type_preview(
    app: tauri::AppHandle,
    project_id: i64,
    type_id: String,
    instructions: String,
    files: Vec<String>,
) -> Result<Vec<FileDiff>, String> {
    crate::blocking(move || {
        check_type(&type_id)?;
        preview(&project_dir(&app, project_id)?, &instructions, &files)
    })
    .await
}

#[tauri::command]
pub async fn project_type_apply(
    app: tauri::AppHandle,
    project_id: i64,
    type_id: String,
    instructions: String,
    files: Vec<String>,
) -> Result<Vec<String>, String> {
    crate::blocking(move || {
        check_type(&type_id)?;
        let dir = project_dir(&app, project_id)?;
        let done = apply(&dir, &instructions, &files)?;
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        remember(&conn, project_id, &type_id, crate::skills_lib::now_secs())?;
        Ok(done)
    })
    .await
}

#[tauri::command]
pub async fn project_type_clear(
    app: tauri::AppHandle,
    project_id: i64,
) -> Result<Vec<String>, String> {
    crate::blocking(move || {
        let dir = project_dir(&app, project_id)?;
        let done = clear(&dir)?;
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        forget(&conn, project_id)?;
        Ok(done)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("psas-ptype-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn modeles_integres_complets_et_courts() {
        for lang in ["fr", "en"] {
            let v = builtin(lang);
            let ids: Vec<_> = v.iter().map(|t| t.id.as_str()).collect();
            for want in [
                "web-3d-game",
                "web-app",
                "rust-cli",
                "python-lib",
                "spec-kit",
                "bmad",
            ] {
                assert!(ids.contains(&want), "{want}");
            }
            for t in &v {
                assert!(!t.name.is_empty() && !t.description.is_empty());
                assert!(!t.skills.is_empty() && !t.profiles.is_empty());
                assert!(t.instructions.chars().count() < 700, "{} trop long", t.id);
                assert!(!t.instructions.contains("psas:"));
                for p in &t.profiles {
                    assert!(
                        ["orchestrator", "dev", "reviewer", "tester"].contains(&p.role.as_str())
                    );
                    assert!(["light", "standard", "heavy"].contains(&p.tier.as_str()));
                }
            }
        }
        assert_ne!(builtin("fr")[0].instructions, builtin("en")[0].instructions);
    }

    #[test]
    fn bloc_cree_puis_remplace_sans_toucher_au_reste() {
        let dir = tmp("block");
        let user = "# Mon projet\n\nRègle perso : ne touche pas à ce texte.\n";
        std::fs::write(dir.join("CLAUDE.md"), user).unwrap();
        let t = &builtin("fr")[0];
        let files = vec!["AGENTS.md".to_string(), "CLAUDE.md".to_string()];
        let p = preview(&dir, &t.instructions, &files).unwrap();
        assert!(p[0].created && p[0].changed, "AGENTS.md serait créé");
        assert!(!p[1].created && p[1].changed);
        assert!(p[1].added.iter().any(|l| l == START));
        // L'aperçu n'écrit rien.
        assert!(!dir.join("AGENTS.md").exists());
        assert_eq!(
            std::fs::read_to_string(dir.join("CLAUDE.md")).unwrap(),
            user
        );

        let done = apply(&dir, &t.instructions, &files).unwrap();
        assert_eq!(done.len(), 2);
        let c = std::fs::read_to_string(dir.join("CLAUDE.md")).unwrap();
        assert!(c.starts_with(user), "contenu utilisateur intact");
        assert!(c.contains(START) && c.contains(END) && c.contains("jeu 3D web"));
        assert_eq!(files_with_block(&dir), files);

        // Changer de type remplace le bloc, une seule fois, hors-bloc intact.
        let t2 = &builtin("fr")[2];
        apply(&dir, &t2.instructions, &files).unwrap();
        let c2 = std::fs::read_to_string(dir.join("CLAUDE.md")).unwrap();
        assert!(c2.starts_with(user) && c2.contains("CLI en Rust") && !c2.contains("jeu 3D"));
        assert_eq!(c2.matches(START).count(), 1);
        // Idempotent.
        assert!(apply(&dir, &t2.instructions, &files).unwrap().is_empty());

        // Retrait : le texte de l'utilisateur est rendu tel quel.
        clear(&dir).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("CLAUDE.md")).unwrap(),
            user
        );
        assert!(files_with_block(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn coexiste_avec_le_bloc_de_regles_et_refuse_le_dangereux() {
        let dir = tmp("coexist");
        let files = vec!["AGENTS.md".to_string()];
        crate::rules::sync(&dir, "- règle", &files).unwrap();
        apply(&dir, "texte du type", &files).unwrap();
        let t = std::fs::read_to_string(dir.join("AGENTS.md")).unwrap();
        assert!(t.contains(crate::rules::START) && t.contains(START));
        clear(&dir).unwrap();
        let t = std::fs::read_to_string(dir.join("AGENTS.md")).unwrap();
        assert!(t.contains("- règle") && !t.contains(START));
        // Entrées refusées.
        assert!(apply(&dir, "  ", &files).is_err());
        assert!(apply(&dir, &format!("a {START} b"), &files).is_err());
        assert!(apply(&dir, "x", &["../evil.md".to_string()]).is_err());
        assert!(apply(&dir, &"x".repeat(MAX_INSTRUCTIONS + 1), &files).is_err());
        // Bloc incomplet : refus, fichier inchangé.
        std::fs::write(dir.join("GEMINI.md"), format!("a\n{START}\nb")).unwrap();
        assert!(apply(&dir, "x", &["GEMINI.md".to_string()]).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.join("GEMINI.md")).unwrap(),
            format!("a\n{START}\nb")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn type_memorise_par_projet() {
        let conn = Connection::open_in_memory().unwrap();
        init(&conn).unwrap();
        assert_eq!(recall(&conn, 1).unwrap(), None);
        remember(&conn, 1, "bmad", 10).unwrap();
        remember(&conn, 2, "web-app", 11).unwrap();
        remember(&conn, 1, "rust-cli", 12).unwrap();
        assert_eq!(recall(&conn, 1).unwrap(), Some(("rust-cli".into(), 12)));
        assert_eq!(recall(&conn, 2).unwrap(), Some(("web-app".into(), 11)));
        forget(&conn, 1).unwrap();
        assert_eq!(recall(&conn, 1).unwrap(), None);
        assert!(check_type("inconnu").is_err());
        assert!(check_type("bmad").is_ok());
        assert!(default_visual_quality("web-app"));
        assert!(!default_visual_quality("rust-cli"));
        assert!(!default_visual_quality("inconnu"));
    }
}
