//! Skills d'un projet : vue consolidée (ce qui agit déjà, bibliothèque) et grille
//! « Tous » + une colonne par profil, cases indépendantes (l'union s'applique) :
//! la skill est posée dans le worktree de chaque agent concerné au lancement,
//! jamais dans le dépôt.

use crate::projects::Db;
use crate::skills::Skill;
use crate::skills_lib::{self, InstalledSkill};
use crate::{agents, skill_try};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tauri::Manager;

pub fn init(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS project_skills (
            project_id INTEGER NOT NULL,
            owner TEXT NOT NULL,
            repo TEXT NOT NULL,
            skill TEXT NOT NULL,
            profiles TEXT NOT NULL DEFAULT '[]',
            PRIMARY KEY (project_id, owner, repo, skill)
        );
        CREATE TABLE IF NOT EXISTS project_skills_all (
            project_id INTEGER NOT NULL,
            owner TEXT NOT NULL,
            repo TEXT NOT NULL,
            skill TEXT NOT NULL,
            PRIMARY KEY (project_id, owner, repo, skill)
        );",
    )
    .map_err(|e| format!("Base de données : {e}"))
}

/// Skill de la bibliothèque réservée à certains profils d'un projet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub owner: String,
    pub repo: String,
    pub skill: String,
    pub profiles: Vec<i64>,
}

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

pub fn rows_of(conn: &Connection, project_id: i64) -> Result<Vec<Row>, String> {
    let mut st = conn
        .prepare(
            "SELECT owner, repo, skill, profiles FROM project_skills
             WHERE project_id = ?1 ORDER BY owner, repo, skill",
        )
        .map_err(db_err)?;
    let rows = st
        .query_map(params![project_id], |r| {
            let json: String = r.get(3)?;
            Ok(Row {
                owner: r.get(0)?,
                repo: r.get(1)?,
                skill: r.get(2)?,
                profiles: serde_json::from_str(&json).unwrap_or_default(),
            })
        })
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?;
    Ok(rows)
}

fn save_row(conn: &Connection, project_id: i64, row: &Row) -> Result<(), String> {
    let json = serde_json::to_string(&row.profiles).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO project_skills (project_id, owner, repo, skill, profiles)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(project_id, owner, repo, skill) DO UPDATE SET profiles = excluded.profiles",
        params![project_id, row.owner, row.repo, row.skill, json],
    )
    .map(|_| ())
    .map_err(db_err)
}

fn delete_row(
    conn: &Connection,
    project_id: i64,
    owner: &str,
    repo: &str,
    skill: &str,
) -> Result<(), String> {
    conn.execute(
        "DELETE FROM project_skills
         WHERE project_id = ?1 AND owner = ?2 AND repo = ?3 AND skill = ?4",
        params![project_id, owner, repo, skill],
    )
    .map(|_| ())
    .map_err(db_err)
}

type SkillId = (String, String, String);

/// Skills livrées à tous les agents du projet (mode « Tout le projet »).
pub fn all_of(conn: &Connection, project_id: i64) -> Result<Vec<SkillId>, String> {
    let mut st = conn
        .prepare(
            "SELECT owner, repo, skill FROM project_skills_all
             WHERE project_id = ?1 ORDER BY owner, repo, skill",
        )
        .map_err(db_err)?;
    st.query_map(params![project_id], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
    })
    .map_err(db_err)?
    .collect::<Result<Vec<_>, _>>()
    .map_err(db_err)
}

fn set_all(
    conn: &Connection,
    project_id: i64,
    owner: &str,
    repo: &str,
    skill: &str,
    on: bool,
) -> Result<(), String> {
    let sql = if on {
        "INSERT OR IGNORE INTO project_skills_all (project_id, owner, repo, skill)
         VALUES (?1, ?2, ?3, ?4)"
    } else {
        "DELETE FROM project_skills_all
         WHERE project_id = ?1 AND owner = ?2 AND repo = ?3 AND skill = ?4"
    };
    conn.execute(sql, params![project_id, owner, repo, skill])
        .map(|_| ())
        .map_err(db_err)
}

/// Skills (owner, repo, skill) à poser dans le worktree d'un agent : tout le
/// projet ∪ celles ciblées sur son profil, sans doublon.
pub fn select_for_profile(all: &[SkillId], rows: &[Row], profile_id: Option<i64>) -> Vec<SkillId> {
    let mut out: Vec<SkillId> = all.to_vec();
    if let Some(pid) = profile_id {
        for r in rows.iter().filter(|r| r.profiles.contains(&pid)) {
            let id = (r.owner.clone(), r.repo.clone(), r.skill.clone());
            if !out.contains(&id) {
                out.push(id);
            }
        }
    }
    out
}

// -------------------------------------------------------------------- Vue

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LibSkill {
    pub owner: String,
    pub repo: String,
    pub skill: String,
    pub name: String,
    pub description: String,
    /// `library` (réglable ici), `global` (dossier perso, toujours chargée par
    /// les CLI) ou `repo` (dans le dépôt du projet, toujours chargée).
    pub source: String,
    /// Dossier de la skill sur le disque.
    pub dir: String,
    /// Skill du dossier perso que l'on peut retirer d'ici.
    pub removable: bool,
    /// Colonne « Tous » : livrée à chaque agent du projet.
    pub all: bool,
    /// Colonnes par profil, indépendantes de « Tous » (l'union s'applique).
    pub profiles: Vec<i64>,
    /// Nombre de profils (rôles) qui reçoivent la skill.
    pub roles: usize,
    /// Profils qui la reçoivent sans pouvoir l'utiliser (contexte minimal ou CLI non prise en charge).
    pub blocked: Vec<i64>,
    /// Correspond au type de projet appliqué.
    pub recommended: bool,
    /// Agents du projet dont le worktree contient la skill.
    pub agents: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProfileRef {
    pub id: i64,
    pub name: String,
    /// Contexte `minimal` ou `bare` : les skills sont coupées.
    pub skills_cut: bool,
    /// La CLI du profil ne reçoit pas les skills de la bibliothèque.
    pub cli_unsupported: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct View {
    /// Une seule liste : skills de la bibliothèque, globales et du dépôt.
    pub library: Vec<LibSkill>,
    pub profiles: Vec<ProfileRef>,
    /// Aucune skill n'est encore réglée pour ce projet.
    pub fresh: bool,
}

/// Skill dont le nom ou le dossier contient l'un des mots du type de projet.
fn matches_type(s: &InstalledSkill, queries: &[String]) -> bool {
    let hay = format!("{} {} {}", s.name, s.skill, s.repo).to_lowercase();
    queries
        .iter()
        .any(|q| !q.trim().is_empty() && hay.contains(&q.to_lowercase()))
}

fn key(o: &str, r: &str, s: &str) -> String {
    format!("{o}/{r}/{s}")
}

/// Vue consolidée : `visible` = skills lues par les CLI (globales + dépôt),
/// `installed` = bibliothèque (activation pour CE projet dans `active_projects`),
/// `counts` = agents porteurs, par `owner/repo/skill`.
#[allow(clippy::too_many_arguments)]
pub fn consolidate(
    project_id: i64,
    visible: &[Skill],
    installed: &[InstalledSkill],
    rows: &[Row],
    all: &[SkillId],
    profiles: &[ProfileRef],
    queries: &[String],
    counts: &BTreeMap<String, usize>,
) -> View {
    let mut library = Vec::new();
    for s in installed {
        // Déjà lue par toute CLI : dossier perso (ou activée globalement) ou dossier du dépôt.
        let seen = visible.iter().find(|v| v.name == s.name);
        let legacy = s.active_projects.contains(&project_id);
        let source = if s.active_global {
            "global"
        } else if legacy {
            "library"
        } else {
            match seen.map(|v| v.source.as_str()) {
                Some("global") => "global",
                Some(_) => "repo",
                None => "library",
            }
        };
        let dir = seen.map_or_else(|| s.dir.clone(), |v| v.dir.clone());
        let k = key(&s.owner, &s.repo, &s.skill);
        let row = rows
            .iter()
            .find(|r| r.owner == s.owner && r.repo == s.repo && r.skill == s.skill);
        let ids: Vec<i64> = row
            .map(|r| {
                profiles
                    .iter()
                    .map(|p| p.id)
                    .filter(|id| r.profiles.contains(id))
                    .collect()
            })
            .unwrap_or_default();
        // Une activation héritée du dossier du projet vaut « Tous ».
        let in_all = source != "library"
            || legacy
            || all
                .iter()
                .any(|(o, r, n)| *o == s.owner && *r == s.repo && *n == s.skill);
        let delivered: Vec<&ProfileRef> = profiles
            .iter()
            .filter(|p| in_all || ids.contains(&p.id))
            .collect();
        library.push(LibSkill {
            owner: s.owner.clone(),
            repo: s.repo.clone(),
            skill: s.skill.clone(),
            name: s.name.clone(),
            description: s.description.clone(),
            source: source.into(),
            dir,
            removable: source == "global",
            all: in_all,
            profiles: ids,
            roles: delivered.len(),
            blocked: delivered
                .iter()
                .filter(|p| p.skills_cut || p.cli_unsupported)
                .map(|p| p.id)
                .collect(),
            recommended: matches_type(s, queries),
            agents: counts.get(&k).copied().unwrap_or(0),
        });
    }
    // Skills lues par les CLI sans passer par la bibliothèque.
    for v in visible {
        if installed.iter().any(|s| s.name == v.name) {
            continue;
        }
        let source = if v.source == "global" {
            "global"
        } else {
            "repo"
        };
        library.push(LibSkill {
            owner: String::new(),
            repo: String::new(),
            skill: String::new(),
            name: v.name.clone(),
            description: v.description.clone(),
            source: source.into(),
            dir: v.dir.clone(),
            removable: source == "global",
            all: true,
            profiles: Vec::new(),
            roles: profiles.len(),
            blocked: profiles
                .iter()
                .filter(|p| p.skills_cut || p.cli_unsupported)
                .map(|p| p.id)
                .collect(),
            recommended: false,
            agents: 0,
        });
    }
    let fresh = !library
        .iter()
        .any(|l| l.source == "library" && (l.all || !l.profiles.is_empty()));
    View {
        library,
        profiles: profiles.to_vec(),
        fresh,
    }
}

/// Enregistre le choix d'une skill : colonne « Tous » et colonnes par profil sont
/// indépendantes ; rien de coché = skill retirée du projet.
pub fn apply_selection(
    conn: &Connection,
    project_id: i64,
    id: &SkillId,
    all: bool,
    profiles: &[i64],
) -> Result<(), String> {
    let (owner, repo, skill) = (&id.0, &id.1, &id.2);
    set_all(conn, project_id, owner, repo, skill, all)?;
    if profiles.is_empty() {
        delete_row(conn, project_id, owner, repo, skill)
    } else {
        save_row(
            conn,
            project_id,
            &Row {
                owner: owner.clone(),
                repo: repo.clone(),
                skill: skill.clone(),
                profiles: profiles.to_vec(),
            },
        )
    }
}

/// Coche ou décoche une colonne (« Tous » si `profile` est `None`) pour plusieurs
/// skills d'un coup, dans une seule transaction.
pub fn apply_column(
    conn: &Connection,
    project_id: i64,
    ids: &[SkillId],
    profile: Option<i64>,
    on: bool,
) -> Result<(), String> {
    let tx = conn.unchecked_transaction().map_err(db_err)?;
    let rows = rows_of(&tx, project_id)?;
    let all = all_of(&tx, project_id)?;
    for id in ids {
        let mut profiles = rows
            .iter()
            .find(|r| (&r.owner, &r.repo, &r.skill) == (&id.0, &id.1, &id.2))
            .map(|r| r.profiles.clone())
            .unwrap_or_default();
        let mut is_all = all.contains(id);
        match profile {
            None => is_all = on,
            Some(p) => {
                profiles.retain(|x| *x != p);
                if on {
                    profiles.push(p);
                }
            }
        }
        apply_selection(&tx, project_id, id, is_all, &profiles)?;
    }
    tx.commit().map_err(db_err)
}

#[derive(Deserialize)]
pub struct ColumnSkill {
    owner: String,
    repo: String,
    skill: String,
}

/// Coche ou décoche toute une colonne de la grille Skills × rôles en une fois.
#[tauri::command]
pub async fn project_skills_set_column(
    app: tauri::AppHandle,
    project_id: i64,
    skills: Vec<ColumnSkill>,
    profile_id: Option<i64>,
    checked: bool,
    confirm_high: bool,
) -> Result<(), String> {
    crate::blocking(move || {
        let lib = skills_lib::library_root(&skills_lib::app_root(&app)?);
        let base = skills_lib::scope_base(&app, "project", Some(project_id))?;
        for s in &skills {
            skills_lib::check_repo(&s.owner, &s.repo)?;
            if !skills_lib::valid_part(&s.skill) {
                return Err("Nom de skill invalide".into());
            }
            if checked {
                let src = skills_lib::skill_dir(&lib, &s.owner, &s.repo, &s.skill);
                if !src.join("SKILL.md").is_file() {
                    return Err("Skill non installée".into());
                }
                let audit = crate::audit::audit_skill_dir(&src, &s.skill, "library");
                if audit.risk == crate::audit::Risk::High && !confirm_high {
                    return Err("HIGH_RISK".into());
                }
            }
        }
        for s in &skills {
            if skills_lib::is_active(&base, &s.owner, &s.repo, &s.skill) {
                skills_lib::deactivate(&base, &s.owner, &s.repo, &s.skill)?;
                let _ = skills_lib::sync_pointer(&base, false);
            }
        }
        let ids: Vec<SkillId> = skills
            .into_iter()
            .map(|s| (s.owner, s.repo, s.skill))
            .collect();
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        apply_column(&conn, project_id, &ids, profile_id, checked)
    })
    .await
}

fn project_path(conn: &Connection, project_id: i64) -> Result<PathBuf, String> {
    crate::projects::list(conn)?
        .into_iter()
        .find(|p| p.id == project_id)
        .map(|p| PathBuf::from(p.path))
        .ok_or_else(|| "Projet introuvable".to_string())
}

#[tauri::command]
pub async fn project_skills_list(app: tauri::AppHandle, project_id: i64) -> Result<View, String> {
    crate::blocking(move || {
        let lib = skills_lib::library_root(&skills_lib::app_root(&app)?);
        let home = skills_lib::home();
        let (path, rows, all, profiles, queries, worktrees) = {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            let mut profiles = Vec::new();
            for p in crate::profiles::list(&conn)? {
                let ctx = crate::lean::get(&conn, p.id)?.context;
                profiles.push(ProfileRef {
                    id: p.id,
                    name: p.name,
                    skills_cut: matches!(
                        ctx,
                        crate::lean::ContextMode::Minimal | crate::lean::ContextMode::Bare
                    ),
                    cli_unsupported: !skill_try::supports_cli(Some(p.cli_id.as_str())),
                });
            }
            let queries = match crate::project_types::recall(&conn, project_id)? {
                Some((type_id, _)) => crate::project_types::builtin("en")
                    .into_iter()
                    .find(|t| t.id == type_id)
                    .map(|t| t.skills.into_iter().map(|s| s.query).collect())
                    .unwrap_or_default(),
                None => Vec::new(),
            };
            (
                project_path(&conn, project_id)?,
                rows_of(&conn, project_id)?,
                all_of(&conn, project_id)?,
                profiles,
                queries,
                agents::list(&conn, project_id)?
                    .into_iter()
                    .map(|a| PathBuf::from(a.worktree_path))
                    .collect::<Vec<_>>(),
            )
        };
        let visible = crate::skills::collect(home.as_deref(), Some(&path));
        let installed = skills_lib::installed(&lib, home.as_deref(), &[(project_id, path.clone())]);
        let mut counts = BTreeMap::new();
        for s in &installed {
            let n = worktrees
                .iter()
                .filter(|w| skills_lib::is_active(w, &s.owner, &s.repo, &s.skill))
                .count();
            counts.insert(key(&s.owner, &s.repo, &s.skill), n);
        }
        Ok(consolidate(
            project_id, &visible, &installed, &rows, &all, &profiles, &queries, &counts,
        ))
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn project_skills_set(
    app: tauri::AppHandle,
    project_id: i64,
    owner: String,
    repo: String,
    skill: String,
    all: bool,
    profiles: Vec<i64>,
    confirm_high: bool,
) -> Result<(), String> {
    crate::blocking(move || {
        skills_lib::check_repo(&owner, &repo)?;
        if !skills_lib::valid_part(&skill) {
            return Err("Nom de skill invalide".into());
        }
        let lib = skills_lib::library_root(&skills_lib::app_root(&app)?);
        let base = skills_lib::scope_base(&app, "project", Some(project_id))?;
        let was_active = skills_lib::is_active(&base, &owner, &repo, &skill);
        let db = app.state::<Db>();
        // Rien n'est écrit dans le dépôt : la skill est livrée à chaque agent
        // concerné, dans son worktree, au lancement.
        if all || !profiles.is_empty() {
            let src = skills_lib::skill_dir(&lib, &owner, &repo, &skill);
            if !src.join("SKILL.md").is_file() {
                return Err("Skill non installée".into());
            }
            let audit = crate::audit::audit_skill_dir(&src, &skill, "library");
            if audit.risk == crate::audit::Risk::High && !confirm_high {
                return Err("HIGH_RISK".into());
            }
        }
        // L'ancienne activation dans le dossier du projet est remplacée par les deux colonnes.
        if was_active {
            skills_lib::deactivate(&base, &owner, &repo, &skill)?;
            let _ = skills_lib::sync_pointer(&base, false);
        }
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        apply_selection(&conn, project_id, &(owner, repo, skill), all, &profiles)
    })
    .await
}

/// Dossier d'une skill du dossier perso (`~/.claude/skills/x` ou `~/.codex/skills/x`) :
/// refuse tout autre chemin.
fn personal_skill_dir(home: &Path, dir: &str) -> Result<PathBuf, String> {
    let p = PathBuf::from(dir);
    let ok = !dir.contains("..")
        && p.file_name().is_some()
        && p.parent().is_some_and(|par| {
            par == home.join(".claude").join("skills") || par == home.join(".codex").join("skills")
        });
    if ok {
        Ok(p)
    } else {
        Err("Ce dossier n'est pas dans votre dossier perso de skills".into())
    }
}

/// Retire une skill de votre dossier perso (elle disparaît pour tous les projets).
#[tauri::command]
pub async fn project_skill_remove_personal(dir: String) -> Result<(), String> {
    crate::blocking(move || {
        let home = skills_lib::home().ok_or("Dossier personnel introuvable")?;
        let p = personal_skill_dir(&home, &dir)?;
        let meta = std::fs::symlink_metadata(&p).map_err(|e| e.to_string())?;
        if meta.file_type().is_symlink() {
            std::fs::remove_dir(&p)
                .or_else(|_| std::fs::remove_file(&p))
                .map_err(|e| e.to_string())
        } else {
            std::fs::remove_dir_all(&p).map_err(|e| e.to_string())
        }
    })
    .await
}

/// Pose dans le worktree `wt` les skills voulues (copie ignorée par git). Déjà
/// présente : rien ; un échec est journalisé et ne bloque jamais le lancement.
pub fn deliver(lib: &Path, wt: &Path, skills: &[SkillId]) {
    for (o, r, s) in skills {
        if skills_lib::is_active(wt, o, r, s) {
            continue;
        }
        if let Err(e) = skill_try::attach_with(lib, wt, skills_lib::now_secs(), o, r, s, true) {
            crate::applog::warn(format!("Skills du projet : copie de {s} impossible : {e}"));
        }
    }
}

/// Au lancement d'un agent : pose dans son worktree les skills du projet entier
/// et celles ciblées sur son profil.
pub fn attach_for_agent(
    app: &tauri::AppHandle,
    root: &Path,
    project_id: i64,
    agent_id: i64,
    cli_id: Option<&str>,
) {
    if !skill_try::supports_cli(cli_id) {
        return;
    }
    let picked = (|| -> Result<(PathBuf, Vec<SkillId>), String> {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let agent = agents::get(&conn, agent_id)?;
        let rows = rows_of(&conn, project_id)?;
        let all = all_of(&conn, project_id)?;
        Ok((
            PathBuf::from(agent.worktree_path),
            select_for_profile(&all, &rows, agent.profile_id),
        ))
    })();
    let (wt, skills) = match picked {
        Ok(p) => p,
        Err(e) => {
            crate::applog::warn(format!("Skills par profil : lecture impossible : {e}"));
            return;
        }
    };
    deliver(&skills_lib::library_root(root), &wt, &skills);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(s: &str, p: &[i64]) -> Row {
        Row {
            owner: "o".into(),
            repo: "r".into(),
            skill: s.into(),
            profiles: p.to_vec(),
        }
    }

    fn inst(s: &str, projects: &[i64]) -> InstalledSkill {
        InstalledSkill {
            owner: "o".into(),
            repo: "r".into(),
            skill: s.into(),
            name: s.into(),
            description: String::new(),
            dir: String::new(),
            source_dir: String::new(),
            installed_at: 0,
            active_global: false,
            active_projects: projects.to_vec(),
            skipped: 0,
        }
    }

    fn vis(name: &str, source: &str) -> Skill {
        Skill {
            name: name.into(),
            description: String::new(),
            source: source.into(),
            dir: String::new(),
        }
    }

    #[test]
    fn selection_par_profil() {
        let rows = [row("a", &[1, 2]), row("b", &[2]), row("c", &[])];
        let names = |p| {
            select_for_profile(&[], &rows, p)
                .into_iter()
                .map(|t| t.2)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(Some(1)), ["a"]);
        assert_eq!(names(Some(2)), ["a", "b"]);
        assert!(names(Some(3)).is_empty());
        assert!(names(None).is_empty());
        // Tout le projet ∪ profil, sans doublon, même sans profil.
        let all = [("o".to_string(), "r".to_string(), "b".to_string())];
        let got: Vec<_> = select_for_profile(&all, &rows, Some(2))
            .into_iter()
            .map(|t| t.2)
            .collect();
        assert_eq!(got, ["b", "a"]);
        assert_eq!(select_for_profile(&all, &rows, None).len(), 1);
    }

    #[test]
    fn mode_projet_en_base_et_livraison_dans_le_worktree() {
        use crate::git::{self, test_util::temp_repo};
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        set_all(&c, 1, "o", "r", "demo", true).unwrap();
        set_all(&c, 1, "o", "r", "demo", true).unwrap();
        assert_eq!(all_of(&c, 1).unwrap().len(), 1);
        assert!(all_of(&c, 2).unwrap().is_empty());

        let repo = temp_repo("psk-deliver");
        let pid = std::process::id();
        let lib = std::env::temp_dir().join(format!("psk-lib-{pid}"));
        let _ = std::fs::remove_dir_all(&lib);
        let dir = skills_lib::skill_dir(&lib, "o", "r", "demo");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), "---\nname: demo\n---\nx").unwrap();
        let wt = std::env::temp_dir().join(format!("psk-wt-{pid}"));
        let _ = std::fs::remove_dir_all(&wt);
        git::worktree_add(&repo, &wt, "psas/psk", "HEAD").unwrap();
        let wanted = select_for_profile(&all_of(&c, 1).unwrap(), &[], None);
        deliver(&lib, &wt, &wanted);
        assert!(wt.join(".claude/skills/demo/SKILL.md").is_file());
        // Ni dans le dépôt de l'utilisateur, ni dans le diff de l'agent.
        assert!(!repo.join(".claude").exists());
        assert_eq!(git::run(&wt, &["status", "--porcelain"]).unwrap(), "");
        // Idempotent.
        deliver(&lib, &wt, &wanted);
        assert!(wt.join(".claude/skills/demo/SKILL.md").is_file());
    }

    #[test]
    fn consolidation_modes_sources_et_compteurs() {
        let visible = [vis("g", "global"), vis("p", "project")];
        let installed = [inst("a", &[7]), inst("b", &[]), inst("c", &[])];
        // `b` : profil 1 existant et profil 9 disparu ; `c` : seul un profil disparu.
        let rows = [row("b", &[1, 9]), row("c", &[9])];
        let profiles = [
            pref(1, "Dev", false, false),
            pref(2, "Testeur", false, false),
        ];
        let counts = BTreeMap::from([("o/r/b".to_string(), 2usize)]);
        let v = consolidate(7, &visible, &installed, &rows, &[], &profiles, &[], &counts);
        let src: Vec<_> = v
            .library
            .iter()
            .map(|l| (l.name.as_str(), l.source.as_str()))
            .collect();
        assert_eq!(
            src,
            [
                ("a", "library"),
                ("b", "library"),
                ("c", "library"),
                ("g", "global"),
                ("p", "repo")
            ]
        );
        let alls: Vec<_> = v.library.iter().map(|l| l.all).collect();
        assert_eq!(alls, [true, false, false, true, true]);
        assert!(v.library[2].profiles.is_empty());
        assert_eq!(v.library[1].profiles, [1]);
        assert_eq!(v.library[1].agents, 2);
        assert_eq!(v.library[0].agents, 0);
        assert_eq!(v.profiles.len(), 2);
        // Globale et dépôt : livrées à tous les rôles ; seule la globale se retire.
        assert_eq!((v.library[3].roles, v.library[3].removable), (2, true));
        assert_eq!((v.library[4].roles, v.library[4].removable), (2, false));
    }

    #[test]
    fn globale_installee_compte_n_sur_n() {
        // `ponytail` : dans la bibliothèque ET dans ~/.claude/skills, jamais cochée ici.
        let mut ponytail = vis("ponytail", "global");
        ponytail.dir = "/home/u/.claude/skills/ponytail".into();
        let installed = [inst("ponytail", &[]), inst("autre", &[])];
        let profiles = [
            pref(1, "Dev", false, false),
            pref(2, "Relecteur", true, false),
            pref(3, "Testeur", false, false),
        ];
        let v = consolidate(
            7,
            &[ponytail],
            &installed,
            &[],
            &[],
            &profiles,
            &[],
            &BTreeMap::new(),
        );
        // Une seule ligne pour ponytail, 3/3, « Tous » coché, dossier perso.
        assert_eq!(v.library.len(), 2);
        let p = &v.library[0];
        assert_eq!((p.source.as_str(), p.all, p.roles), ("global", true, 3));
        assert_eq!(p.dir, "/home/u/.claude/skills/ponytail");
        assert!(p.removable);
        // Le rôle à contexte minimal la reçoit mais ne s'en sert pas.
        assert_eq!(p.blocked, [2]);
        // L'autre reste réglable, à 0/3, et l'écran n'est pas « neuf » à cause de la globale.
        assert_eq!(
            (v.library[1].source.as_str(), v.library[1].roles),
            ("library", 0)
        );
        assert!(v.fresh);
    }

    #[test]
    fn seul_le_dossier_perso_peut_etre_retire() {
        let home = Path::new("/home/u");
        assert!(personal_skill_dir(home, "/home/u/.claude/skills/x").is_ok());
        assert!(personal_skill_dir(home, "/home/u/.codex/skills/x").is_ok());
        assert!(personal_skill_dir(home, "/home/u/.claude/skills").is_err());
        assert!(personal_skill_dir(home, "/home/u/projet/.claude/skills/x").is_err());
        assert!(personal_skill_dir(home, "/home/u/.claude/skills/../x").is_err());
    }

    fn pref(id: i64, name: &str, cut: bool, cli: bool) -> ProfileRef {
        ProfileRef {
            id,
            name: name.into(),
            skills_cut: cut,
            cli_unsupported: cli,
        }
    }

    #[test]
    fn cas_mixtes_tous_et_profils_se_cumulent() {
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        let id = |s: &str| ("o".to_string(), "r".to_string(), s.to_string());
        // « Tous » et un profil en même temps : les deux colonnes sont gardées.
        apply_selection(&c, 1, &id("a"), true, &[2]).unwrap();
        apply_selection(&c, 1, &id("b"), false, &[1, 2]).unwrap();
        apply_selection(&c, 1, &id("c"), true, &[]).unwrap();
        let (all, rows) = (all_of(&c, 1).unwrap(), rows_of(&c, 1).unwrap());
        assert_eq!(all, [id("a"), id("c")]);
        assert_eq!(rows.len(), 2);
        let names = |p| {
            select_for_profile(&all, &rows, p)
                .into_iter()
                .map(|t| t.2)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(Some(1)), ["a", "c", "b"]);
        assert_eq!(names(Some(2)), ["a", "c", "b"]);
        assert_eq!(names(Some(3)), ["a", "c"]);
        // Décocher « Tous » garde les profils ; tout décocher retire la skill.
        apply_selection(&c, 1, &id("a"), false, &[2]).unwrap();
        assert_eq!(all_of(&c, 1).unwrap(), [id("c")]);
        assert_eq!(rows_of(&c, 1).unwrap().len(), 2);
        apply_selection(&c, 1, &id("a"), false, &[]).unwrap();
        assert_eq!(rows_of(&c, 1).unwrap().len(), 1);
        assert!(all_of(&c, 2).unwrap().is_empty());
    }

    #[test]
    fn colonne_cochee_et_decochee_en_bloc() {
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        let id = |s: &str| ("o".to_string(), "r".to_string(), s.to_string());
        apply_selection(&c, 1, &id("a"), false, &[2]).unwrap();
        let ids = [id("a"), id("b")];
        apply_column(&c, 1, &ids, Some(1), true).unwrap();
        let rows = rows_of(&c, 1).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].profiles, [2, 1]);
        assert_eq!(rows[1].profiles, [1]);
        apply_column(&c, 1, &ids, None, true).unwrap();
        assert_eq!(all_of(&c, 1).unwrap().len(), 2);
        apply_column(&c, 1, &ids, Some(1), false).unwrap();
        apply_column(&c, 1, &ids, None, false).unwrap();
        let rows = rows_of(&c, 1).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].profiles, [2]);
        assert!(all_of(&c, 1).unwrap().is_empty());
    }

    #[test]
    fn livree_a_n_roles_et_avertissements() {
        let installed = [inst("a", &[]), inst("b", &[]), inst("react-kit", &[])];
        let profiles = [
            pref(1, "Dev", false, false),
            pref(2, "Relecteur", true, false),
            pref(3, "Testeur", false, true),
        ];
        let rows = [row("a", &[2, 3]), row("b", &[1])];
        let all = [("o".to_string(), "r".to_string(), "a".to_string())];
        let q = ["react".to_string()];
        let v = consolidate(
            7,
            &[],
            &installed,
            &rows,
            &all,
            &profiles,
            &q,
            &BTreeMap::new(),
        );
        // `a` : « Tous » + profils 2 et 3 = les trois rôles ; deux ne peuvent pas l'utiliser.
        assert_eq!((v.library[0].all, v.library[0].roles), (true, 3));
        assert_eq!(v.library[0].blocked, [2, 3]);
        // `b` : seulement Dev.
        assert_eq!((v.library[1].all, v.library[1].roles), (false, 1));
        assert!(v.library[1].blocked.is_empty());
        // Recommandée par le type de projet, non cochée.
        assert!(v.library[2].recommended && !v.library[2].all && v.library[2].roles == 0);
        assert!(!v.library[0].recommended);
        assert!(!v.fresh);
        let vide = consolidate(
            7,
            &[],
            &installed,
            &[],
            &[],
            &profiles,
            &q,
            &BTreeMap::new(),
        );
        assert!(vide.fresh);
    }

    #[test]
    fn lignes_en_base() {
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        save_row(&c, 1, &row("a", &[1])).unwrap();
        save_row(&c, 1, &row("a", &[2, 3])).unwrap();
        save_row(&c, 2, &row("a", &[1])).unwrap();
        assert_eq!(rows_of(&c, 1).unwrap(), [row("a", &[2, 3])]);
        delete_row(&c, 1, "o", "r", "a").unwrap();
        assert!(rows_of(&c, 1).unwrap().is_empty());
        assert_eq!(rows_of(&c, 2).unwrap().len(), 1);
    }
}
