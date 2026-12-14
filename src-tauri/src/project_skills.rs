//! Skills d'un projet : vue consolidée (ce qui agit déjà, bibliothèque) et mode
//! « par profils » (la skill est copiée dans le worktree des seuls agents dont
//! le profil est coché, au lancement).

use crate::projects::Db;
use crate::skills::Skill;
use crate::skills_lib::{self, InstalledSkill};
use crate::{agents, skill_try};
use rusqlite::{Connection, params};
use serde::Serialize;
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

/// Skills (owner, repo, skill) à copier dans le worktree d'un agent de ce profil.
pub fn select_for_profile(rows: &[Row], profile_id: Option<i64>) -> Vec<SkillId> {
    let Some(pid) = profile_id else {
        return Vec::new();
    };
    rows.iter()
        .filter(|r| r.profiles.contains(&pid))
        .map(|r| (r.owner.clone(), r.repo.clone(), r.skill.clone()))
        .collect()
}

// -------------------------------------------------------------------- Vue

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActiveSkill {
    pub name: String,
    pub description: String,
    /// `global`, `repo` ou `profiles`.
    pub source: String,
    /// Noms des profils (source `profiles`).
    pub profiles: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LibSkill {
    pub owner: String,
    pub repo: String,
    pub skill: String,
    pub name: String,
    pub description: String,
    /// `off`, `project` ou `profiles`.
    pub mode: String,
    pub profiles: Vec<i64>,
    /// Agents du projet dont le worktree contient la skill.
    pub agents: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProfileRef {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub active: Vec<ActiveSkill>,
    pub library: Vec<LibSkill>,
    pub profiles: Vec<ProfileRef>,
}

fn key(o: &str, r: &str, s: &str) -> String {
    format!("{o}/{r}/{s}")
}

/// Vue consolidée : `visible` = skills lues par les CLI (globales + dépôt),
/// `installed` = bibliothèque (activation pour CE projet dans `active_projects`),
/// `counts` = agents porteurs, par `owner/repo/skill`.
pub fn consolidate(
    project_id: i64,
    visible: &[Skill],
    installed: &[InstalledSkill],
    rows: &[Row],
    profiles: &[(i64, String)],
    counts: &BTreeMap<String, usize>,
) -> View {
    let mut active: Vec<ActiveSkill> = visible
        .iter()
        .map(|s| ActiveSkill {
            name: s.name.clone(),
            description: s.description.clone(),
            source: if s.source == "global" {
                "global"
            } else {
                "repo"
            }
            .to_string(),
            profiles: Vec::new(),
        })
        .collect();
    let mut library = Vec::new();
    for s in installed {
        let k = key(&s.owner, &s.repo, &s.skill);
        let row = rows
            .iter()
            .find(|r| r.owner == s.owner && r.repo == s.repo && r.skill == s.skill);
        let ids: Vec<i64> = row
            .map(|r| {
                profiles
                    .iter()
                    .map(|(id, _)| *id)
                    .filter(|id| r.profiles.contains(id))
                    .collect()
            })
            .unwrap_or_default();
        let mode = if s.active_projects.contains(&project_id) {
            "project"
        } else if !ids.is_empty() {
            "profiles"
        } else {
            "off"
        };
        if mode == "profiles" {
            active.push(ActiveSkill {
                name: s.name.clone(),
                description: s.description.clone(),
                source: "profiles".into(),
                profiles: profiles
                    .iter()
                    .filter(|(id, _)| ids.contains(id))
                    .map(|(_, n)| n.clone())
                    .collect(),
            });
        }
        library.push(LibSkill {
            owner: s.owner.clone(),
            repo: s.repo.clone(),
            skill: s.skill.clone(),
            name: s.name.clone(),
            description: s.description.clone(),
            mode: mode.into(),
            profiles: if mode == "profiles" { ids } else { Vec::new() },
            agents: counts.get(&k).copied().unwrap_or(0),
        });
    }
    View {
        active,
        library,
        profiles: profiles
            .iter()
            .map(|(id, name)| ProfileRef {
                id: *id,
                name: name.clone(),
            })
            .collect(),
    }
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
        let (path, rows, profiles, worktrees) = {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            (
                project_path(&conn, project_id)?,
                rows_of(&conn, project_id)?,
                crate::profiles::list(&conn)?
                    .into_iter()
                    .map(|p| (p.id, p.name))
                    .collect::<Vec<_>>(),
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
            project_id, &visible, &installed, &rows, &profiles, &counts,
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
    mode: String,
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
        match mode.as_str() {
            "off" | "profiles" => {
                if mode == "profiles" {
                    if profiles.is_empty() {
                        return Err("Aucun profil choisi".into());
                    }
                    let src = skills_lib::skill_dir(&lib, &owner, &repo, &skill);
                    let audit = crate::audit::audit_skill_dir(&src, &skill, "library");
                    if audit.risk == crate::audit::Risk::High && !confirm_high {
                        return Err("HIGH_RISK".into());
                    }
                }
                if was_active {
                    skills_lib::deactivate(&base, &owner, &repo, &skill)?;
                    let _ = skills_lib::sync_pointer(&base, false);
                }
                let conn = db.0.lock().map_err(|e| e.to_string())?;
                if mode == "off" {
                    delete_row(&conn, project_id, &owner, &repo, &skill)
                } else {
                    save_row(
                        &conn,
                        project_id,
                        &Row {
                            owner,
                            repo,
                            skill,
                            profiles,
                        },
                    )
                }
            }
            "project" => {
                skills_lib::activate_checked(
                    &lib,
                    &base,
                    skills_lib::now_secs(),
                    &owner,
                    &repo,
                    &skill,
                    confirm_high,
                )?;
                let _ = skills_lib::sync_pointer(&base, true);
                let conn = db.0.lock().map_err(|e| e.to_string())?;
                delete_row(&conn, project_id, &owner, &repo, &skill)
            }
            _ => Err("Mode invalide".into()),
        }
    })
    .await
}

/// Au lancement d'un agent : copie dans son worktree les skills réservées à son
/// profil. Une seule fois (déjà présente : rien) ; un échec est journalisé et ne
/// bloque jamais le lancement.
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
        Ok((
            PathBuf::from(agent.worktree_path),
            select_for_profile(&rows, agent.profile_id),
        ))
    })();
    let (wt, skills) = match picked {
        Ok(p) => p,
        Err(e) => {
            crate::applog::warn(format!("Skills par profil : lecture impossible : {e}"));
            return;
        }
    };
    let lib = skills_lib::library_root(root);
    for (o, r, s) in skills {
        if skills_lib::is_active(&wt, &o, &r, &s) {
            continue;
        }
        if let Err(e) = skill_try::attach_with(&lib, &wt, skills_lib::now_secs(), &o, &r, &s, true)
        {
            crate::applog::warn(format!("Skills par profil : copie de {s} impossible : {e}"));
        }
    }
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
            select_for_profile(&rows, p)
                .into_iter()
                .map(|t| t.2)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(Some(1)), ["a"]);
        assert_eq!(names(Some(2)), ["a", "b"]);
        assert!(names(Some(3)).is_empty());
        assert!(names(None).is_empty());
    }

    #[test]
    fn consolidation_modes_sources_et_compteurs() {
        let visible = [vis("g", "global"), vis("p", "project")];
        let installed = [inst("a", &[7]), inst("b", &[]), inst("c", &[])];
        // `b` : profil 1 existant et profil 9 disparu ; `c` : seul un profil disparu.
        let rows = [row("b", &[1, 9]), row("c", &[9])];
        let profiles = [(1, "Dev".to_string()), (2, "Testeur".to_string())];
        let counts = BTreeMap::from([("o/r/b".to_string(), 2usize)]);
        let v = consolidate(7, &visible, &installed, &rows, &profiles, &counts);
        let src: Vec<_> = v
            .active
            .iter()
            .map(|a| (a.name.as_str(), a.source.as_str()))
            .collect();
        assert_eq!(src, [("g", "global"), ("p", "repo"), ("b", "profiles")]);
        assert_eq!(v.active[2].profiles, ["Dev"]);
        let modes: Vec<_> = v.library.iter().map(|l| l.mode.as_str()).collect();
        assert_eq!(modes, ["project", "profiles", "off"]);
        assert_eq!(v.library[1].profiles, [1]);
        assert_eq!(v.library[1].agents, 2);
        assert_eq!(v.library[0].agents, 0);
        assert_eq!(v.profiles.len(), 2);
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
