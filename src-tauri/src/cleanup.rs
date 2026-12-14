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
fn remove_worktree(repo: &Path, agent: &Agent) {
    let dir = Path::new(&agent.worktree_path);
    if dir.exists() {
        // `remove_dir` sur une jonction ou un lien retire le lien seul ; sur un
        // vrai dossier non vide il échoue sans rien toucher.
        let _ = std::fs::remove_dir(dir.join("node_modules"));
        if git::worktree_remove(repo, dir, true).is_err() {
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
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
