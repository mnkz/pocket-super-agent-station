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
    /// Relecteur : `waiting` (attend la fin de l'auteur, ni worktree ni terminal)
    /// ou `cancelled` (l'auteur a échoué ou a été arrêté) ; `None` sinon.
    pub review_state: Option<String>,
    /// État de la dernière session (`running|exited|interrupted`) ; `None` si
    /// l'agent n'a jamais été lancé. Voir `resume.rs`.
    pub session_state: Option<String>,
    /// La CLI sait reprendre sa conversation (sinon relance avec un brief court).
    pub resume_native: bool,
    /// Commit (SHA) d'où l'agent est parti, quand il n'a pas de base explicite :
    /// c'est lui, et non le nom d'une branche qui bouge, qui sert à compter son diff.
    pub start_commit: Option<String>,
    /// Code de sortie de la dernière session terminée (persisté : survit à la
    /// fermeture de l'onglet et au redémarrage) ; `None` si inconnu.
    pub session_exit: Option<i64>,
}

impl Agent {
    /// Référence git pour le diff propre à l'agent : son point de départ, sinon sa base.
    pub fn diff_base(&self) -> &str {
        self.start_commit
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.base_branch)
    }
}

/// Relecteur créé pendant que l'auteur tourne encore.
pub const REVIEW_WAITING: &str = "waiting";
/// Relecture annulée : l'auteur a échoué, a été arrêté ou n'a rien changé.
pub const REVIEW_CANCELLED: &str = "cancelled";

const COLS: &str = "id, project_id, name, cli_id, branch, base_branch, worktree_path, created_at, profile_id, parent_agent_id, tier, review_of, review_state, session_state, start_commit, session_exit";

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
        review_state: r.get(12)?,
        session_state: r.get(13)?,
        resume_native: crate::resume::native_args(r.get::<_, Option<String>>(3)?.as_deref())
            .is_some(),
        start_commit: r.get(14)?,
        session_exit: r.get(15)?,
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
    // Migration : état d'un relecteur en attente de son auteur.
    let has_state = conn
        .prepare("SELECT 1 FROM pragma_table_info('agents') WHERE name = 'review_state'")
        .and_then(|mut s| s.exists([]))
        .map_err(db_err)?;
    if !has_state {
        conn.execute("ALTER TABLE agents ADD COLUMN review_state TEXT", [])
            .map_err(db_err)?;
    }
    // Migration : état de session et instance propriétaire (M8.3).
    for (col, ty) in [
        ("session_state", "TEXT"),
        ("session_owner", "INTEGER"),
        ("start_commit", "TEXT"),
        ("session_exit", "INTEGER"),
    ] {
        let has = conn
            .prepare("SELECT 1 FROM pragma_table_info('agents') WHERE name = ?1")
            .and_then(|mut s| s.exists([col]))
            .map_err(db_err)?;
        if !has {
            conn.execute(&format!("ALTER TABLE agents ADD COLUMN {col} {ty}"), [])
                .map_err(db_err)?;
        }
    }
    rebuild_autoincrement(conn)?;
    conn.pragma_update(None, "foreign_keys", true)
        .map_err(db_err)?;
    Ok(())
}

/// Tables et colonnes qui portent un id d'agent : l'id d'un agent supprimé ne
/// doit jamais être redonné, sinon ces lignes se rattacheraient au nouvel agent.
const AGENT_ID_REFS: [(&str, &str); 9] = [
    ("agents", "id"),
    ("agent_history", "agent_id"),
    ("chat_messages", "agent_id"),
    ("task_items", "agent_id"),
    ("diff_comments", "agent_id"),
    ("bestof_tests", "agent_id"),
    ("test_verdicts", "agent_id"),
    ("agents", "parent_agent_id"),
    ("agents", "review_of"),
];

/// Migration : `agents.id` devient `INTEGER PRIMARY KEY AUTOINCREMENT` (SQLite
/// réutilisait sinon l'id d'un agent supprimé). La table est reconstruite
/// (créée, copiée, supprimée, renommée) dans une transaction, clés étrangères
/// coupées pendant l'opération ; la séquence démarre au plus grand id connu.
fn rebuild_autoincrement(conn: &Connection) -> Result<(), String> {
    let sql: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'agents'",
            [],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    if sql.to_uppercase().contains("AUTOINCREMENT") {
        return Ok(());
    }
    let cols: Vec<(String, String, bool, Option<String>)> = conn
        .prepare(
            "SELECT name, type, \"notnull\", dflt_value FROM pragma_table_info('agents') ORDER BY cid",
        )
        .map_err(db_err)?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0, r.get(3)?)))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    let defs: Vec<String> = cols
        .iter()
        .map(|(n, ty, notnull, dflt)| {
            if n == "id" {
                return "id INTEGER PRIMARY KEY AUTOINCREMENT".to_string();
            }
            let mut d = format!("\"{n}\" {ty}");
            if *notnull {
                d.push_str(" NOT NULL");
            }
            if let Some(v) = dflt {
                d.push_str(&format!(" DEFAULT {v}"));
            }
            if n == "project_id" {
                d.push_str(" REFERENCES projects(id) ON DELETE CASCADE");
            }
            d
        })
        .collect();
    let names = cols
        .iter()
        .map(|(n, ..)| format!("\"{n}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let mut max_id: i64 = 0;
    for (table, col) in AGENT_ID_REFS {
        let exists = conn
            .prepare("SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2")
            .and_then(|mut s| s.exists([table, col]))
            .map_err(db_err)?;
        if exists {
            let m: Option<i64> = conn
                .query_row(&format!("SELECT MAX({col}) FROM {table}"), [], |r| r.get(0))
                .map_err(db_err)?;
            max_id = max_id.max(m.unwrap_or(0));
        }
    }
    // Sans cela, DROP TABLE supprimerait en cascade les lignes qui pointent vers `agents`.
    conn.pragma_update(None, "foreign_keys", false)
        .map_err(db_err)?;
    let run = || -> rusqlite::Result<()> {
        conn.execute_batch("BEGIN")?;
        let steps = || -> rusqlite::Result<()> {
            conn.execute_batch(&format!("CREATE TABLE agents_new ({})", defs.join(", ")))?;
            conn.execute_batch(&format!(
                "INSERT INTO agents_new ({names}) SELECT {names} FROM agents"
            ))?;
            conn.execute_batch("DROP TABLE agents; ALTER TABLE agents_new RENAME TO agents")?;
            conn.execute("DELETE FROM sqlite_sequence WHERE name = 'agents'", [])?;
            conn.execute(
                "INSERT INTO sqlite_sequence (name, seq) VALUES ('agents', ?1)",
                [max_id],
            )?;
            Ok(())
        };
        match steps() {
            Ok(()) => conn.execute_batch("COMMIT"),
            Err(e) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    };
    let res = run();
    conn.pragma_update(None, "foreign_keys", true)
        .map_err(db_err)?;
    res.map_err(db_err)?;
    crate::applog::info(format!(
        "Migration : agents.id passe en AUTOINCREMENT (séquence à {max_id})"
    ));
    Ok(())
}

/// Lettre accentuée -> équivalent ASCII (œ, æ et ß donnent deux lettres).
fn translit(c: char) -> Vec<char> {
    let s = match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => "a",
        'ç' => "c",
        'è' | 'é' | 'ê' | 'ë' => "e",
        'ì' | 'í' | 'î' | 'ï' => "i",
        'ñ' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => "o",
        'ù' | 'ú' | 'û' | 'ü' => "u",
        'ý' | 'ÿ' => "y",
        'œ' => "oe",
        'æ' => "ae",
        'ß' => "ss",
        _ => return vec![c],
    };
    s.chars().collect()
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().to_lowercase().chars().flat_map(translit) {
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
    // Sans base explicite, le diff part de là où l'agent démarre : un agent parti
    // de l'état d'un autre (dépendance du graphe) ne compte pas son travail.
    // Le diff d'un agent sans base explicite se compte depuis son commit de départ
    // (SHA figé), pas depuis un nom de branche qui peut avancer ou reculer ensuite.
    let own_base = base.is_none();
    let base = base.or(start).map_or(current.clone(), str::to_string);
    let start = start.map_or(current, str::to_string);
    let start_commit = if own_base {
        git::run(
            repo,
            &["rev-parse", "--verify", &format!("{start}^{{commit}}")],
        )
        .ok()
    } else {
        None
    };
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
            "INSERT INTO agents (project_id, name, cli_id, branch, base_branch, worktree_path, created_at, profile_id, start_commit)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![project_id, name, cli_id, branch, base, wt_str, created_at, profile_id, start_commit],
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
        review_state: None,
        session_state: None,
        resume_native: crate::resume::native_args(cli_id).is_some(),
        start_commit,
        session_exit: None,
    })
}

/// Crée un relecteur en attente : une ligne en base, sans worktree ni branche
/// (rien à nettoyer s'il est annulé). Le worktree naît au lancement
/// (`activate_waiting`), sur l'état de l'auteur à ce moment-là.
pub fn create_waiting_review(
    db: &Mutex<Connection>,
    project_id: i64,
    name: &str,
    cli_id: Option<&str>,
    profile_id: Option<i64>,
    author: &Agent,
) -> Result<Agent, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    crate::station::check_agent_limit(&conn, project_id)?;
    let created_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    conn.execute(
        "INSERT INTO agents (project_id, name, cli_id, branch, base_branch, worktree_path, created_at, profile_id, review_of, review_state)
         VALUES (?1, ?2, ?3, '', ?4, '', ?5, ?6, ?7, ?8)",
        params![
            project_id,
            name.trim(),
            cli_id,
            author.base_branch,
            created_at,
            profile_id,
            author.id,
            REVIEW_WAITING
        ],
    )
    .map_err(db_err)?;
    get(&conn, conn.last_insert_rowid())
}

/// Relecteurs en attente de cet auteur.
pub fn waiting_reviewers(conn: &Connection, author_id: i64) -> Result<Vec<Agent>, String> {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {COLS} FROM agents WHERE review_of = ?1 AND review_state = ?2 ORDER BY id"
        ))
        .map_err(db_err)?;
    let rows = stmt
        .query_map(params![author_id, REVIEW_WAITING], row)
        .map_err(db_err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(db_err)
}

/// Passe un relecteur en attente à `cancelled` (sans worktree à retirer).
pub fn cancel_waiting(conn: &Connection, id: i64) -> Result<(), String> {
    conn.execute(
        "UPDATE agents SET review_state = ?1 WHERE id = ?2 AND review_state = ?3",
        params![REVIEW_CANCELLED, id, REVIEW_WAITING],
    )
    .map(|_| ())
    .map_err(db_err)
}

fn cancel_waiting_of(conn: &Connection, author_id: i64) -> Result<(), String> {
    conn.execute(
        "UPDATE agents SET review_state = ?1 WHERE review_of = ?2 AND review_state = ?3",
        params![REVIEW_CANCELLED, author_id, REVIEW_WAITING],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Que faire des relecteurs en attente quand une session de l'auteur se
/// termine : lancer seulement après une sortie réussie non demandée.
#[derive(Debug, PartialEq, Eq)]
pub enum ReviewAction {
    Launch,
    Cancel,
}

pub fn review_action(exit_code: Option<u32>, stopped: bool) -> ReviewAction {
    if exit_code == Some(0) && !stopped {
        ReviewAction::Launch
    } else {
        ReviewAction::Cancel
    }
}

/// Crée le worktree d'un relecteur en attente (point de départ `start`, base de
/// l'auteur) et le fait sortir de l'attente.
pub fn activate_waiting(
    db: &Mutex<Connection>,
    worktrees_root: &Path,
    id: i64,
    start: &str,
) -> Result<Agent, String> {
    let (agent, project_path) = {
        let conn = db.lock().map_err(|e| e.to_string())?;
        let agent = get(&conn, id)?;
        let path = projects::list(&conn)?
            .into_iter()
            .find(|p| p.id == agent.project_id)
            .ok_or("Projet introuvable")?
            .path;
        (agent, path)
    };
    if agent.review_state.as_deref() != Some(REVIEW_WAITING) {
        return Err("Le relecteur n'est plus en attente".into());
    }
    let repo = Path::new(&project_path);
    let s = slug(&agent.name);
    let sid = short_id();
    let branch = format!("psas/{s}-{sid}");
    let wt = worktrees_root
        .join(agent.project_id.to_string())
        .join(format!("{s}-{sid}"));
    if let Some(parent) = wt.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Création du dossier : {e}"))?;
    }
    git::worktree_add(repo, &wt, &branch, start)?;
    let wt_str = wt.to_string_lossy().into_owned();
    let updated = {
        let conn = db.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE agents SET branch = ?1, worktree_path = ?2, review_state = NULL WHERE id = ?3 AND review_state = ?4",
            params![branch, wt_str, id, REVIEW_WAITING],
        )
    };
    if let Err(e) = updated {
        let _ = git::worktree_remove(repo, &wt, true);
        let _ = git::branch_delete(repo, &branch);
        return Err(db_err(e));
    }
    let conn = db.lock().map_err(|e| e.to_string())?;
    get(&conn, id)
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
                        if !crate::cleanup::safe_to_wipe(repo, dir) {
                            return Err(e);
                        }
                        if crate::cleanup::wipe_dir(repo, dir).is_err() && dir.exists() {
                            return Err(e);
                        }
                        break;
                    }
                }
            }
        }
        let _ = git::run(repo, &["worktree", "prune"]);
        // Un relecteur en attente ou annulé n'a jamais eu de branche.
        if delete_branch && !agent.branch.is_empty() {
            git::branch_delete(repo, &agent.branch)?;
        }
    }
    remove_record(db, id)
}

/// Retire seulement la fiche de l'agent (archive dans l'historique), sans toucher au disque.
pub fn remove_record(db: &Mutex<Connection>, id: i64) -> Result<(), String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    let agent = get(&conn, id)?;
    // Les relecteurs qui attendaient cet agent n'auront plus de diff à relire.
    let _ = cancel_waiting_of(&conn, id);
    // Trace conservée pour l'historique (la suppression reste identique pour l'utilisateur).
    crate::history::archive(&conn, &agent);
    crate::taskgraph::remember_agent(&conn, &agent);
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
    let base = a.diff_base().to_string();
    Ok((a.worktree_path, base))
}

#[tauri::command]
pub async fn agent_diff_stats(
    app: tauri::AppHandle,
    agent_id: i64,
) -> Result<git::DiffStats, String> {
    crate::blocking(move || {
        let (wt, base) = agent_dir(&app.state::<Db>(), agent_id)?;
        if !Path::new(&wt).is_dir() {
            return Ok(git::DiffStats::default());
        }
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
        let db = app.state::<Db>();
        let (wt, base) = agent_dir(&db, agent_id)?;
        if !Path::new(&wt).is_dir() {
            return Err("worktree_gone".into());
        }
        let mut files = git::diff_files(Path::new(&wt), &base)?;
        // Le patch brut ne montre jamais une valeur du coffre.
        let vault = {
            let c = db.0.lock().map_err(|e| e.to_string())?;
            let pid = get(&c, agent_id)?.project_id;
            crate::secrets::resolve(&c, &crate::secrets::default_store(), pid)?
        };
        if !vault.is_empty() {
            for f in &mut files {
                f.patch = crate::secrets::mask_text(&f.patch, &vault);
            }
        }
        Ok(files)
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
    fn le_diff_se_compte_depuis_le_point_de_depart_meme_si_la_branche_recule() {
        let (c, repo, pid, root) = setup("startsha");
        let id = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ];
        let commit = |msg: &str| {
            let mut args = id.to_vec();
            args.extend(["commit", "-q", "-am", msg]);
            git::run(&repo, &args).unwrap();
        };
        std::fs::write(repo.join("a.txt"), "deja la").unwrap();
        commit("travail precedent");
        std::fs::write(repo.join("b.txt"), "b").unwrap();
        git::run(&repo, &["add", "."]).unwrap();
        commit("suite");
        let a = create(&c, &root, pid, "enfant", Some("claude"), None).unwrap();
        let tip = git::run(&repo, &["rev-parse", "HEAD"]).unwrap();
        assert_eq!(a.start_commit.as_deref(), Some(tip.as_str()));
        // La branche de départ recule : le nom de branche ne dit plus d'où l'agent part.
        git::run(&repo, &["reset", "-q", "--hard", "HEAD~2"]).unwrap();
        let wt = Path::new(&a.worktree_path);
        assert!(git::diff_stats(wt, &a.base_branch).unwrap().files_changed > 0);
        assert_eq!(git::diff_stats(wt, a.diff_base()).unwrap().files_changed, 0);
        std::fs::write(wt.join("n.txt"), "n").unwrap();
        assert_eq!(git::diff_stats(wt, a.diff_base()).unwrap().files_changed, 1);
        // Relu depuis la base : l'agent relu n'a pas de point de départ propre si base explicite.
        let b = get(&c.lock().unwrap(), a.id).unwrap();
        assert_eq!(b.start_commit, a.start_commit);
    }

    #[test]
    fn le_diff_d_un_agent_parti_de_l_etat_d_un_autre_part_de_ce_point() {
        let (c, repo, pid, root) = setup("fork");
        let a = create(&c, &root, pid, "amont", Some("claude"), None).unwrap();
        std::fs::write(Path::new(&a.worktree_path).join("n1.txt"), "1\n").unwrap();
        std::fs::write(Path::new(&a.worktree_path).join("n2.txt"), "2\n").unwrap();
        let snap = git::snapshot_commit(Path::new(&a.worktree_path)).unwrap();
        let b = create_from(
            &c,
            &root,
            pid,
            "aval",
            Some("claude"),
            None,
            Some(&snap),
            None,
        )
        .unwrap();
        assert_eq!(b.base_branch, snap);
        // Rien de changé depuis le départ de B : pas les fichiers d'A.
        let st = git::diff_stats(Path::new(&b.worktree_path), &b.base_branch).unwrap();
        assert_eq!(st.files_changed, 0);
        std::fs::write(Path::new(&b.worktree_path).join("n3.txt"), "3\n").unwrap();
        let st = git::diff_stats(Path::new(&b.worktree_path), &b.base_branch).unwrap();
        assert_eq!(st.files_changed, 1);
        // Depuis la branche principale, A compte bien ses fichiers.
        let main = git::current_branch(&repo).unwrap();
        assert_eq!(
            git::diff_stats(Path::new(&b.worktree_path), &main)
                .unwrap()
                .files_changed,
            3
        );
        let _ = std::fs::remove_dir_all(&root);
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
    fn decision_selon_la_sortie_de_l_auteur() {
        assert_eq!(review_action(Some(0), false), ReviewAction::Launch);
        assert_eq!(review_action(Some(1), false), ReviewAction::Cancel);
        assert_eq!(review_action(None, false), ReviewAction::Cancel);
        assert_eq!(review_action(Some(0), true), ReviewAction::Cancel);
    }

    #[test]
    fn relecteur_en_attente_sans_worktree_puis_active() {
        let (c, repo, pid, root) = setup("w");
        let author = create(&c, &root, pid, "auteur", Some("claude"), None).unwrap();
        let w = create_waiting_review(&c, pid, "Relecture", Some("codex"), None, &author).unwrap();
        assert_eq!(w.review_state.as_deref(), Some(REVIEW_WAITING));
        assert_eq!(w.review_of, Some(author.id));
        assert!(w.branch.is_empty() && w.worktree_path.is_empty());
        {
            let conn = c.lock().unwrap();
            let ids: Vec<i64> = waiting_reviewers(&conn, author.id)
                .unwrap()
                .iter()
                .map(|a| a.id)
                .collect();
            assert_eq!(ids, vec![w.id]);
        }
        // Activation : worktree et branche réels, plus en attente.
        let a = activate_waiting(&c, &root, w.id, &author.branch).unwrap();
        assert!(a.review_state.is_none());
        assert_eq!(a.base_branch, author.base_branch);
        assert!(Path::new(&a.worktree_path).is_dir());
        assert!(branch_exists(&repo, &a.branch));
        assert!(activate_waiting(&c, &root, w.id, &author.branch).is_err());
        assert!(
            waiting_reviewers(&c.lock().unwrap(), author.id)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn annulation_garde_la_ligne_et_la_suppression_est_propre() {
        let (c, _repo, pid, root) = setup("x");
        let author = create(&c, &root, pid, "auteur", Some("claude"), None).unwrap();
        let w = create_waiting_review(&c, pid, "R", Some("codex"), None, &author).unwrap();
        cancel_waiting(&c.lock().unwrap(), w.id).unwrap();
        let got = get(&c.lock().unwrap(), w.id).unwrap();
        assert_eq!(got.review_state.as_deref(), Some(REVIEW_CANCELLED));
        assert!(activate_waiting(&c, &root, w.id, &author.branch).is_err());
        // Supprimer un relecteur annulé (sans branche) ne casse rien.
        remove(&c, w.id, true).unwrap();
        // Supprimer l'auteur annule les relecteurs encore en attente.
        let w2 = create_waiting_review(&c, pid, "R2", Some("codex"), None, &author).unwrap();
        remove(&c, author.id, true).unwrap();
        let got = get(&c.lock().unwrap(), w2.id).unwrap();
        assert_eq!(got.review_state.as_deref(), Some(REVIEW_CANCELLED));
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
        let un = create(&c, &root, pid, "un", None, None).unwrap();
        // Un agent sans session en cours ne compte pas (voir `station::check_agent_limit`).
        create(&c, &root, pid, "libre", None, None).unwrap();
        crate::resume::set_state(&c.lock().unwrap(), un.id, crate::resume::RUNNING, 1).unwrap();
        let err = create(&c, &root, pid, "deux", None, None).unwrap_err();
        assert!(err.contains("Limite atteinte"), "{err}");
        assert_eq!(list(&c.lock().unwrap(), pid).unwrap().len(), 2);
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
    fn migration_autoincrement_ne_reutilise_jamais_un_id() {
        let c = Connection::open_in_memory().unwrap();
        projects::init(&c).unwrap();
        c.execute(
            "INSERT INTO projects (id, name, path, added_at) VALUES (1, 'p', 'x', 0)",
            [],
        )
        .unwrap();
        // Ancien schéma : sans AUTOINCREMENT, avec une colonne ajoutée plus tard.
        c.execute(
            "CREATE TABLE agents (id INTEGER PRIMARY KEY, project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
             name TEXT NOT NULL, cli_id TEXT, branch TEXT NOT NULL, base_branch TEXT NOT NULL,
             worktree_path TEXT NOT NULL, created_at INTEGER NOT NULL)",
            [],
        )
        .unwrap();
        for id in 1..=3 {
            c.execute(
                "INSERT INTO agents (id, project_id, name, branch, base_branch, worktree_path, created_at)
                 VALUES (?1, 1, ?2, 'b', 'main', 'w', 5)",
                params![id, format!("a{id}")],
            )
            .unwrap();
        }
        crate::chat::init(&c).unwrap();
        // Un message garde la trace d'un agent déjà supprimé (id 9).
        c.execute(
            "INSERT INTO chat_messages (project_id, role, text, agent_id, created_at) VALUES (1, 'event', 't', 9, 0)",
            [],
        )
        .unwrap();
        init(&c).unwrap();
        init(&c).unwrap();
        // Les agents existants survivent.
        assert_eq!(list(&c, 1).unwrap().len(), 3);
        assert_eq!(get(&c, 2).unwrap().name, "a2");
        // L'id du dernier agent supprimé n'est pas redonné, ni ceux déjà vus ailleurs.
        c.execute("DELETE FROM agents WHERE id = 3", []).unwrap();
        let ins = || {
            c.execute(
                "INSERT INTO agents (project_id, name, branch, base_branch, worktree_path, created_at)
                 VALUES (1, 'n', 'b', 'main', 'w', 6)",
                [],
            )
            .unwrap();
            c.last_insert_rowid()
        };
        assert_eq!(ins(), 10);
        c.execute("DELETE FROM agents WHERE id = 10", []).unwrap();
        assert_eq!(ins(), 11);
        let sql: String = c
            .query_row(
                "SELECT sql FROM sqlite_master WHERE name = 'agents'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(sql.contains("AUTOINCREMENT") && sql.contains("REFERENCES projects"));
    }

    #[test]
    fn slug_nettoie() {
        assert_eq!(slug("  Été  Test!! "), "ete-test");
        assert_eq!(slug("T1 Écrire le test"), "t1-ecrire-le-test");
        assert_eq!(slug("???"), "agent");
    }
}
