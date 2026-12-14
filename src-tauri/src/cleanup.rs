//! Ménage après fusion : les worktrees (et branches `psas/...`) des agents
//! terminés dont le travail est dans la branche principale sont supprimés.
//! Jamais un agent en cours, jamais l'orchestrateur, jamais un worktree qui
//! porte encore du travail non commité ni une branche non fusionnée.

use crate::agents::{self, Agent};
use crate::git;
use crate::profiles::{self, Role};
use crate::projects::Db;
use crate::terminal::{Status, Terminals};
use std::collections::HashSet;
use std::path::Path;
use tauri::Manager;

/// Ce que la sélection sait d'un agent (calculé hors de la logique pure).
#[derive(Debug, Clone)]
pub struct Candidate {
    pub id: i64,
    pub branch: String,
    pub base: String,
    pub review_of: Option<i64>,
    pub orchestrator: bool,
    /// Session terminée (jamais lancé ou en cours : faux).
    pub finished: bool,
    /// Worktree sans modification ni fichier non suivi.
    pub clean: bool,
    /// Branche déjà fusionnée dans la branche principale.
    pub merged: bool,
}

/// Agents à nettoyer : terminés, propres, fusionnés, plus les relecteurs
/// terminés des agents nettoyés. Une branche qui sert encore de base à un agent
/// conservé est gardée, avec son agent.
pub fn select(list: &[Candidate]) -> Vec<i64> {
    let ok = |c: &Candidate| !c.orchestrator && c.finished && c.clean && !c.branch.is_empty();
    let mut sel: HashSet<i64> = list
        .iter()
        .filter(|c| ok(c) && c.merged)
        .map(|c| c.id)
        .collect();
    let reviewers: Vec<i64> = list
        .iter()
        .filter(|c| ok(c) && c.review_of.is_some_and(|a| sel.contains(&a)))
        .map(|c| c.id)
        .collect();
    sel.extend(reviewers);
    loop {
        let keep: Vec<i64> = list
            .iter()
            .filter(|c| sel.contains(&c.id))
            .filter(|c| {
                list.iter()
                    .any(|o| !sel.contains(&o.id) && o.id != c.id && o.base == c.branch)
            })
            .map(|c| c.id)
            .collect();
        if keep.is_empty() {
            break;
        }
        for id in keep {
            sel.remove(&id);
        }
    }
    list.iter()
        .filter(|c| sel.contains(&c.id))
        .map(|c| c.id)
        .collect()
}

/// Retire le worktree d'un agent : la jonction `node_modules` (Windows) est
/// d'abord déliée sans la suivre, puis `git worktree remove --force`.
/// Garde-fou avant un `remove_dir_all` de repli : jamais le dépôt du projet, un
/// de ses parents, ni un dossier qui contient un dépôt git principal.
pub fn safe_to_wipe(repo: &Path, dir: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (repo, dir) = (canon(repo), canon(dir));
    dir != repo && !repo.starts_with(&dir) && !dir.join(".git").is_dir()
}

fn remove_worktree(repo: &Path, agent: &Agent) {
    let dir = Path::new(&agent.worktree_path);
    if dir.exists() {
        // `remove_dir` sur une jonction ou un lien retire le lien seul ; sur un
        // vrai dossier non vide il échoue sans rien toucher.
        let _ = std::fs::remove_dir(dir.join("node_modules"));
        if git::worktree_remove(repo, dir, true).is_err() && safe_to_wipe(repo, dir) {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
    let _ = git::run(repo, &["worktree", "prune"]);
    // `-d` : refuse une branche non fusionnée (cas d'un relecteur), sans conséquence.
    if !agent.branch.is_empty() {
        let _ = git::branch_delete_merged(repo, &agent.branch);
    }
}

/// Nettoie le projet ; renvoie les identifiants des agents nettoyés.
pub fn run(app: &tauri::AppHandle, project_id: i64) -> Result<Vec<i64>, String> {
    let db = app.state::<Db>();
    let terminals = app.state::<Terminals>();
    let (list, roles, repo_path) = {
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let list = agents::list(&conn, project_id)?;
        let roles: Vec<(i64, bool)> = list
            .iter()
            .map(|a| {
                let orch = a
                    .profile_id
                    .and_then(|p| profiles::get(&conn, p).ok().flatten())
                    .is_some_and(|p| p.role == Role::Orchestrator);
                (a.id, orch)
            })
            .collect();
        let path = crate::projects::list(&conn)?
            .into_iter()
            .find(|p| p.id == project_id)
            .map(|p| p.path)
            .ok_or("Projet introuvable")?;
        (list, roles, path)
    };
    let repo = Path::new(&repo_path);
    if !git::is_repo(repo) {
        return Ok(Vec::new());
    }
    let merged: HashSet<String> = git::merged_branches(repo)?.into_iter().collect();
    let cands: Vec<Candidate> = list
        .iter()
        .map(|a| {
            let running = terminals
                .session_for_agent(a.id)
                .is_some_and(|s| s.status == Status::Running);
            let finished = !running && a.session_state.as_deref() == Some(crate::resume::EXITED);
            let is_merged = merged.contains(&a.branch);
            let wt = Path::new(&a.worktree_path);
            // Le statut git n'est lu que pour les agents qui pourraient être retirés.
            let worth = finished && (is_merged || a.review_of.is_some()) && wt.is_dir();
            Candidate {
                id: a.id,
                branch: a.branch.clone(),
                base: a.base_branch.clone(),
                review_of: a.review_of,
                orchestrator: roles.iter().any(|(id, o)| *id == a.id && *o),
                finished,
                clean: worth && git::is_pristine(wt).unwrap_or(false),
                merged: is_merged,
            }
        })
        .collect();
    let ids = select(&cands);
    for id in &ids {
        if let Some(a) = list.iter().find(|a| a.id == *id) {
            remove_worktree(repo, a);
        }
    }
    if !ids.is_empty() {
        crate::applog::info(format!(
            "Ménage du projet {project_id} : {} agent(s) retiré(s)",
            ids.len()
        ));
    }
    Ok(ids)
}

/// Ce que « Tout clôturer » sait d'un agent.
#[derive(Debug, Clone)]
pub struct CloseCand {
    pub id: i64,
    pub name: String,
    pub branch: String,
    pub base: String,
    pub orchestrator: bool,
    /// Plus de session en cours.
    pub finished: bool,
    /// Worktree sans modification ni fichier non suivi (ou déjà retiré).
    pub clean: bool,
    /// Branche déjà dans la branche principale.
    pub merged: bool,
    /// La branche porte des commits absents de sa base.
    pub produced: bool,
}

/// Raisons de garder un agent (clés lues par l'interface).
pub const KEEP_RUNNING: &str = "running";
pub const KEEP_DIRTY: &str = "dirty";
pub const KEEP_UNMERGED: &str = "unmerged";
pub const KEEP_BASE: &str = "base";

/// Sépare les agents à retirer de la liste de ceux à garder, avec la raison.
/// Retiré : terminé, propre, et fusionné ou sans rien produit. Jamais
/// l'orchestrateur. Une branche qui sert de base à un agent gardé reste.
pub fn plan_close(list: &[CloseCand]) -> (Vec<i64>, Vec<(i64, &'static str)>) {
    let mut remove: HashSet<i64> = HashSet::new();
    let mut kept: Vec<(i64, &'static str)> = Vec::new();
    for c in list.iter().filter(|c| !c.orchestrator) {
        if !c.finished {
            kept.push((c.id, KEEP_RUNNING));
        } else if !c.clean {
            kept.push((c.id, KEEP_DIRTY));
        } else if c.merged || !c.produced {
            remove.insert(c.id);
        } else {
            kept.push((c.id, KEEP_UNMERGED));
        }
    }
    loop {
        let blocked: Vec<i64> = list
            .iter()
            .filter(|c| remove.contains(&c.id) && !c.branch.is_empty())
            .filter(|c| {
                list.iter()
                    .any(|o| !remove.contains(&o.id) && o.id != c.id && o.base == c.branch)
            })
            .map(|c| c.id)
            .collect();
        if blocked.is_empty() {
            break;
        }
        for id in blocked {
            remove.remove(&id);
            kept.push((id, KEEP_BASE));
        }
    }
    let ids = list
        .iter()
        .filter(|c| remove.contains(&c.id))
        .map(|c| c.id)
        .collect();
    (ids, kept)
}

#[derive(Debug, serde::Serialize)]
pub struct KeptAgent {
    pub name: String,
    pub reason: String,
}

#[derive(Debug, serde::Serialize)]
pub struct CloseReport {
    pub closed: usize,
    pub removed: usize,
    pub kept: Vec<KeptAgent>,
}

/// « Tout clôturer » : arrête les sessions, nettoie les worktrees fusionnés puis
/// retire de la liste les agents terminés sans travail à perdre.
#[tauri::command]
pub async fn close_request(app: tauri::AppHandle, project_id: i64) -> Result<CloseReport, String> {
    crate::blocking(move || {
        let closed = crate::chat::close_workers(&app, project_id)?;
        let _ = run(&app, project_id);
        let db = app.state::<Db>();
        let terminals = app.state::<Terminals>();
        let (list, orch, repo_path) = {
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            let list = agents::list(&conn, project_id)?;
            let orch: Vec<bool> = list
                .iter()
                .map(|a| {
                    a.profile_id
                        .and_then(|p| profiles::get(&conn, p).ok().flatten())
                        .is_some_and(|p| p.role == Role::Orchestrator)
                })
                .collect();
            let path = crate::projects::list(&conn)?
                .into_iter()
                .find(|p| p.id == project_id)
                .map(|p| p.path)
                .ok_or("Projet introuvable")?;
            (list, orch, path)
        };
        let repo = Path::new(&repo_path);
        let is_repo = git::is_repo(repo);
        let merged: HashSet<String> = if is_repo {
            git::merged_branches(repo)?.into_iter().collect()
        } else {
            HashSet::new()
        };
        let cands: Vec<CloseCand> = list
            .iter()
            .zip(&orch)
            .map(|(a, &o)| {
                let running = terminals
                    .session_for_agent(a.id)
                    .is_some_and(|s| s.status == Status::Running);
                let wt = Path::new(&a.worktree_path);
                let produced = if a.branch.is_empty() || !is_repo {
                    false
                } else {
                    let range = format!("{}..{}", a.base_branch, a.branch);
                    git::run(repo, &["rev-list", "--count", &range])
                        .ok()
                        .and_then(|s| s.parse::<u64>().ok())
                        .is_none_or(|n| n > 0)
                };
                CloseCand {
                    id: a.id,
                    name: a.name.clone(),
                    branch: a.branch.clone(),
                    base: a.base_branch.clone(),
                    orchestrator: o,
                    finished: !running && a.session_state.is_some(),
                    clean: !wt.is_dir() || git::is_pristine(wt).unwrap_or(false),
                    merged: merged.contains(&a.branch),
                    produced,
                }
            })
            .collect();
        let (ids, kept) = plan_close(&cands);
        let mut removed = 0;
        let mut kept_out: Vec<KeptAgent> = kept
            .iter()
            .filter_map(|(id, reason)| {
                cands.iter().find(|c| c.id == *id).map(|c| KeptAgent {
                    name: c.name.clone(),
                    reason: (*reason).to_string(),
                })
            })
            .collect();
        for id in ids {
            terminals.close_agent(id, &app);
            app.state::<crate::mcp::McpState>().revoke_agent(id);
            app.state::<crate::otel::OtelState>().forget_agent(id);
            match agents::remove(&db.0, id, false) {
                Ok(()) => removed += 1,
                Err(_) => {
                    if let Some(c) = cands.iter().find(|c| c.id == id) {
                        kept_out.push(KeptAgent {
                            name: c.name.clone(),
                            reason: KEEP_DIRTY.into(),
                        });
                    }
                }
            }
        }
        crate::chat::notify(&app, project_id);
        Ok(CloseReport {
            closed,
            removed,
            kept: kept_out,
        })
    })
    .await
}

/// Ménage d'un projet en tâche de fond (git est lent : jamais sur le thread appelant).
pub fn run_in_background(app: &tauri::AppHandle, project_id: i64) {
    let app = app.clone();
    std::thread::spawn(move || {
        let _ = run(&app, project_id);
    });
}

/// Ménage de tous les projets en tâche de fond, un après l'autre (démarrage de l'app).
pub fn run_all_in_background(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let ids: Vec<i64> = {
            let db = app.state::<Db>();
            let Ok(conn) = db.0.lock() else { return };
            crate::projects::list(&conn)
                .map(|l| l.into_iter().map(|p| p.id).collect())
                .unwrap_or_default()
        };
        for id in ids {
            let _ = run(&app, id);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cc(id: i64, branch: &str) -> CloseCand {
        CloseCand {
            id,
            name: format!("a{id}"),
            branch: branch.into(),
            base: "main".into(),
            orchestrator: false,
            finished: true,
            clean: true,
            merged: false,
            produced: true,
        }
    }

    #[test]
    fn la_cloture_garde_le_travail_a_perdre_et_dit_pourquoi() {
        let mut merged = cc(1, "psas/m");
        merged.merged = true;
        let mut idle = cc(2, "psas/r");
        idle.produced = false;
        let unmerged = cc(3, "psas/u");
        let mut dirty = cc(4, "psas/d");
        dirty.merged = true;
        dirty.clean = false;
        let mut running = cc(5, "psas/e");
        running.finished = false;
        let mut orch = cc(6, "");
        orch.orchestrator = true;
        let (rm, kept) = plan_close(&[merged, idle, unmerged, dirty, running, orch]);
        assert_eq!(rm, vec![1, 2]);
        assert_eq!(
            kept,
            vec![(3, KEEP_UNMERGED), (4, KEEP_DIRTY), (5, KEEP_RUNNING)]
        );
    }

    #[test]
    fn la_cloture_garde_la_branche_qui_sert_de_base() {
        let mut parent = cc(1, "psas/amont");
        parent.merged = true;
        let mut child = cc(2, "psas/aval");
        child.base = "psas/amont".into();
        let (rm, kept) = plan_close(&[parent, child]);
        assert!(rm.is_empty());
        assert!(kept.contains(&(1, KEEP_BASE)) && kept.contains(&(2, KEEP_UNMERGED)));
    }

    fn c(id: i64, branch: &str) -> Candidate {
        Candidate {
            id,
            branch: branch.into(),
            base: "main".into(),
            review_of: None,
            orchestrator: false,
            finished: true,
            clean: true,
            merged: true,
        }
    }

    #[test]
    fn ne_touche_ni_le_en_cours_ni_l_orchestrateur_ni_le_non_fusionne() {
        let mut running = c(1, "psas/a");
        running.finished = false;
        let mut orch = c(2, "psas/o");
        orch.orchestrator = true;
        let mut unmerged = c(3, "psas/u");
        unmerged.merged = false;
        let mut dirty = c(4, "psas/d");
        dirty.clean = false;
        let fine = c(5, "psas/f");
        assert_eq!(select(&[running, orch, unmerged, dirty, fine]), vec![5]);
    }

    #[test]
    fn le_relecteur_suit_son_auteur_nettoye() {
        let author = c(1, "psas/dev");
        let mut rev = c(2, "psas/rel");
        rev.review_of = Some(1);
        rev.merged = false;
        assert_eq!(select(&[author.clone(), rev.clone()]), vec![1, 2]);
        // Auteur non fusionné : son relecteur reste.
        let mut open = author;
        open.merged = false;
        assert!(select(&[open, rev]).is_empty());
    }

    #[test]
    fn une_branche_encore_utilisee_comme_base_est_gardee() {
        let parent = c(1, "psas/amont");
        let mut child = c(2, "psas/aval");
        child.base = "psas/amont".into();
        child.merged = false;
        assert!(select(&[parent.clone(), child]).is_empty());
        // Enfant nettoyé aussi : le parent peut partir.
        let mut child = c(2, "psas/aval");
        child.base = "psas/amont".into();
        assert_eq!(select(&[parent, child]), vec![1, 2]);
    }

    #[test]
    fn garde_fou_jamais_le_depot_ni_un_parent() {
        let tmp = std::env::temp_dir().join(format!("psas-wipe-{}", std::process::id()));
        let repo = tmp.join("repo");
        let wt = tmp.join("wt");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(wt.join(".git"), "gitdir: x").unwrap();
        assert!(!safe_to_wipe(&repo, &repo));
        assert!(!safe_to_wipe(&repo, &tmp));
        assert!(safe_to_wipe(&repo, &wt));
        std::fs::create_dir_all(wt.join("sub").join(".git")).unwrap();
        assert!(!safe_to_wipe(&repo, &wt.join("sub")));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
