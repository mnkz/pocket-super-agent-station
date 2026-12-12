use crate::git;
use crate::projects::{self, Db};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::Manager;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
    pub id: i64,
    pub project_id: i64,
    pub name: String,
    pub cli_id: Option<String>,
    pub branch: String,
    pub base_branch: String,
    pub worktree_path: String,
    pub created_at: i64,
    pub profile_id: Option<i64>,
    /// Agent orchestrateur qui a créé celui-ci (via le serveur MCP).
    pub parent_agent_id: Option<i64>,
    /// Niveau de modèle choisi (`light|standard|heavy`) quand le profil est en
    /// `auto` ; `None` sinon.
    pub tier: Option<String>,
    /// Agent dont cet agent relit le travail (revue croisée).
    pub review_of: Option<i64>,
}

const COLS: &str = "id, project_id, name, cli_id, branch, base_branch, worktree_path, created_at, profile_id, parent_agent_id, tier, review_of";

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Agent> {
    Ok(Agent {
        id: r.get(0)?,
        project_id: r.get(1)?,
        name: r.get(2)?,
        cli_id: r.get(3)?,
        branch: r.get(4)?,
        base_branch: r.get(5)?,
        worktree_path: r.get(6)?,
        created_at: r.get(7)?,
        profile_id: r.get(8)?,
        parent_agent_id: r.get(9)?,
        tier: r.get(10)?,
        review_of: r.get(11)?,
    })
}

/// À appeler après `projects::init` (clé étrangère vers `projects`).
pub fn init(conn: &Connection) -> Result<(), String> {
    conn.pragma_update(None, "foreign_keys", true)
        .map_err(db_err)?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS agents (
            id INTEGER PRIMARY KEY,
            project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            name TEXT NOT NULL,
            cli_id TEXT,
            branch TEXT NOT NULL,
            base_branch TEXT NOT NULL,
            worktree_path TEXT NOT NULL,
            created_at INTEGER NOT NULL
        )",
        [],
    )
    .map_err(db_err)?;
    // Migration : colonne ajoutée avec les profils (M5.1), agents existants conservés.
    let has_profile = conn
        .prepare("SELECT 1 FROM pragma_table_info('agents') WHERE name = 'profile_id'")
        .and_then(|mut s| s.exists([]))
        .map_err(db_err)?;
    if !has_profile {
        conn.execute("ALTER TABLE agents ADD COLUMN profile_id INTEGER", [])
            .map_err(db_err)?;
    }
    // Migration : lien parent vers enfant, posé par l'orchestrateur MCP (M5.2).
    let has_parent = conn
        .prepare("SELECT 1 FROM pragma_table_info('agents') WHERE name = 'parent_agent_id'")
        .and_then(|mut s| s.exists([]))
        .map_err(db_err)?;
    if !has_parent {
        conn.execute("ALTER TABLE agents ADD COLUMN parent_agent_id INTEGER", [])
            .map_err(db_err)?;
    }
    // Migration : niveau de modèle du routage (M6.1).
    let has_tier = conn
        .prepare("SELECT 1 FROM pragma_table_info('agents') WHERE name = 'tier'")
        .and_then(|mut s| s.exists([]))
        .map_err(db_err)?;
    if !has_tier {
        conn.execute("ALTER TABLE agents ADD COLUMN tier TEXT", [])
            .map_err(db_err)?;
    }
    // Migration : agent relecteur d'un autre agent (M7.1).
    let has_review = conn
        .prepare("SELECT 1 FROM pragma_table_info('agents') WHERE name = 'review_of'")
        .and_then(|mut s| s.exists([]))
        .map_err(db_err)?;
    if !has_review {
        conn.execute("ALTER TABLE agents ADD COLUMN review_of INTEGER", [])
            .map_err(db_err)?;
    }
    Ok(())
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let s = out.trim_end_matches('-');
    if s.is_empty() {
        "agent".to_string()
    } else {
        s.chars()
            .take(40)
            .collect::<String>()
            .trim_end_matches('-')
            .to_string()
    }
}

fn short_id() -> String {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() ^ (d.as_secs() as u32).rotate_left(16))
        .unwrap_or(0);
    format!("{:06x}", n & 0xFF_FFFF)
}

/// Crée un agent. Le verrou de la base n'est tenu que pour les accès SQL,
/// jamais pendant les appels git.
pub fn create(
    db: &Mutex<Connection>,
    worktrees_root: &Path,
    project_id: i64,
    name: &str,
    cli_id: Option<&str>,
    profile_id: Option<i64>,
) -> Result<Agent, String> {
    create_from(
        db,
        worktrees_root,
        project_id,
        name,
        cli_id,
        profile_id,
        None,
        None,
    )
}

/// Comme `create`, avec un point de départ (`start`, par défaut la branche
/// courante) et une branche de base (`base`, par défaut la branche courante)
/// : un relecteur part de l'état de l'auteur mais garde la base de l'auteur,
/// son diff montre donc le travail relu.
#[allow(clippy::too_many_arguments)]
pub fn create_from(
    db: &Mutex<Connection>,
    worktrees_root: &Path,
    project_id: i64,
    name: &str,
    cli_id: Option<&str>,
    profile_id: Option<i64>,
    start: Option<&str>,
    base: Option<&str>,
) -> Result<Agent, String> {
    let project_path = {
        let conn = db.lock().map_err(|e| e.to_string())?;
        let path = projects::list(&conn)?
            .into_iter()
            .find(|p| p.id == project_id)
            .ok_or("Projet introuvable")?
            .path;
        crate::station::check_agent_limit(&conn, project_id)?;
        path
    };
    let repo = Path::new(&project_path);
    if !git::is_repo(repo) {
        return Err(format!("Le projet n'est pas un dépôt git : {project_path}"));
    }
    let name = name.trim();
    let current = git::current_branch(repo)?;
    let base = base.map_or(current.clone(), str::to_string);
    let start = start.map_or(current, str::to_string);
    let s = slug(name);
    let sid = short_id();
    let branch = format!("psas/{s}-{sid}");
    let wt: PathBuf = worktrees_root
        .join(project_id.to_string())
        .join(format!("{s}-{sid}"));
    if let Some(parent) = wt.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Création du dossier : {e}"))?;
    }
    git::worktree_add(repo, &wt, &branch, &start)?;
    let created_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let wt_str = wt.to_string_lossy().into_owned();
    let inserted = {
        let conn = db.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO agents (project_id, name, cli_id, branch, base_branch, worktree_path, created_at, profile_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![project_id, name, cli_id, branch, base, wt_str, created_at, profile_id],
        )
        .map(|_| conn.last_insert_rowid())
    };
    let id = match inserted {
        Ok(id) => id,
        Err(e) => {
            let _ = git::worktree_remove(repo, &wt, true);
            let _ = git::branch_delete(repo, &branch);
            return Err(db_err(e));
        }
    };
    Ok(Agent {
        id,
        project_id,
        name: name.to_string(),
        cli_id: cli_id.map(str::to_string),
        branch,
        base_branch: base,
        worktree_path: wt_str,
        created_at,
        profile_id,
        parent_agent_id: None,
        tier: None,
        review_of: None,
    })
}

/// Rattache un agent à celui dont il relit le travail.
pub fn set_review_of(conn: &Connection, agent: &mut Agent, author_id: i64) -> Result<(), String> {
    conn.execute(
        "UPDATE agents SET review_of = ?1 WHERE id = ?2",
        params![author_id, agent.id],
    )
    .map_err(db_err)?;
    agent.review_of = Some(author_id);
    Ok(())
}

/// Fixe le niveau de modèle d'un agent (profil en `auto`).
pub fn set_tier(
    conn: &Connection,
    agent: &mut Agent,
    tier: crate::routing::Tier,
) -> Result<(), String> {
    conn.execute(
        "UPDATE agents SET tier = ?1 WHERE id = ?2",
        params![tier.as_str(), agent.id],
    )
    .map_err(db_err)?;
    agent.tier = Some(tier.as_str().to_string());
    Ok(())
}

/// Comme `create`, en rattachant l'agent à son orchestrateur.
pub fn create_child(
    db: &Mutex<Connection>,
    worktrees_root: &Path,
    project_id: i64,
    name: &str,
    cli_id: Option<&str>,
    profile_id: Option<i64>,
    parent_agent_id: i64,
) -> Result<Agent, String> {
    let mut a = create(db, worktrees_root, project_id, name, cli_id, profile_id)?;
    let conn = db.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE agents SET parent_agent_id = ?1 WHERE id = ?2",
        params![parent_agent_id, a.id],
    )
    .map_err(db_err)?;
    a.parent_agent_id = Some(parent_agent_id);
    Ok(a)
}

pub fn list(conn: &Connection, project_id: i64) -> Result<Vec<Agent>, String> {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {COLS} FROM agents WHERE project_id = ?1 ORDER BY created_at, id"
        ))
        .map_err(db_err)?;
    let rows = stmt.query_map(params![project_id], row).map_err(db_err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(db_err)
}

pub fn get(conn: &Connection, id: i64) -> Result<Agent, String> {
    conn.query_row(
        &format!("SELECT {COLS} FROM agents WHERE id = ?1"),
        params![id],
        row,
    )
    .optional()
    .map_err(db_err)?
    .ok_or_else(|| "Agent introuvable".to_string())
}

/// Supprime un agent (worktree, branche optionnelle, ligne en base). Le
/// verrou de la base n'est pas tenu pendant les appels git.
pub fn remove(db: &Mutex<Connection>, id: i64, delete_branch: bool) -> Result<(), String> {
    let (agent, project) = {
        let conn = db.lock().map_err(|e| e.to_string())?;
        let agent = get(&conn, id)?;
        let project = projects::list(&conn)?
            .into_iter()
            .find(|p| p.id == agent.project_id);
        (agent, project)
    };
    if let Some(p) = project {
        let repo = Path::new(&p.path);
        if Path::new(&agent.worktree_path).exists() {
            // Sous Windows, le processus d'une session tout juste fermée peut
            // encore tenir le dossier quelques instants : on réessaie.
            let mut attempt = 0;
            loop {
                match git::worktree_remove(repo, Path::new(&agent.worktree_path), true) {
                    Ok(()) => break,
                    Err(_) if attempt < 10 => {
                        attempt += 1;
                        std::thread::sleep(std::time::Duration::from_millis(300));
                    }
                    Err(e) => {
                        // git a pu désenregistrer le worktree sans vider le dossier.
                        let dir = Path::new(&agent.worktree_path);
                        if std::fs::remove_dir_all(dir).is_err() && dir.exists() {
                            return Err(e);
                        }
                        break;
                    }
                }
            }
        }
        let _ = git::run(repo, &["worktree", "prune"]);
        if delete_branch {
            git::branch_delete(repo, &agent.branch)?;
        }
    }
    let conn = db.lock().map_err(|e| e.to_string())?;
    conn.execute("DELETE FROM agents WHERE id = ?1", params![id])
        .map(|_| ())
        .map_err(db_err)
}

/// Supprime tous les agents d'un projet et leurs worktrees sur disque (les
/// branches sont conservées). Appelé avant la suppression du projet : un
/// worktree impossible à retirer proprement est effacé de force.
pub fn purge_project(
    db: &Mutex<Connection>,
    worktrees_root: &Path,
    project_id: i64,
) -> Result<(), String> {
    let ids: Vec<i64> = {
        let conn = db.lock().map_err(|e| e.to_string())?;
        list(&conn, project_id)?.into_iter().map(|a| a.id).collect()
    };
    for id in ids {
        if let Err(e) = remove(db, id, false) {
            let path = {
                let conn = db.lock().map_err(|e| e.to_string())?;
                get(&conn, id).map(|a| a.worktree_path)
            };
            if let Ok(p) = path {
                let _ = std::fs::remove_dir_all(&p);
                if Path::new(&p).exists() {
                    return Err(e);
                }
            }
            let conn = db.lock().map_err(|e| e.to_string())?;
            conn.execute("DELETE FROM agents WHERE id = ?1", params![id])
                .map_err(db_err)?;
        }
    }
    let dir = worktrees_root.join(project_id.to_string());
    if dir.exists() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    Ok(())
}

#[tauri::command]
pub async fn create_agent(
    app: tauri::AppHandle,
    project_id: i64,
    name: String,
    cli_id: Option<String>,
    profile_id: Option<i64>,
) -> Result<Agent, String> {
    let root = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("worktrees");
    crate::blocking(move || {
        let db = app.state::<Db>();
        let mut agent = create(
            &db.0,
            &root,
            project_id,
            &name,
            cli_id.as_deref(),
            profile_id,
        )?;
        // Profil en `auto` créé à la main : pas de tâche à classer, niveau standard.
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let auto = match profile_id {
            Some(pid) => crate::profiles::get(&conn, pid)?
                .is_some_and(|p| crate::routing::is_auto(p.model.as_deref())),
            None => false,
        };
        if auto {
            set_tier(&conn, &mut agent, crate::routing::Tier::Standard)?;
        }
        Ok(agent)
    })
    .await
}

#[tauri::command]
pub async fn list_agents(app: tauri::AppHandle, project_id: i64) -> Result<Vec<Agent>, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        list(&conn, project_id)
    })
    .await
}

#[tauri::command]
pub async fn remove_agent(
    app: tauri::AppHandle,
    id: i64,
    delete_branch: bool,
) -> Result<(), String> {
    crate::blocking(move || {
        app.state::<crate::terminal::Terminals>()
            .close_agent(id, &app);
        app.state::<crate::mcp::McpState>().revoke_agent(id);
        app.state::<crate::otel::OtelState>().forget_agent(id);
        let db = app.state::<Db>();
        remove(&db.0, id, delete_branch)
    })
    .await
}

fn agent_dir(db: &Db, id: i64) -> Result<(String, String), String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    let a = get(&conn, id)?;
    Ok((a.worktree_path, a.base_branch))
}

#[tauri::command]
pub async fn agent_diff_stats(
    app: tauri::AppHandle,
    agent_id: i64,
) -> Result<git::DiffStats, String> {
    crate::blocking(move || {
        let (wt, base) = agent_dir(&app.state::<Db>(), agent_id)?;
        git::diff_stats(Path::new(&wt), &base)
    })
    .await
}

#[tauri::command]
pub async fn agent_diff(
    app: tauri::AppHandle,
    agent_id: i64,
) -> Result<Vec<git::FileDiff>, String> {
    crate::blocking(move || {
        let (wt, base) = agent_dir(&app.state::<Db>(), agent_id)?;
        git::diff_files(Path::new(&wt), &base)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::test_util::temp_repo;

    fn setup(name: &str) -> (Mutex<Connection>, PathBuf, i64, PathBuf) {
        let repo = temp_repo(name);
        let c = Connection::open_in_memory().unwrap();
        projects::init(&c).unwrap();
        init(&c).unwrap();
        crate::station::init(&c).unwrap();
        let p = projects::add(&c, &repo.to_string_lossy()).unwrap();
        let root = std::env::temp_dir().join(format!("psas-wt-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        (Mutex::new(c), repo, p.id, root)
    }

    fn branch_exists(repo: &Path, b: &str) -> bool {
        git::run(
            repo,
            &["rev-parse", "--verify", "-q", &format!("refs/heads/{b}")],
        )
        .is_ok()
    }

    #[test]
    fn cree_liste_et_supprime_avec_branche() {
        let (c, repo, pid, root) = setup("a");
        let a = create(&c, &root, pid, "Mon Agent !", Some("claude"), None).unwrap();
        assert!(a.branch.starts_with("psas/mon-agent-"));
        assert!(Path::new(&a.worktree_path).join("a.txt").is_file());
        assert!(Path::new(&a.worktree_path).starts_with(&root));
        assert!(branch_exists(&repo, &a.branch));
        assert_eq!(list(&c.lock().unwrap(), pid).unwrap(), vec![a.clone()]);
        remove(&c, a.id, true).unwrap();
        assert!(!Path::new(&a.worktree_path).exists());
        assert!(!branch_exists(&repo, &a.branch));
        assert!(list(&c.lock().unwrap(), pid).unwrap().is_empty());
    }

    #[test]
    fn purge_efface_les_worktrees_du_projet() {
        let (c, repo, pid, root) = setup("p");
        let a = create(&c, &root, pid, "un", None, None).unwrap();
        let b = create(&c, &root, pid, "deux", None, None).unwrap();
        purge_project(&c, &root, pid).unwrap();
        assert!(!Path::new(&a.worktree_path).exists());
        assert!(!Path::new(&b.worktree_path).exists());
        assert!(!root.join(pid.to_string()).exists());
        assert!(list(&c.lock().unwrap(), pid).unwrap().is_empty());
        assert!(branch_exists(&repo, &a.branch));
    }

    #[test]
    fn refuse_au_dela_de_max_agents() {
        let (c, _repo, pid, root) = setup("m");
        crate::station::update(
            &c.lock().unwrap(),
            pid,
            &crate::station::SettingsPatch {
                max_agents: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
        create(&c, &root, pid, "un", None, None).unwrap();
        let err = create(&c, &root, pid, "deux", None, None).unwrap_err();
        assert!(err.contains("Limite atteinte"), "{err}");
        assert_eq!(list(&c.lock().unwrap(), pid).unwrap().len(), 1);
    }

    #[test]
    fn supprime_sans_supprimer_la_branche() {
        let (c, repo, pid, root) = setup("b");
        let a = create(&c, &root, pid, "x", None, None).unwrap();
        assert_eq!(a.cli_id, None);
        remove(&c, a.id, false).unwrap();
        assert!(!Path::new(&a.worktree_path).exists());
        assert!(branch_exists(&repo, &a.branch));
        assert!(get(&c.lock().unwrap(), a.id).is_err());
    }

    #[test]
    fn refuse_dossier_non_git() {
        let c = Connection::open_in_memory().unwrap();
        projects::init(&c).unwrap();
        init(&c).unwrap();
        crate::station::init(&c).unwrap();
        let d = std::env::temp_dir().join(format!("psas-nogit-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = projects::add(&c, &d.to_string_lossy()).unwrap();
        let root = d.join("wt");
        let c = Mutex::new(c);
        let err = create(&c, &root, p.id, "x", None, None).unwrap_err();
        assert!(err.contains("dépôt git"), "{err}");
        assert!(list(&c.lock().unwrap(), p.id).unwrap().is_empty());
    }

    #[test]
    fn migration_ajoute_profile_id_et_garde_les_agents() {
        let c = Connection::open_in_memory().unwrap();
        projects::init(&c).unwrap();
        c.execute(
            "CREATE TABLE agents (id INTEGER PRIMARY KEY, project_id INTEGER NOT NULL, name TEXT NOT NULL,
             cli_id TEXT, branch TEXT NOT NULL, base_branch TEXT NOT NULL, worktree_path TEXT NOT NULL,
             created_at INTEGER NOT NULL)",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO agents VALUES (1, 1, 'vieux', 'claude', 'b', 'main', 'w', 5)",
            [],
        )
        .unwrap();
        init(&c).unwrap();
        init(&c).unwrap();
        let a = get(&c, 1).unwrap();
        assert_eq!((a.name.as_str(), a.profile_id), ("vieux", None));
    }

    #[test]
    fn slug_nettoie() {
        assert_eq!(slug("  Été  Test!! "), "t-test");
        assert_eq!(slug("???"), "agent");
    }
}
