//! Détection précoce des conflits (M7.1) : pour chaque projet, les fichiers
//! touchés par chaque agent (diff contre la merge-base, suivis et non suivis)
//! sont comparés entre agents (chevauchement) et à la branche de base
//! (divergence). Pour les fichiers en commun, `git merge-tree --write-tree`
//! dit si les deux travaux se fusionnent proprement.

use crate::git::{self, MergeCheck};
use crate::projects::Db;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{self, Sender};
use std::time::Duration;
use tauri::{Emitter, Manager};

const PERIOD: Duration = Duration::from_secs(30);
/// Attente après un déclencheur : regroupe les rafales de `sessions-changed`.
const DEBOUNCE: Duration = Duration::from_millis(800);

/// Ce que la détection lit d'un agent.
#[derive(Debug, Clone)]
pub struct AgentRef {
    pub id: i64,
    pub worktree: PathBuf,
    pub base_branch: String,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PairKind {
    /// Les changements se fusionnent proprement.
    Clean,
    /// Vrai conflit de fusion.
    Conflict,
    /// Chevauchement sans verdict (git trop ancien pour `merge-tree`).
    Unknown,
}

/// Deux agents qui touchent un même fichier.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PairReport {
    pub agent_a: i64,
    pub agent_b: i64,
    /// Fichiers touchés par les deux.
    pub files: Vec<String>,
    /// Parmi eux, ceux qui ne fusionnent pas.
    pub conflicting: Vec<String>,
    pub kind: PairKind,
}

/// Fichiers touchés par un agent et aussi modifiés sur la branche de base
/// depuis sa merge-base.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Divergence {
    pub agent_id: i64,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConflictReport {
    pub pairs: Vec<PairReport>,
    pub divergences: Vec<Divergence>,
    /// Faux si `git merge-tree --write-tree` est indisponible : seul le
    /// chevauchement est connu.
    pub merge_tree: bool,
}

pub fn compute(repo: &Path, agents: &[AgentRef]) -> ConflictReport {
    let files: Vec<Vec<String>> = agents
        .iter()
        .map(|a| git::changed_files(&a.worktree, &a.base_branch).unwrap_or_default())
        .collect();
    let mut report = ConflictReport {
        merge_tree: true,
        ..Default::default()
    };
    for (a, mine) in agents.iter().zip(&files) {
        if mine.is_empty() {
            continue;
        }
        let on_base: HashSet<String> = git::base_changed_files(&a.worktree, &a.base_branch)
            .unwrap_or_default()
            .into_iter()
            .collect();
        let both: Vec<String> = mine
            .iter()
            .filter(|f| on_base.contains(*f))
            .cloned()
            .collect();
        if !both.is_empty() {
            report.divergences.push(Divergence {
                agent_id: a.id,
                files: both,
            });
        }
    }
    let mut snaps: HashMap<i64, Option<String>> = HashMap::new();
    for i in 0..agents.len() {
        for j in (i + 1)..agents.len() {
            let set: HashSet<&String> = files[j].iter().collect();
            let common: Vec<String> = files[i]
                .iter()
                .filter(|f| set.contains(f))
                .cloned()
                .collect();
            if common.is_empty() {
                continue;
            }
            let (a, b) = (&agents[i], &agents[j]);
            let mut snap = |x: &AgentRef| {
                snaps
                    .entry(x.id)
                    .or_insert_with(|| git::snapshot_commit(&x.worktree).ok())
                    .clone()
            };
            let check = match (snap(a), snap(b)) {
                (Some(ca), Some(cb)) => git::merge_check(repo, &ca, &cb),
                _ => MergeCheck::Unsupported,
            };
            let (kind, conflicting) = match check {
                MergeCheck::Clean => (PairKind::Clean, Vec::new()),
                MergeCheck::Conflicts(list) => (PairKind::Conflict, list),
                MergeCheck::Unsupported => {
                    report.merge_tree = false;
                    (PairKind::Unknown, Vec::new())
                }
            };
            report.pairs.push(PairReport {
                agent_a: a.id,
                agent_b: b.id,
                files: common,
                conflicting,
                kind,
            });
        }
    }
    report
}

// ---------------------------------------------------------------------------
// État, tâche de fond, commande

#[derive(Default)]
pub struct ConflictsState {
    reports: Mutex<HashMap<i64, ConflictReport>>,
    /// (agent a, agent b, fichier) déjà signalés par une alerte.
    alerted: Mutex<HashSet<(i64, i64, String)>>,
    tx: Mutex<Option<Sender<()>>>,
}

/// Demande un nouveau calcul (appelé à chaque `sessions-changed`).
pub fn trigger(app: &tauri::AppHandle) {
    if let Some(state) = app.try_state::<ConflictsState>()
        && let Ok(tx) = state.tx.lock()
        && let Some(tx) = tx.as_ref()
    {
        let _ = tx.send(());
    }
}

/// Nouveaux fichiers en conflit par paire, d'après les alertes déjà émises.
/// Les couples qui ne sont plus en conflit sont oubliés : une récidive alerte
/// de nouveau.
fn fresh_conflicts(
    alerted: &mut HashSet<(i64, i64, String)>,
    report: &ConflictReport,
) -> Vec<(i64, i64, Vec<String>)> {
    let mut now: HashSet<(i64, i64, String)> = HashSet::new();
    let mut out = Vec::new();
    for p in report.pairs.iter().filter(|p| p.kind == PairKind::Conflict) {
        let mut new_files = Vec::new();
        for f in &p.conflicting {
            let key = (p.agent_a, p.agent_b, f.clone());
            if !alerted.contains(&key) {
                new_files.push(f.clone());
            }
            now.insert(key);
        }
        if !new_files.is_empty() {
            out.push((p.agent_a, p.agent_b, new_files));
        }
    }
    // Un projet ne retire que ses propres couples : on garde ceux des autres.
    let ids: HashSet<i64> = report
        .pairs
        .iter()
        .flat_map(|p| [p.agent_a, p.agent_b])
        .collect();
    alerted.retain(|k| !(ids.contains(&k.0) && ids.contains(&k.1)) || now.contains(k));
    alerted.extend(now);
    out
}

fn refresh_project(app: &tauri::AppHandle, project_id: i64) -> Result<ConflictReport, String> {
    let (path, agents) = {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let path = crate::projects::list(&conn)?
            .into_iter()
            .find(|p| p.id == project_id)
            .ok_or("Projet introuvable")?
            .path;
        let agents: Vec<crate::agents::Agent> = crate::agents::list(&conn, project_id)?
            .into_iter()
            .filter(|a| a.review_of.is_none())
            .collect();
        (path, agents)
    };
    let refs: Vec<AgentRef> = agents
        .iter()
        .filter(|a| Path::new(&a.worktree_path).is_dir())
        .map(|a| AgentRef {
            id: a.id,
            worktree: PathBuf::from(&a.worktree_path),
            base_branch: a.base_branch.clone(),
        })
        .collect();
    let report = compute(Path::new(&path), &refs);
    let state = app.state::<ConflictsState>();
    let changed = {
        let mut reports = state.reports.lock().map_err(|e| e.to_string())?;
        let changed = reports.get(&project_id) != Some(&report);
        reports.insert(project_id, report.clone());
        changed
    };
    if changed {
        let _ = app.emit("conflicts-changed", project_id);
        let fresh = match state.alerted.lock() {
            Ok(mut a) => fresh_conflicts(&mut a, &report),
            Err(_) => Vec::new(),
        };
        for (a, b, files) in fresh {
            let name = |id: i64| {
                agents
                    .iter()
                    .find(|x| x.id == id)
                    .map_or_else(|| format!("#{id}"), |x| x.name.clone())
            };
            crate::alerts::conflict_alert(app, a, &name(a), &name(b), &files);
        }
    }
    Ok(report)
}

fn run_all(app: &tauri::AppHandle) {
    let ids: Vec<i64> = {
        let db = app.state::<Db>();
        let Ok(conn) = db.0.lock() else { return };
        let Ok(list) = crate::projects::list(&conn) else {
            return;
        };
        list.into_iter()
            .filter(|p| {
                crate::agents::list(&conn, p.id)
                    .is_ok_and(|a| a.iter().any(|x| x.review_of.is_none()))
            })
            .map(|p| p.id)
            .collect()
    };
    for id in ids {
        let _ = refresh_project(app, id);
    }
}

/// Tâche de fond : un calcul toutes les 30 s et à chaque `trigger`.
pub fn start(app: tauri::AppHandle) {
    let (tx, rx) = mpsc::channel::<()>();
    if let Ok(mut slot) = app.state::<ConflictsState>().tx.lock() {
        *slot = Some(tx);
    }
    std::thread::spawn(move || {
        loop {
            match rx.recv_timeout(PERIOD) {
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Ok(()) => {
                    std::thread::sleep(DEBOUNCE);
                    while rx.try_recv().is_ok() {}
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            run_all(&app);
        }
    });
}

/// Rapport de conflits d'un projet, recalculé à l'appel.
#[tauri::command]
pub async fn conflicts(app: tauri::AppHandle, project_id: i64) -> Result<ConflictReport, String> {
    crate::blocking(move || refresh_project(&app, project_id)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::test_util::temp_repo;

    fn commit(d: &Path, msg: &str) {
        git::run(d, &["add", "."]).unwrap();
        git::run(
            d,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                msg,
            ],
        )
        .unwrap();
    }

    const BASE: &str = "l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\n";

    /// Dépôt avec `f.txt` et `other.txt`, et `n` worktrees d'agents.
    fn setup(name: &str, n: usize) -> (PathBuf, Vec<AgentRef>) {
        let repo = temp_repo(name);
        std::fs::write(repo.join("f.txt"), BASE).unwrap();
        std::fs::write(repo.join("other.txt"), "o\n").unwrap();
        commit(&repo, "base");
        let base = git::current_branch(&repo).unwrap();
        let agents = (0..n)
            .map(|i| {
                let wt = repo
                    .parent()
                    .unwrap()
                    .join(format!("psas-cf-{name}-{}-{i}", std::process::id()));
                let _ = std::fs::remove_dir_all(&wt);
                git::worktree_add(&repo, &wt, &format!("psas/a{i}"), &base).unwrap();
                AgentRef {
                    id: i as i64 + 1,
                    worktree: wt,
                    base_branch: base.clone(),
                }
            })
            .collect();
        (repo, agents)
    }

    #[test]
    fn chevauchement_propre() {
        let (repo, ag) = setup("clean", 2);
        std::fs::write(ag[0].worktree.join("f.txt"), BASE.replace("l1\n", "un\n")).unwrap();
        std::fs::write(ag[1].worktree.join("f.txt"), BASE.replace("l8\n", "huit\n")).unwrap();
        let r = compute(&repo, &ag);
        assert_eq!(r.pairs.len(), 1);
        let p = &r.pairs[0];
        assert_eq!((p.agent_a, p.agent_b), (1, 2));
        assert_eq!(p.files, vec!["f.txt".to_string()]);
        assert_eq!(p.kind, PairKind::Clean);
        assert!(p.conflicting.is_empty());
        assert!(r.merge_tree);
        assert!(r.divergences.is_empty());
    }

    #[test]
    fn vrai_conflit_et_fichier_non_suivi() {
        let (repo, ag) = setup("conf", 2);
        std::fs::write(ag[0].worktree.join("f.txt"), BASE.replace("l4\n", "A\n")).unwrap();
        std::fs::write(ag[1].worktree.join("f.txt"), BASE.replace("l4\n", "B\n")).unwrap();
        // Même fichier neuf des deux côtés, contenus différents : conflit d'ajout.
        std::fs::write(ag[0].worktree.join("new.txt"), "x\n").unwrap();
        std::fs::write(ag[1].worktree.join("new.txt"), "y\n").unwrap();
        // Le worktree n'est pas modifié par l'instantané.
        let r = compute(&repo, &ag);
        let p = &r.pairs[0];
        assert_eq!(p.kind, PairKind::Conflict);
        assert_eq!(p.files, vec!["f.txt".to_string(), "new.txt".to_string()]);
        assert_eq!(p.conflicting, p.files);
        assert!(
            git::run(&ag[0].worktree, &["status", "--porcelain"])
                .unwrap()
                .contains("new.txt")
        );
        assert!(
            git::run(&ag[0].worktree, &["diff", "--cached", "--name-only"])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn divergence_avec_la_branche_principale() {
        let (repo, ag) = setup("div", 2);
        std::fs::write(ag[0].worktree.join("other.txt"), "agent\n").unwrap();
        std::fs::write(ag[1].worktree.join("f.txt"), BASE.replace("l2\n", "z\n")).unwrap();
        // La branche principale avance sur other.txt après la création des agents.
        std::fs::write(repo.join("other.txt"), "main\n").unwrap();
        commit(&repo, "main avance");
        let r = compute(&repo, &ag);
        assert!(r.pairs.is_empty());
        assert_eq!(
            r.divergences,
            vec![Divergence {
                agent_id: 1,
                files: vec!["other.txt".to_string()]
            }]
        );
    }

    #[test]
    fn une_alerte_par_paire_et_par_fichier() {
        let rep = |files: &[&str]| ConflictReport {
            merge_tree: true,
            pairs: vec![PairReport {
                agent_a: 1,
                agent_b: 2,
                files: files.iter().map(|s| s.to_string()).collect(),
                conflicting: files.iter().map(|s| s.to_string()).collect(),
                kind: PairKind::Conflict,
            }],
            divergences: vec![],
        };
        let mut alerted = HashSet::new();
        assert_eq!(fresh_conflicts(&mut alerted, &rep(&["a"])).len(), 1);
        assert!(fresh_conflicts(&mut alerted, &rep(&["a"])).is_empty());
        let more = fresh_conflicts(&mut alerted, &rep(&["a", "b"]));
        assert_eq!(more, vec![(1, 2, vec!["b".to_string()])]);
        // Résolu puis de retour : nouvelle alerte.
        let none = ConflictReport {
            merge_tree: true,
            pairs: vec![PairReport {
                agent_a: 1,
                agent_b: 2,
                files: vec![],
                conflicting: vec![],
                kind: PairKind::Clean,
            }],
            divergences: vec![],
        };
        assert!(fresh_conflicts(&mut alerted, &none).is_empty());
        assert_eq!(fresh_conflicts(&mut alerted, &rep(&["a"])).len(), 1);
    }
}
