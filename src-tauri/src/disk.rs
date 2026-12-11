//! Espace disque et nettoyage : tailles par projet, orphelins, suppression
//! limitée à ce qui figure dans le dernier plan et sous `<app_data>`.
//!
//! Le parcours ne suit jamais les liens symboliques ni les jonctions Windows.

use crate::agents;
use crate::projects::{self, Db};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::fs::Metadata;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::Manager;

/// Projet vu par le module (indépendant de la base, pour les tests).
#[derive(Debug, Clone)]
pub struct Proj {
    pub id: i64,
    pub name: String,
    pub path: PathBuf,
}

/// Worktree d'un agent existant.
#[derive(Debug, Clone)]
pub struct Wt {
    pub project_id: i64,
    pub path: PathBuf,
}

/// Élément listé (orphelin ou supprimable). `kind` : `stationCache`,
/// `stationTmp`, `orphanStation`, `orphanWorktrees`, `orphanWorktree`,
/// `nodeModules`, `target`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub kind: String,
    pub path: String,
    pub bytes: u64,
    pub project_id: Option<i64>,
    /// Dépôt où lancer `git worktree prune` après suppression.
    #[serde(skip)]
    pub repo: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDisk {
    pub project_id: i64,
    pub name: String,
    pub station_bytes: u64,
    pub worktrees_bytes: u64,
    /// Dossier du projet sans `.git`.
    pub project_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiskUsage {
    pub projects: Vec<ProjectDisk>,
    pub orphans: Vec<Item>,
    pub orphan_bytes: u64,
    /// Caches partagés entre projets (`<app_data>/shared`).
    pub shared_bytes: u64,
    /// Stations + worktrees + orphelins + partagé : ce que l'app occupe.
    pub app_bytes: u64,
    pub computed_at: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupResult {
    pub freed_bytes: u64,
    pub removed: Vec<String>,
    pub errors: Vec<String>,
}

/// Cache mémoire des tailles et dernier plan de nettoyage.
#[derive(Default)]
pub struct DiskState {
    usage: Mutex<HashMap<Option<i64>, DiskUsage>>,
    plan: Mutex<Vec<Item>>,
}

fn is_link(m: &Metadata) -> bool {
    if m.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT : jonctions et points de montage.
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    false
}

/// Taille d'un dossier en octets, sans suivre les liens. `skip_git` ignore le
/// `.git` situé à la racine.
pub fn dir_size(root: &Path, skip_git: bool) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(root) else {
        return 0;
    };
    if is_link(&meta) {
        return 0;
    }
    if !meta.is_dir() {
        return meta.len();
    }
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            if skip_git && dir == root && entry.file_name() == ".git" {
                continue;
            }
            let Ok(m) = entry.metadata() else {
                continue;
            };
            if is_link(&m) {
                continue;
            }
            if m.is_dir() {
                stack.push(entry.path());
            } else {
                total += m.len();
            }
        }
    }
    total
}

fn item(kind: &str, path: PathBuf, project_id: Option<i64>, repo: Option<PathBuf>) -> Item {
    Item {
        kind: kind.to_string(),
        bytes: dir_size(&path, false),
        path: path.to_string_lossy().into_owned(),
        project_id,
        repo,
    }
}

fn real_dirs(parent: &Path) -> Vec<(PathBuf, String)> {
    let Ok(rd) = std::fs::read_dir(parent) else {
        return Vec::new();
    };
    rd.flatten()
        .filter(|e| e.metadata().is_ok_and(|m| m.is_dir() && !is_link(&m)))
        .map(|e| (e.path(), e.file_name().to_string_lossy().into_owned()))
        .collect()
}

/// Dossiers de station ou de worktrees sans projet, et worktrees sans agent.
pub fn find_orphans(
    root: &Path,
    projects: &[Proj],
    agents: &[Wt],
    filter: Option<i64>,
) -> Vec<Item> {
    let ids: HashSet<i64> = projects.iter().map(|p| p.id).collect();
    let mut out = Vec::new();
    if filter.is_none() {
        for (path, name) in real_dirs(&root.join("stations")) {
            if name.parse::<i64>().is_ok_and(|id| !ids.contains(&id)) {
                out.push(item("orphanStation", path, None, None));
            }
        }
    }
    for (path, name) in real_dirs(&root.join("worktrees")) {
        let Ok(id) = name.parse::<i64>() else {
            continue;
        };
        match projects.iter().find(|p| p.id == id) {
            None => {
                if filter.is_none() {
                    out.push(item("orphanWorktrees", path, None, None));
                }
            }
            Some(p) if filter.is_none() || filter == Some(id) => {
                for (wt, _) in real_dirs(&path) {
                    if !agents.iter().any(|a| a.project_id == id && a.path == wt) {
                        out.push(item("orphanWorktree", wt, Some(id), Some(p.path.clone())));
                    }
                }
            }
            Some(_) => {}
        }
    }
    out
}

/// `node_modules` et `target` (projet Cargo ou Maven) d'un worktree, sans
/// descendre dedans.
pub fn find_build_dirs(wt: &Path) -> Vec<(PathBuf, &'static str)> {
    let mut out = Vec::new();
    let mut stack = vec![wt.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for (path, name) in real_dirs(&dir) {
            match name.as_str() {
                ".git" => {}
                "node_modules" => out.push((path, "nodeModules")),
                "target" if dir.join("Cargo.toml").is_file() || dir.join("pom.xml").is_file() => {
                    out.push((path, "target"));
                }
                _ => stack.push(path),
            }
        }
    }
    out
}

fn inside_dir(path: &Path, dir: &Path) -> bool {
    path.starts_with(dir) && path != dir
}

pub fn compute_usage(
    root: &Path,
    projects: &[Proj],
    agents: &[Wt],
    filter: Option<i64>,
) -> DiskUsage {
    let rows: Vec<ProjectDisk> = projects
        .iter()
        .filter(|p| filter.is_none_or(|f| f == p.id))
        .map(|p| {
            let station_bytes = dir_size(&root.join("stations").join(p.id.to_string()), false);
            let worktrees_bytes = dir_size(&root.join("worktrees").join(p.id.to_string()), false);
            let project_bytes = dir_size(&p.path, true);
            ProjectDisk {
                project_id: p.id,
                name: p.name.clone(),
                station_bytes,
                worktrees_bytes,
                project_bytes,
                total_bytes: station_bytes + worktrees_bytes + project_bytes,
            }
        })
        .collect();
    let orphans = find_orphans(root, projects, agents, filter);
    let orphan_bytes = orphans.iter().map(|o| o.bytes).sum();
    let shared_bytes = dir_size(&root.join("shared"), false);
    let app_bytes = rows
        .iter()
        .map(|r| r.station_bytes + r.worktrees_bytes)
        .sum::<u64>()
        + shared_bytes
        + orphan_bytes;
    DiskUsage {
        projects: rows,
        orphans,
        orphan_bytes,
        shared_bytes,
        app_bytes,
        computed_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64),
    }
}

/// Éléments supprimables ; les éléments vides sont omis.
pub fn compute_plan(
    root: &Path,
    projects: &[Proj],
    agents: &[Wt],
    filter: Option<i64>,
) -> Vec<Item> {
    let mut out = Vec::new();
    for p in projects.iter().filter(|p| filter.is_none_or(|f| f == p.id)) {
        let station = root.join("stations").join(p.id.to_string());
        for (sub, kind) in [("cache", "stationCache"), ("tmp", "stationTmp")] {
            let dir = station.join(sub);
            if real_dirs(&station).iter().any(|(d, _)| *d == dir) {
                out.push(item(kind, dir, Some(p.id), None));
            }
        }
    }
    out.extend(find_orphans(root, projects, agents, filter));
    let wt_root = root.join("worktrees");
    for a in agents
        .iter()
        .filter(|a| filter.is_none_or(|f| f == a.project_id))
    {
        if !inside_dir(&a.path, &wt_root) {
            continue;
        }
        for (path, kind) in find_build_dirs(&a.path) {
            out.push(item(kind, path, Some(a.project_id), None));
        }
    }
    out.retain(|i| i.bytes > 0 || i.kind.starts_with("orphan"));
    out
}

/// Le chemin existe, ne contient pas `..` et se trouve sous `stations/` ou
/// `worktrees/` de `root` (liens résolus).
fn allowed(root: &Path, path: &Path) -> Result<(), String> {
    if path.components().any(|c| c == Component::ParentDir) {
        return Err("chemin non autorisé".to_string());
    }
    let canon = path
        .canonicalize()
        .map_err(|_| "dossier introuvable".to_string())?;
    let base = root.canonicalize().map_err(|e| e.to_string())?;
    let ok = ["stations", "worktrees"]
        .iter()
        .any(|d| inside_dir(&canon, &base.join(d)));
    if ok {
        Ok(())
    } else {
        Err("hors du dossier de données de l'app".to_string())
    }
}

/// Supprime les chemins demandés qui figurent dans `plan` et sous `root`.
pub fn run_plan(root: &Path, plan: &[Item], paths: &[String]) -> CleanupResult {
    let mut res = CleanupResult::default();
    let mut repos: Vec<PathBuf> = Vec::new();
    for p in paths {
        let Some(it) = plan.iter().find(|i| Path::new(&i.path) == Path::new(p)) else {
            res.errors.push(format!("{p} : absent du dernier plan"));
            continue;
        };
        let path = Path::new(&it.path);
        if let Err(e) = allowed(root, path) {
            res.errors.push(format!("{p} : {e}"));
            continue;
        }
        let bytes = dir_size(path, false);
        match std::fs::remove_dir_all(path) {
            Ok(()) => {
                res.freed_bytes += bytes;
                res.removed.push(p.clone());
                if let Some(r) = &it.repo
                    && !repos.contains(r)
                {
                    repos.push(r.clone());
                }
            }
            Err(e) => res.errors.push(format!("{p} : {e}")),
        }
    }
    for repo in repos.iter().filter(|r| r.is_dir()) {
        if let Err(e) = crate::git::run(repo, &["worktree", "prune"]) {
            res.errors.push(format!("{} : {e}", repo.display()));
        }
    }
    res
}

fn load(app: &tauri::AppHandle) -> Result<(PathBuf, Vec<Proj>, Vec<Wt>), String> {
    let root = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let db = app.state::<Db>();
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    let list = projects::list(&conn)?;
    let mut wts = Vec::new();
    for p in &list {
        for a in agents::list(&conn, p.id)? {
            wts.push(Wt {
                project_id: p.id,
                path: PathBuf::from(a.worktree_path),
            });
        }
    }
    let projs = list
        .into_iter()
        .map(|p| Proj {
            id: p.id,
            name: p.name,
            path: PathBuf::from(p.path),
        })
        .collect();
    Ok((root, projs, wts))
}

/// Octets occupés par la station d'après le cache (jamais de recalcul) ;
/// `None` tant que `disk_usage` n'a pas été calculé une fois.
pub fn cached_app_bytes(app: &tauri::AppHandle) -> Option<u64> {
    let state = app.state::<DiskState>();
    let usage = state.usage.lock().ok()?;
    usage.get(&None).map(|u| u.app_bytes)
}

/// Tailles par projet et orphelins. `refresh` force le recalcul ; sinon le
/// dernier résultat en mémoire est renvoyé.
#[tauri::command]
pub async fn disk_usage(
    app: tauri::AppHandle,
    project_id: Option<i64>,
    refresh: Option<bool>,
) -> Result<DiskUsage, String> {
    crate::blocking(move || {
        let state = app.state::<DiskState>();
        if refresh != Some(true)
            && let Some(u) = state
                .usage
                .lock()
                .map_err(|e| e.to_string())?
                .get(&project_id)
        {
            return Ok(u.clone());
        }
        let (root, projs, wts) = load(&app)?;
        let usage = compute_usage(&root, &projs, &wts, project_id);
        state
            .usage
            .lock()
            .map_err(|e| e.to_string())?
            .insert(project_id, usage.clone());
        Ok(usage)
    })
    .await
}

/// Calcule le plan de nettoyage et le mémorise : `cleanup_run` n'accepte que lui.
#[tauri::command]
pub async fn cleanup_plan(
    app: tauri::AppHandle,
    project_id: Option<i64>,
) -> Result<Vec<Item>, String> {
    crate::blocking(move || {
        let (root, projs, wts) = load(&app)?;
        let plan = compute_plan(&root, &projs, &wts, project_id);
        *app.state::<DiskState>()
            .plan
            .lock()
            .map_err(|e| e.to_string())? = plan.clone();
        Ok(plan)
    })
    .await
}

#[tauri::command]
pub async fn cleanup_run(
    app: tauri::AppHandle,
    paths: Vec<String>,
) -> Result<CleanupResult, String> {
    crate::blocking(move || {
        let root = app.path().app_data_dir().map_err(|e| e.to_string())?;
        let state = app.state::<DiskState>();
        let plan = state.plan.lock().map_err(|e| e.to_string())?.clone();
        let res = run_plan(&root, &plan, &paths);
        // Le plan est consommé et les tailles mémorisées sont périmées.
        state
            .plan
            .lock()
            .map_err(|e| e.to_string())?
            .retain(|i| !res.removed.contains(&i.path));
        state.usage.lock().map_err(|e| e.to_string())?.clear();
        Ok(res)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("psas-disk-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(p: &Path, n: usize) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, vec![0u8; n]).unwrap();
    }

    fn proj(id: i64, path: PathBuf) -> Proj {
        Proj {
            id,
            name: format!("p{id}"),
            path,
        }
    }

    #[test]
    fn taille_sans_git_ni_liens() {
        let d = tmp("size");
        write(&d.join("a.txt"), 100);
        write(&d.join("sub/b.txt"), 50);
        write(&d.join(".git/obj"), 1000);
        assert_eq!(dir_size(&d, true), 150);
        assert_eq!(dir_size(&d, false), 1150);
        assert_eq!(dir_size(&d.join("absent"), false), 0);
        // Un dossier lié (jonction ou lien) n'est pas suivi.
        let outside = tmp("size-out");
        write(&outside.join("big"), 5000);
        #[cfg(windows)]
        let linked = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(d.join("lnk"))
            .arg(&outside)
            .output()
            .is_ok_and(|o| o.status.success());
        #[cfg(not(windows))]
        let linked = std::os::unix::fs::symlink(&outside, d.join("lnk")).is_ok();
        if linked {
            assert_eq!(dir_size(&d, true), 150);
        }
        let _ = fs::remove_dir_all(&d);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn detecte_les_orphelins() {
        let root = tmp("orph");
        let repo = tmp("orph-repo");
        write(&root.join("stations/1/cache/x"), 10);
        write(&root.join("stations/99/data/y"), 20);
        write(&root.join("worktrees/77/w/z"), 30);
        write(&root.join("worktrees/1/live/a"), 5);
        write(&root.join("worktrees/1/gone/b"), 7);
        let projects = [proj(1, repo.clone())];
        let agents = [Wt {
            project_id: 1,
            path: root.join("worktrees/1/live"),
        }];
        let mut o = find_orphans(&root, &projects, &agents, None);
        o.sort_by(|a, b| a.kind.cmp(&b.kind));
        let kinds: Vec<(&str, u64)> = o.iter().map(|i| (i.kind.as_str(), i.bytes)).collect();
        assert_eq!(
            kinds,
            [
                ("orphanStation", 20),
                ("orphanWorktree", 7),
                ("orphanWorktrees", 30)
            ]
        );
        assert_eq!(o[1].repo.as_deref(), Some(repo.as_path()));
        // Filtré par projet : seul son worktree orphelin.
        let f = find_orphans(&root, &projects, &agents, Some(1));
        assert_eq!(f.len(), 1);
        let u = compute_usage(&root, &projects, &agents, None);
        assert_eq!(u.orphan_bytes, 57);
        assert_eq!(u.projects[0].station_bytes, 10);
        assert_eq!(u.projects[0].worktrees_bytes, 12);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn plan_cible_les_worktrees_pas_le_projet() {
        let root = tmp("plan");
        let repo = tmp("plan-repo");
        write(&repo.join("node_modules/m"), 999);
        write(&root.join("stations/1/cache/c"), 11);
        write(&root.join("stations/1/data/keep"), 500);
        write(&root.join("worktrees/1/a/node_modules/n"), 40);
        write(&root.join("worktrees/1/a/src/node_modules/n"), 2);
        write(&root.join("worktrees/1/a/Cargo.toml"), 1);
        write(&root.join("worktrees/1/a/target/t"), 60);
        write(&root.join("worktrees/1/a/src/target/t"), 8);
        let projects = [proj(1, repo.clone())];
        let agents = [Wt {
            project_id: 1,
            path: root.join("worktrees/1/a"),
        }];
        let plan = compute_plan(&root, &projects, &agents, None);
        let mut got: Vec<(String, u64)> = plan.iter().map(|i| (i.kind.clone(), i.bytes)).collect();
        got.sort();
        assert_eq!(
            got,
            [
                ("nodeModules".to_string(), 2),
                ("nodeModules".to_string(), 40),
                ("stationCache".to_string(), 11),
                ("target".to_string(), 60),
            ]
        );
        assert!(
            plan.iter()
                .all(|i| !i.path.contains("keep") && Path::new(&i.path).starts_with(&root))
        );
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn refuse_hors_plan_et_hors_app_data() {
        let root = tmp("run");
        let outside = tmp("run-out");
        write(&root.join("stations/5/cache/x"), 10);
        write(&root.join("stations/6/cache/x"), 10);
        write(&outside.join("secret"), 10);
        let planned = Item {
            kind: "orphanStation".into(),
            path: root.join("stations/5").to_string_lossy().into_owned(),
            bytes: 10,
            project_id: None,
            repo: None,
        };
        let evil = Item {
            kind: "orphanStation".into(),
            path: outside.to_string_lossy().into_owned(),
            bytes: 10,
            project_id: None,
            repo: None,
        };
        let plan = [planned.clone(), evil.clone()];
        let not_in_plan = root.join("stations/6").to_string_lossy().into_owned();
        let res = run_plan(
            &root,
            &plan,
            &[not_in_plan, evil.path.clone(), planned.path.clone()],
        );
        assert_eq!(res.removed, [planned.path]);
        assert_eq!(res.freed_bytes, 10);
        assert_eq!(res.errors.len(), 2, "{:?}", res.errors);
        assert!(root.join("stations/6/cache/x").is_file());
        assert!(outside.join("secret").is_file());
        assert!(!root.join("stations/5").exists());
        // La racine elle-même et la base ne sont jamais acceptées.
        let db = Item {
            kind: "orphanStation".into(),
            path: root.to_string_lossy().into_owned(),
            bytes: 0,
            project_id: None,
            repo: None,
        };
        let r = run_plan(&root, &[db.clone()], &[db.path]);
        assert!(r.removed.is_empty() && root.is_dir());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }
}
