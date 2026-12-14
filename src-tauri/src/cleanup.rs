//! Ménage après fusion : les worktrees (et branches `psas/...`) des agents
//! terminés dont le travail est dans la branche principale sont supprimés.
//! Jamais un agent en cours, jamais l'orchestrateur, jamais un worktree qui
//! porte encore du travail non commité ni une branche non fusionnée.

use crate::agents::{self, Agent};
use crate::git;
use crate::profiles::{self, Role};
use crate::projects::Db;
use crate::terminal::{Status, Terminals};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use tauri::{Emitter, Manager};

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

/// Retire l'attribut lecture seule de tout l'arbre, sans suivre les liens.
fn clear_readonly_tree(p: &Path) {
    let Ok(md) = std::fs::symlink_metadata(p) else {
        return;
    };
    if md.file_type().is_symlink() {
        return;
    }
    let mut perm = md.permissions();
    if perm.readonly() {
        #[allow(clippy::permissions_set_readonly_false)]
        perm.set_readonly(false);
        let _ = std::fs::set_permissions(p, perm);
    }
    if md.is_dir()
        && let Ok(rd) = std::fs::read_dir(p)
    {
        for e in rd.flatten() {
            clear_readonly_tree(&e.path());
        }
    }
}

/// Arrête les processus dont l'exécutable ou la ligne de commande est sous `dir`
/// (serveurs de dev orphelins qui verrouillent un worktree). Renvoie leur nombre.
#[cfg(windows)]
pub fn kill_processes_in(dir: &Path) -> usize {
    use std::os::windows::process::CommandExt;
    let raw = dir.to_string_lossy();
    let path = raw.trim_start_matches(r"\\?\").replace('\'', "''");
    if path.len() < 8 {
        return 0; // garde-fou : jamais sur une racine
    }
    let script = format!(
        "$p='{path}'; $me=$PID; $n=0; Get-CimInstance Win32_Process | Where-Object {{ $_.ProcessId -ne $me -and (($_.CommandLine -and $_.CommandLine.Contains($p)) -or ($_.ExecutablePath -and $_.ExecutablePath.Contains($p))) }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue; $n++ }}; $n"
    );
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(0x0800_0000)
        .output();
    let n = out
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
        .unwrap_or(0);
    if n > 0 {
        crate::applog::info(format!(
            "Ménage : {n} processus orphelin(s) arrêté(s) dans {path}"
        ));
    }
    n
}

#[cfg(not(windows))]
pub fn kill_processes_in(_dir: &Path) -> usize {
    0
}

/// Suppression robuste d'un dossier de worktree : jamais en dehors du garde-fou
/// `safe_to_wipe`, un lien ou une jonction est délié sans être suivi, les
/// fichiers en lecture seule sont libérés, et sous Windows le chemin canonique
/// (`\\?\`) évite la limite des chemins longs. Chaque échec est journalisé.
pub fn wipe_dir(repo: &Path, dir: &Path) -> Result<(), String> {
    let Ok(md) = std::fs::symlink_metadata(dir) else {
        return Ok(()); // déjà absent
    };
    if md.file_type().is_symlink() {
        let r = std::fs::remove_dir(dir).or_else(|_| std::fs::remove_file(dir));
        return r.map_err(|e| {
            crate::applog::warn(format!("Ménage : lien de worktree non retiré ({e})"));
            e.to_string()
        });
    }
    let canon = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    if !safe_to_wipe(repo, &canon) {
        crate::applog::warn("Ménage : suppression du dossier refusée par le garde-fou");
        return Err("garde-fou".into());
    }
    // Jonction `node_modules` : déliée sans être suivie.
    let _ = std::fs::remove_dir(canon.join("node_modules"));
    if std::fs::remove_dir_all(&canon).is_ok() {
        return Ok(());
    }
    clear_readonly_tree(&canon);
    if std::fs::remove_dir_all(&canon).is_ok() {
        return Ok(());
    }
    // Serveurs de dev laissés par un agent : ils verrouillent le dossier.
    if kill_processes_in(&canon) > 0 {
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    std::fs::remove_dir_all(&canon).map_err(|e| {
        crate::applog::warn(format!("Ménage : dossier de worktree non supprimé ({e})"));
        e.to_string()
    })
}

fn remove_worktree(repo: &Path, agent: &Agent) {
    let dir = Path::new(&agent.worktree_path);
    if dir.exists() {
        // `remove_dir` sur une jonction ou un lien retire le lien seul ; sur un
        // vrai dossier non vide il échoue sans rien toucher.
        let _ = std::fs::remove_dir(dir.join("node_modules"));
        if git::worktree_remove(repo, dir, true).is_err() {
            let _ = wipe_dir(repo, dir);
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
    /// Jamais retiré : l'orchestrateur le plus récent (ou celui qui travaille
    /// dans le dépôt lui-même).
    pub protected: bool,
    /// Le dépôt du projet est un dépôt git utilisable.
    pub repo_ok: bool,
    /// La branche n'existe plus (dépôt valide, branche absente).
    pub branch_gone: bool,
    /// Le dossier du worktree n'existe plus ou n'est plus un worktree git.
    pub wt_gone: bool,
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
pub const KEEP_REPO: &str = "repo";
pub const KEEP_LOCKED: &str = "locked";

/// Sépare les agents à retirer de la liste de ceux à garder, avec la raison.
/// Retiré : terminé, propre, et fusionné ou sans rien produit. Jamais
/// l'orchestrateur. Une branche qui sert de base à un agent gardé reste.
pub fn plan_close(list: &[CloseCand]) -> (Vec<i64>, Vec<(i64, &'static str)>) {
    let mut remove: HashSet<i64> = HashSet::new();
    let mut kept: Vec<(i64, &'static str)> = Vec::new();
    for c in list.iter().filter(|c| !c.protected) {
        if !c.finished {
            kept.push((c.id, KEEP_RUNNING));
        } else if !c.repo_ok {
            kept.push((c.id, KEEP_REPO));
        } else if c.branch_gone && c.wt_gone {
            // Déjà nettoyé : ni branche ni worktree, il ne reste que la fiche.
            remove.insert(c.id);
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

#[derive(Debug, Clone, serde::Serialize)]
pub struct KeptAgent {
    pub id: i64,
    pub name: String,
    pub reason: String,
    /// Fichiers non suivis ou modifiés (3 premiers) pour la raison « dirty ».
    pub detail: Option<String>,
}

/// Chemins de `git status --porcelain` (modifiés et non suivis).
fn status_files(wt: &Path) -> Vec<String> {
    let Ok(out) = git::run(wt, &["status", "--porcelain"]) else {
        return Vec::new();
    };
    out.lines()
        .map(|l| l.trim_start().split_once(' ').map_or(l, |(_, p)| p.trim()))
        .map(str::to_string)
        .collect()
}

/// Les 3 premiers chemins de `git status --porcelain`.
fn dirty_detail(wt: &Path) -> Option<String> {
    let lines = status_files(wt);
    if lines.is_empty() {
        return None;
    }
    let more = lines.len().saturating_sub(3);
    let mut s = lines.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    if more > 0 {
        s.push_str(&format!(" (+{more})"));
    }
    Some(s)
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct CloseReport {
    pub closed: usize,
    pub removed: usize,
    pub kept: Vec<KeptAgent>,
}

/// Dernier rapport de « Tout clôturer » par projet : seule source de vérité,
/// lue par la carte du graphe et mise à jour quand un agent gardé part.
#[derive(Default)]
pub struct CloseReports(Mutex<HashMap<i64, CloseReport>>);

impl CloseReports {
    fn set(&self, project_id: i64, r: CloseReport) {
        if let Ok(mut m) = self.0.lock() {
            m.insert(project_id, r);
        }
    }

    fn get(&self, project_id: i64) -> Option<CloseReport> {
        self.0.lock().ok()?.get(&project_id).cloned()
    }

    fn dismiss(&self, project_id: i64) {
        if let Ok(mut m) = self.0.lock() {
            m.remove(&project_id);
        }
    }

    /// Retire un agent de la liste des gardés ; le rapport disparaît quand il est vide.
    fn drop_agent(&self, project_id: i64, agent_id: i64) {
        if let Ok(mut m) = self.0.lock()
            && let Some(r) = m.get_mut(&project_id)
        {
            r.kept.retain(|k| k.id != agent_id);
            if r.kept.is_empty() {
                m.remove(&project_id);
            }
        }
    }
}

/// La liste des agents d'un projet a changé : toutes les vues se rechargent.
pub fn notify_agents(app: &tauri::AppHandle, project_id: i64) {
    let _ = app.emit("agents-changed", project_id);
}

#[tauri::command]
pub fn last_close_report(
    reports: tauri::State<CloseReports>,
    project_id: i64,
) -> Option<CloseReport> {
    reports.get(project_id)
}

#[tauri::command]
pub fn dismiss_close_report(
    app: tauri::AppHandle,
    reports: tauri::State<CloseReports>,
    project_id: i64,
) {
    reports.dismiss(project_id);
    notify_agents(&app, project_id);
}

/// Ce qui serait perdu en jetant le worktree d'un agent gardé.
#[derive(Debug, serde::Serialize)]
pub struct DiscardPreview {
    /// Fichiers modifiés ou non suivis (20 premiers).
    pub files: Vec<String>,
    pub total: usize,
    /// Commits de la branche absents de sa base (la branche est conservée).
    pub unmerged: u64,
}

#[tauri::command]
pub async fn discard_preview(
    app: tauri::AppHandle,
    agent_id: i64,
) -> Result<DiscardPreview, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let (agent, repo_path) = agent_and_repo(&db, agent_id)?;
        let files = status_files(Path::new(&agent.worktree_path));
        let total = files.len();
        let range = format!("{}..{}", agent.base_branch, agent.branch);
        let unmerged = if agent.branch.is_empty() {
            0
        } else {
            git::run(Path::new(&repo_path), &["rev-list", "--count", &range])
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0)
        };
        Ok(DiscardPreview {
            files: files.into_iter().take(20).collect(),
            total,
            unmerged,
        })
    })
    .await
}

fn agent_and_repo(db: &Db, agent_id: i64) -> Result<(Agent, String), String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    let agent = agents::get(&conn, agent_id)?;
    let path = crate::projects::list(&conn)?
        .into_iter()
        .find(|p| p.id == agent.project_id)
        .map(|p| p.path)
        .ok_or("Projet introuvable")?;
    Ok((agent, path))
}

/// Jette les modifications suivies (`git reset --hard`) puis les fichiers non
/// suivis (`git clean -fd`) : exactement ce que `status_files` liste.
fn discard_changes(wt: &Path) -> Result<(), String> {
    git::run(wt, &["reset", "--hard"])?;
    git::run(wt, &["clean", "-fd"]).map(|_| ())
}

/// « Jeter et retirer » : l'agent gardé est arrêté, ses fichiers modifiés et non
/// suivis supprimés, puis agent et worktree retirés. La branche est
/// conservée (ses commits ne sont pas perdus).
#[tauri::command]
pub async fn discard_and_remove(app: tauri::AppHandle, agent_id: i64) -> Result<(), String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let (agent, _) = agent_and_repo(&db, agent_id)?;
        let is_orch = {
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            agent
                .profile_id
                .and_then(|p| profiles::get(&conn, p).ok().flatten())
                .is_some_and(|p| p.role == Role::Orchestrator)
        };
        if is_orch {
            return Err("Un orchestrateur n'est pas jeté".into());
        }
        app.state::<Terminals>().close_agent(agent_id, &app);
        app.state::<crate::mcp::McpState>().revoke_agent(agent_id);
        app.state::<crate::otel::OtelState>().forget_agent(agent_id);
        let wt = Path::new(&agent.worktree_path);
        if wt.join(".git").exists() {
            discard_changes(wt)?;
        }
        agents::remove(&db.0, agent_id, false)?;
        app.state::<CloseReports>()
            .drop_agent(agent.project_id, agent_id);
        crate::applog::info(format!("Agent {} jeté et retiré", agent.name));
        notify_agents(&app, agent.project_id);
        crate::chat::notify(&app, agent.project_id);
        Ok(())
    })
    .await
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
        // Les sessions tuées se terminent de façon asynchrone : on attend leur fin
        // (5 s au plus) pour qu'un agent en cours soit traité comme un agent fini.
        for _ in 0..50 {
            let busy = list.iter().zip(&orch).any(|(a, &o)| {
                !o && terminals
                    .session_for_agent(a.id)
                    .is_some_and(|s| s.status == Status::Running)
            });
            if !busy {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let repo = Path::new(&repo_path);
        let is_repo = git::is_repo(repo);
        let merged: HashSet<String> = if is_repo {
            git::merged_branches(repo)?.into_iter().collect()
        } else {
            HashSet::new()
        };
        let is_running = |id: i64| {
            terminals
                .session_for_agent(id)
                .is_some_and(|s| s.status == Status::Running)
        };
        // Dossiers résiduels : plus des worktrees git (git les a désenregistrés).
        if is_repo {
            for a in &list {
                let wt = Path::new(&a.worktree_path);
                if !a.worktree_path.is_empty()
                    && wt.is_dir()
                    && !wt.join(".git").exists()
                    && !is_running(a.id)
                {
                    let _ = wipe_dir(repo, wt);
                }
            }
        }
        let latest_orch = list
            .iter()
            .zip(&orch)
            .filter(|&(_, &o)| o)
            .map(|(a, _)| a.id)
            .max();
        // Anciens orchestrateurs : leur session est arrêtée (ils ne sont plus utiles).
        for (a, _) in list.iter().zip(&orch).filter(|&(_, &o)| o) {
            if Some(a.id) != latest_orch && is_running(a.id) {
                terminals.close_agent(a.id, &app);
            }
        }
        let repo_canon = std::fs::canonicalize(repo).unwrap_or_else(|_| repo.to_path_buf());
        let cands: Vec<CloseCand> = list
            .iter()
            .zip(&orch)
            .map(|(a, &o)| {
                let running = is_running(a.id);
                let wt = Path::new(&a.worktree_path);
                let wt_gone = !wt.is_dir() || !wt.join(".git").exists();
                let in_repo = !a.worktree_path.is_empty()
                    && std::fs::canonicalize(wt).is_ok_and(|p| p == repo_canon);
                let branch_gone =
                    is_repo && !a.branch.is_empty() && !git::branch_exists(repo, &a.branch);
                let produced = if a.branch.is_empty() || !is_repo || branch_gone {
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
                    protected: o && (Some(a.id) == latest_orch || in_repo),
                    repo_ok: is_repo,
                    branch_gone,
                    wt_gone,
                    finished: !running,
                    clean: wt_gone || git::is_pristine(wt).unwrap_or(false),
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
                    id: c.id,
                    name: c.name.clone(),
                    reason: (*reason).to_string(),
                    detail: if *reason == KEEP_DIRTY {
                        list.iter()
                            .find(|a| a.id == c.id)
                            .and_then(|a| dirty_detail(Path::new(&a.worktree_path)))
                    } else {
                        None
                    },
                })
            })
            .collect();
        for id in ids {
            terminals.close_agent(id, &app);
            app.state::<crate::mcp::McpState>().revoke_agent(id);
            app.state::<crate::otel::OtelState>().forget_agent(id);
            match agents::remove(&db.0, id, false) {
                Ok(()) => {
                    removed += 1;
                    // Branche fusionnée restante (ex. ancien orchestrateur) : `-d` refuse le reste.
                    if let Some(c) = cands.iter().find(|c| c.id == id)
                        && is_repo
                        && c.merged
                    {
                        let _ = git::branch_delete_merged(repo, &c.branch);
                    }
                }
                Err(e) => {
                    if let Some(c) = cands.iter().find(|c| c.id == id) {
                        crate::applog::warn(format!("Tout clôturer : agent {} non retiré ({e})", c.name));
                        // Plus de branche ni de worktree git : rien à perdre, la fiche part
                        // même si le dossier résiduel reste verrouillé.
                        if c.branch_gone && c.wt_gone && agents::remove_record(&db.0, id).is_ok() {
                            removed += 1;
                        } else {
                            kept_out.push(KeptAgent {
                                id: c.id,
                                name: c.name.clone(),
                                reason: if c.clean { KEEP_LOCKED } else { KEEP_DIRTY }.into(),
                                detail: Some(e),
                            });
                        }
                    }
                }
            }
        }
        // Les orchestrateurs restants (le plus récent, ou un ancien gardé) ne sont plus « interrompus ».
        if let Ok(conn) = db.0.lock() {
            for (a, _) in list.iter().zip(&orch).filter(|&(_, &o)| o) {
                if is_running(a.id) {
                    continue;
                }
                let _ = conn.execute(
                    "UPDATE agents SET session_state = ?1 WHERE id = ?2 AND session_state = ?3",
                    rusqlite::params![
                        crate::resume::EXITED,
                        a.id,
                        crate::resume::INTERRUPTED
                    ],
                );
            }
        }
        let mut reasons: std::collections::BTreeMap<&str, usize> = Default::default();
        for k in &kept_out {
            *reasons.entry(k.reason.as_str()).or_default() += 1;
        }
        crate::applog::info(format!(
            "Tout clôturer, projet {project_id} : {closed} session(s) arrêtée(s), {removed} agent(s) retiré(s), {} gardé(s) {reasons:?}",
            kept_out.len()
        ));
        let report = CloseReport {
            closed,
            removed,
            kept: kept_out,
        };
        let reports = app.state::<CloseReports>();
        if report.kept.is_empty() {
            reports.dismiss(project_id);
        } else {
            reports.set(project_id, report.clone());
        }
        notify_agents(&app, project_id);
        crate::chat::notify(&app, project_id);
        Ok(report)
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
            protected: false,
            repo_ok: true,
            branch_gone: false,
            wt_gone: false,
            finished: true,
            clean: true,
            merged: false,
            produced: true,
        }
    }

    #[test]
    fn le_detail_liste_les_fichiers_non_suivis() {
        let d = std::env::temp_dir().join(format!("psas-detail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("captures-ecrans")).unwrap();
        std::fs::write(d.join("captures-ecrans").join("a.png"), "x").unwrap();
        std::fs::write(d.join("b.txt"), "x").unwrap();
        git::run(&d, &["init", "-q"]).unwrap();
        let det = dirty_detail(&d).unwrap();
        assert!(
            det.contains("captures-ecrans/") && det.contains("b.txt"),
            "{det}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn jeter_supprime_les_fichiers_modifies_et_non_suivis() {
        let d = std::env::temp_dir().join(format!("psas-clean-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("captures")).unwrap();
        git::run(&d, &["init", "-q"]).unwrap();
        std::fs::write(d.join("suivi.txt"), "x").unwrap();
        git::run(&d, &["add", "suivi.txt"]).unwrap();
        git::run(
            &d,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "-m",
                "init",
            ],
        )
        .unwrap();
        std::fs::write(d.join("suivi.txt"), "modifié").unwrap();
        std::fs::write(d.join("captures").join("a.png"), "x").unwrap();
        std::fs::write(d.join("b.txt"), "x").unwrap();
        assert_eq!(status_files(&d).len(), 3);
        discard_changes(&d).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("suivi.txt")).unwrap(), "x");
        assert!(!d.join("captures").exists() && !d.join("b.txt").exists());
        assert!(status_files(&d).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn le_rapport_perd_les_agents_partis_puis_disparait() {
        let k = |id| KeptAgent {
            id,
            name: format!("a{id}"),
            reason: KEEP_DIRTY.into(),
            detail: None,
        };
        let reports = CloseReports::default();
        reports.set(
            1,
            CloseReport {
                closed: 2,
                removed: 3,
                kept: vec![k(7), k(8)],
            },
        );
        reports.drop_agent(1, 7);
        assert_eq!(reports.get(1).unwrap().kept.len(), 1);
        assert!(reports.get(2).is_none());
        reports.drop_agent(1, 8);
        assert!(reports.get(1).is_none());
        reports.set(
            1,
            CloseReport {
                closed: 0,
                removed: 0,
                kept: vec![k(1)],
            },
        );
        reports.dismiss(1);
        assert!(reports.get(1).is_none());
    }

    #[test]
    fn un_dossier_verrouille_sans_branche_ni_worktree_est_retire() {
        // Cas bonhomme : branche supprimée, dossier résiduel : plan_close retire la fiche.
        let mut c = cc(1, "psas/audit");
        c.branch_gone = true;
        c.wt_gone = true;
        c.clean = false;
        c.produced = false;
        let (rm, kept) = plan_close(&[c]);
        assert_eq!(rm, vec![1]);
        assert!(kept.is_empty());
    }

    #[test]
    fn la_cloture_retire_un_agent_deja_nettoye() {
        let mut gone = cc(1, "psas/x");
        gone.branch_gone = true;
        gone.wt_gone = true;
        gone.clean = false; // contrôle impossible : worktree absent
        gone.produced = false;
        gone.merged = false;
        // Branche absente mais worktree encore là et sale : gardé.
        let mut dirty = cc(2, "psas/y");
        dirty.branch_gone = true;
        dirty.clean = false;
        let (rm, kept) = plan_close(&[gone, dirty]);
        assert_eq!(rm, vec![1]);
        assert_eq!(kept, vec![(2, KEEP_DIRTY)]);
    }

    #[test]
    fn la_cloture_garde_tout_si_le_depot_est_introuvable() {
        let mut a = cc(1, "psas/x");
        a.repo_ok = false;
        a.produced = false;
        let (rm, kept) = plan_close(&[a]);
        assert!(rm.is_empty());
        assert_eq!(kept, vec![(1, KEEP_REPO)]);
    }

    #[test]
    fn la_cloture_retire_l_orchestrateur_ancien_et_garde_le_recent() {
        let mut old = cc(1, "psas/o1");
        old.merged = true;
        let mut cur = cc(2, "psas/o2");
        cur.protected = true;
        let mut unmerged = cc(3, "psas/o0");
        let (rm, kept) = plan_close(&[old, cur, unmerged]);
        assert_eq!(rm, vec![1]);
        assert_eq!(kept, vec![(3, KEEP_UNMERGED)]);
    }

    #[test]
    fn suppression_robuste_d_un_dossier_avec_fichier_en_lecture_seule() {
        let tmp = std::env::temp_dir().join(format!("psas-ro-{}", std::process::id()));
        let repo = tmp.join("repo");
        let wt = tmp.join("wt");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(wt.join("a").join("b")).unwrap();
        let f = wt.join("a").join("b").join("ro.txt");
        std::fs::write(&f, "x").unwrap();
        let mut p = std::fs::metadata(&f).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        p.set_readonly(true);
        std::fs::set_permissions(&f, p).unwrap();
        assert!(wipe_dir(&repo, &wt).is_ok());
        assert!(!wt.exists());
        // Le dépôt lui-même est refusé.
        assert!(wipe_dir(&repo, &repo).is_err());
        assert!(repo.exists());
        let _ = std::fs::remove_dir_all(&tmp);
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
        orch.protected = true;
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
