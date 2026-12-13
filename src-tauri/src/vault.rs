//! Coffre : vue unique des secrets, règles par projet (« ce que les agents de ce
//! projet ont le droit de faire »), historique d'injection et refus tracés.
//!
//! Les valeurs des secrets restent dans le Gestionnaire d'identifiants (`secrets.rs`) :
//! ici, seuls des NOMS, des portées, des dates et des identifiants sont stockés
//! ou journalisés, jamais une valeur.
//!
//! Les règles sont appliquées côté Rust au lancement (`terminal::launch_with`,
//! chemin commun de `spawn_agent`, best-of, nuit, graphe de tâches, relance) :
//! - secrets globaux : liste blanche par projet ; ceux du projet sont toujours injectés ;
//! - CLI autorisées : refus net d'une CLI absente de la liste ;
//! - outils web et serveurs MCP : drapeaux déclarés par l'adaptateur (`[restrict]`),
//!   sinon « non appliqué » (jamais de blocage prétendu) ;
//! - plafond d'autonomie : un mode plus permissif est ramené au plafond.
//!
//! Aucun blocage réseau des commandes shell n'est prétendu : les outils web
//! concernent seulement les outils propres à la CLI de l'agent.

use crate::profiles::{Autonomy, PermissionMode};
use crate::projects::Db;
use crate::secrets::Store;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use tauri::Manager;

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Nombre maximal de lignes gardées dans l'historique d'injection.
const MAX_INJECTIONS: i64 = 2000;

// ---------------------------------------------------------------------------
// Règles d'un projet

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Rules {
    /// Secrets GLOBAUX injectés dans ce projet (liste blanche).
    pub allowed_secrets: Vec<String>,
    /// CLI permises ; `None` : toutes.
    pub allowed_clis: Option<Vec<String>>,
    /// Outils web de l'agent (recherche, lecture d'URL) permis.
    pub web_tools: bool,
    /// Serveurs MCP permis ; `None` : tous. Le serveur de la station est toujours permis.
    pub allowed_mcp: Option<Vec<String>>,
    /// Plafond d'autonomie ; `None` : aucun plafond au-delà du réglage du projet.
    pub max_autonomy: Option<Autonomy>,
    /// Décisions « Oui, toujours » (clés de `ask_user`, ex. `git.push`) : la
    /// station répond oui d'avance, sans poser la question.
    pub always: Vec<String>,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            allowed_secrets: Vec::new(),
            allowed_clis: None,
            web_tools: true,
            allowed_mcp: None,
            max_autonomy: None,
            always: Vec::new(),
        }
    }
}

fn ensure_tables(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS vault_rules (
            project_id INTEGER PRIMARY KEY,
            data TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS vault_injections (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            scope INTEGER NOT NULL,
            project_id INTEGER NOT NULL,
            agent_id INTEGER,
            cli_id TEXT,
            at INTEGER NOT NULL
        );",
    )
    .map_err(db_err)
}

fn table_exists(conn: &Connection, name: &str) -> Result<bool, String> {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
        params![name],
        |_| Ok(()),
    )
    .optional()
    .map(|r| r.is_some())
    .map_err(db_err)
}

fn global_names(conn: &Connection) -> Result<Vec<String>, String> {
    let mut stmt = conn
        .prepare("SELECT name FROM secrets WHERE project_id = 0 ORDER BY name")
        .map_err(db_err)?;
    stmt.query_map([], |r| r.get(0))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)
}

/// À appeler après `projects::init` et `secrets::init`. Première création de la
/// table : migration, les secrets globaux existants restent autorisés pour les
/// projets existants (rien ne change pour l'utilisateur). Ensuite, un nouveau
/// secret global n'est injecté nulle part tant qu'il n'est pas coché.
pub fn init(conn: &Connection) -> Result<(), String> {
    let first = !table_exists(conn, "vault_rules")?;
    ensure_tables(conn)?;
    crate::audit::init_log(conn)?;
    if first && table_exists(conn, "projects")? && table_exists(conn, "secrets")? {
        let globals = global_names(conn)?;
        let rules = Rules {
            allowed_secrets: globals,
            ..Rules::default()
        };
        let data = serde_json::to_string(&rules).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR IGNORE INTO vault_rules (project_id, data)
             SELECT id, ?1 FROM projects",
            params![data],
        )
        .map_err(db_err)?;
    }
    Ok(())
}

pub fn load(conn: &Connection, project_id: i64) -> Result<Rules, String> {
    ensure_tables(conn)?;
    let raw: Option<String> = conn
        .query_row(
            "SELECT data FROM vault_rules WHERE project_id = ?1",
            params![project_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_err)?;
    Ok(raw
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default())
}

fn dedup(list: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in list {
        let s = s.trim();
        if !s.is_empty() && !out.iter().any(|o| o == s) {
            out.push(s.to_string());
        }
    }
    out
}

/// Enregistre les règles d'un projet : les secrets autorisés doivent exister
/// (globaux), les CLI être connues.
pub fn save(conn: &Connection, project_id: i64, rules: &Rules) -> Result<Rules, String> {
    ensure_tables(conn)?;
    let globals = global_names(conn)?;
    let mut r = rules.clone();
    r.allowed_secrets = dedup(&r.allowed_secrets)
        .into_iter()
        .filter(|n| globals.contains(n))
        .collect();
    r.allowed_clis = r.allowed_clis.as_deref().map(|l| {
        dedup(l)
            .into_iter()
            .filter(|c| crate::adapters::get(c).is_some())
            .collect()
    });
    r.allowed_mcp = r.allowed_mcp.as_deref().map(dedup);
    r.always = dedup(&r.always)
        .into_iter()
        .filter(|k| crate::chat::valid_key(k))
        .collect();
    let data = serde_json::to_string(&r).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO vault_rules (project_id, data) VALUES (?1, ?2)
         ON CONFLICT(project_id) DO UPDATE SET data = excluded.data",
        params![project_id, data],
    )
    .map_err(db_err)?;
    Ok(r)
}

/// La décision « toujours » existe-t-elle pour cette clé dans ce projet ?
pub fn always_has(conn: &Connection, project_id: i64, key: &str) -> bool {
    load(conn, project_id).is_ok_and(|r| r.always.iter().any(|k| k == key))
}

/// Ajoute ou retire une décision « toujours » du projet.
pub fn set_always(conn: &Connection, project_id: i64, key: &str, on: bool) -> Result<(), String> {
    let mut r = load(conn, project_id)?;
    r.always.retain(|k| k != key);
    if on {
        r.always.push(key.to_string());
    }
    save(conn, project_id, &r).map(|_| ())
}

/// Retire un secret global supprimé de toutes les listes blanches.
pub fn forget_global(conn: &Connection, name: &str) -> Result<(), String> {
    ensure_tables(conn)?;
    let rows: Vec<(i64, String)> = {
        let mut stmt = conn
            .prepare("SELECT project_id, data FROM vault_rules")
            .map_err(db_err)?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(db_err)?
            .collect::<Result<_, _>>()
            .map_err(db_err)?
    };
    for (pid, data) in rows {
        let Ok(mut r) = serde_json::from_str::<Rules>(&data) else {
            continue;
        };
        if r.allowed_secrets.iter().any(|n| n == name) {
            r.allowed_secrets.retain(|n| n != name);
            let data = serde_json::to_string(&r).map_err(|e| e.to_string())?;
            conn.execute(
                "UPDATE vault_rules SET data = ?1 WHERE project_id = ?2",
                params![data, pid],
            )
            .map_err(db_err)?;
        }
    }
    Ok(())
}

/// Supprime les règles d'un projet supprimé.
pub fn purge_project(conn: &Connection, project_id: i64) -> Result<(), String> {
    ensure_tables(conn)?;
    conn.execute(
        "DELETE FROM vault_rules WHERE project_id = ?1",
        params![project_id],
    )
    .map(|_| ())
    .map_err(db_err)
}

// ---------------------------------------------------------------------------
// Application des règles au lancement (fonctions pures, testées)

/// Refuse une CLI absente de la liste des CLI permises du projet.
pub fn check_cli(rules: &Rules, cli_id: &str) -> Result<(), String> {
    match &rules.allowed_clis {
        Some(list) if !list.iter().any(|c| c == cli_id) => Err(format!(
            "CLI non autorisée pour ce projet : {cli_id} (règles du projet, section Coffre)"
        )),
        _ => Ok(()),
    }
}

fn rank(m: PermissionMode) -> u8 {
    match m {
        PermissionMode::Ask => 0,
        PermissionMode::AutoEdit => 1,
        PermissionMode::FullAuto => 2,
    }
}

/// Ramène un mode au plafond d'autonomie du projet (jamais au-dessus).
pub fn cap_mode(mode: PermissionMode, max: Option<Autonomy>) -> PermissionMode {
    let cap = match max {
        None | Some(Autonomy::Autonomous) => return mode,
        Some(Autonomy::Cautious) => PermissionMode::Ask,
        Some(Autonomy::Balanced) => PermissionMode::AutoEdit,
    };
    if rank(mode) <= rank(cap) { mode } else { cap }
}

/// Un préréglage d'autonomie dépasse-t-il le plafond ?
pub fn autonomy_exceeds(preset: Autonomy, max: Option<Autonomy>) -> bool {
    fn r(a: Autonomy) -> u8 {
        match a {
            Autonomy::Cautious => 0,
            Autonomy::Balanced => 1,
            Autonomy::Autonomous => 2,
        }
    }
    max.is_some_and(|m| r(preset) > r(m))
}

/// Drapeaux de restriction d'une CLI et règles que sa CLI ne sait pas appliquer.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Restriction {
    pub args: Vec<String>,
    /// Outils web coupés demandés, mais la CLI n'a pas de drapeau.
    pub web_unsupported: bool,
    /// Liste de serveurs MCP demandée, mais la CLI n'a pas de drapeau.
    pub mcp_unsupported: bool,
}

/// Nom d'outil MCP : la CLI remplace les caractères hors `[A-Za-z0-9_-]` par `_`.
fn mcp_key(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Drapeaux d'une CLI pour les règles du projet. `mcp_names` : serveurs MCP
/// connus (appelé seulement si une liste de serveurs est définie).
pub fn restriction_args(
    cli_id: &str,
    rules: &Rules,
    mcp_names: &dyn Fn() -> Vec<String>,
) -> Restriction {
    let mut out = Restriction::default();
    let Some(a) = crate::adapters::get(cli_id) else {
        return out;
    };
    let r = &a.restrict;
    let mut denied: Vec<String> = Vec::new();
    if !rules.web_tools {
        if !r.web_off_args.is_empty() {
            out.args.extend(r.web_off_args.iter().cloned());
        } else if r.deny_flag.is_some() && !r.web_tools.is_empty() {
            denied.extend(r.web_tools.iter().cloned());
        } else {
            out.web_unsupported = true;
        }
    }
    if let Some(allowed) = &rules.allowed_mcp {
        match &r.mcp_tool {
            Some(pattern) if r.deny_flag.is_some() => {
                for n in mcp_names() {
                    if n != "psas" && !allowed.contains(&n) {
                        let tool = pattern.replace("{server}", &mcp_key(&n));
                        if !denied.contains(&tool) {
                            denied.push(tool);
                        }
                    }
                }
            }
            _ => out.mcp_unsupported = true,
        }
    }
    if let (false, Some(flag)) = (denied.is_empty(), &r.deny_flag) {
        out.args.push(format!("{flag}{}", denied.join(",")));
    }
    out
}

// ---------------------------------------------------------------------------
// Historique d'injection

/// Note les secrets injectés dans un lancement (noms seulement).
pub fn record_injections(
    conn: &Connection,
    project_id: i64,
    agent_id: Option<i64>,
    cli_id: Option<&str>,
    names: &[String],
) -> Result<(), String> {
    if names.is_empty() {
        return Ok(());
    }
    ensure_tables(conn)?;
    let at = now();
    for name in names {
        let is_project: bool = project_id != 0
            && conn
                .query_row(
                    "SELECT 1 FROM secrets WHERE project_id = ?1 AND name = ?2",
                    params![project_id, name],
                    |_| Ok(()),
                )
                .optional()
                .map_err(db_err)?
                .is_some();
        let scope = if is_project { project_id } else { 0 };
        conn.execute(
            "INSERT INTO vault_injections (name, scope, project_id, agent_id, cli_id, at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![name, scope, project_id, agent_id, cli_id, at],
        )
        .map_err(db_err)?;
    }
    conn.execute(
        "DELETE FROM vault_injections WHERE id <= (SELECT MAX(id) FROM vault_injections) - ?1",
        params![MAX_INJECTIONS],
    )
    .map(|_| ())
    .map_err(db_err)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Injection {
    pub name: String,
    /// 0 : secret global.
    pub scope: i64,
    pub project_id: i64,
    pub project_name: Option<String>,
    pub agent_id: Option<i64>,
    pub agent_name: Option<String>,
    pub cli_id: Option<String>,
    pub at: i64,
}

const INJECTION_SELECT: &str =
    "SELECT i.name, i.scope, i.project_id, p.name, i.agent_id, a.name, i.cli_id, i.at
     FROM vault_injections i
     LEFT JOIN projects p ON p.id = i.project_id
     LEFT JOIN agents a ON a.id = i.agent_id";

fn injection_row(r: &rusqlite::Row) -> rusqlite::Result<Injection> {
    Ok(Injection {
        name: r.get(0)?,
        scope: r.get(1)?,
        project_id: r.get(2)?,
        project_name: r.get(3)?,
        agent_id: r.get(4)?,
        agent_name: r.get(5)?,
        cli_id: r.get(6)?,
        at: r.get(7)?,
    })
}

pub fn list_injections(conn: &Connection, limit: i64) -> Result<Vec<Injection>, String> {
    ensure_tables(conn)?;
    let mut stmt = conn
        .prepare(&format!("{INJECTION_SELECT} ORDER BY i.id DESC LIMIT ?1"))
        .map_err(db_err)?;
    stmt.query_map(params![limit], injection_row)
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)
}

// ---------------------------------------------------------------------------
// Vue d'ensemble

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRef {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VaultSecret {
    pub name: String,
    /// 0 : global.
    pub project_id: i64,
    pub project_name: Option<String>,
    pub added_at: i64,
    /// Projets où le secret est injecté (global : liste blanche ; projet : lui-même).
    pub allowed_projects: Vec<ProjectRef>,
    pub last_injection: Option<Injection>,
}

pub fn overview(conn: &Connection) -> Result<Vec<VaultSecret>, String> {
    ensure_tables(conn)?;
    let projects = crate::projects::list(conn)?;
    let rules: Vec<(i64, Rules)> = projects
        .iter()
        .map(|p| load(conn, p.id).map(|r| (p.id, r)))
        .collect::<Result<_, _>>()?;
    let mut stmt = conn
        .prepare(
            "SELECT s.project_id, s.name, s.created_at FROM secrets s
             ORDER BY s.project_id <> 0, s.project_id, s.name",
        )
        .map_err(db_err)?;
    let rows: Vec<(i64, String, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    let mut out = Vec::new();
    for (pid, name, added_at) in rows {
        let project_name = projects
            .iter()
            .find(|p| p.id == pid)
            .map(|p| p.name.clone());
        let allowed_projects: Vec<ProjectRef> = if pid == 0 {
            projects
                .iter()
                .filter(|p| {
                    rules
                        .iter()
                        .any(|(id, r)| *id == p.id && r.allowed_secrets.contains(&name))
                })
                .map(|p| ProjectRef {
                    id: p.id,
                    name: p.name.clone(),
                })
                .collect()
        } else {
            project_name
                .iter()
                .map(|n| ProjectRef {
                    id: pid,
                    name: n.clone(),
                })
                .collect()
        };
        let last_injection = conn
            .query_row(
                &format!("{INJECTION_SELECT} WHERE i.name = ?1 AND i.scope = ?2 ORDER BY i.id DESC LIMIT 1"),
                params![name, pid],
                injection_row,
            )
            .optional()
            .map_err(db_err)?;
        out.push(VaultSecret {
            name,
            project_id: pid,
            project_name,
            added_at,
            allowed_projects,
            last_injection,
        });
    }
    Ok(out)
}

/// CLI telle que l'interface la montre dans les règles : ce qui est appliqué.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CliRule {
    pub id: String,
    pub name: String,
    /// La CLI sait couper ses outils web.
    pub web_applied: bool,
    /// La CLI sait restreindre les serveurs MCP.
    pub mcp_applied: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RulesView {
    pub rules: Rules,
    /// Secrets globaux existants (cases à cocher).
    pub globals: Vec<String>,
    pub clis: Vec<CliRule>,
    /// Serveurs MCP visibles pour ce projet (noms seulement).
    pub mcp_servers: Vec<String>,
}

fn cli_rules() -> Vec<CliRule> {
    crate::adapters::all()
        .into_iter()
        .map(|a| CliRule {
            id: a.id.clone(),
            name: a.name.clone(),
            web_applied: !a.restrict.web_off_args.is_empty()
                || (a.restrict.deny_flag.is_some() && !a.restrict.web_tools.is_empty()),
            mcp_applied: a.restrict.deny_flag.is_some() && a.restrict.mcp_tool.is_some(),
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Commandes Tauri

#[tauri::command]
pub async fn vault_overview(app: tauri::AppHandle) -> Result<Vec<VaultSecret>, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        overview(&conn)
    })
    .await
}

#[tauri::command]
pub async fn vault_injections(app: tauri::AppHandle, limit: i64) -> Result<Vec<Injection>, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        list_injections(&conn, limit.clamp(1, 500))
    })
    .await
}

#[tauri::command]
pub async fn vault_denials(
    app: tauri::AppHandle,
    limit: i64,
) -> Result<Vec<crate::audit::LogEvent>, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        crate::audit::list_log(&conn, limit.clamp(1, 500))
    })
    .await
}

#[tauri::command]
pub async fn vault_rules_get(app: tauri::AppHandle, project_id: i64) -> Result<RulesView, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let path = crate::projects::list(&conn)?
            .into_iter()
            .find(|p| p.id == project_id)
            .map(|p| std::path::PathBuf::from(p.path));
        Ok(RulesView {
            rules: load(&conn, project_id)?,
            globals: global_names(&conn)?,
            clis: cli_rules(),
            mcp_servers: crate::audit::mcp_server_names(
                crate::clis::home_dir().as_deref(),
                path.as_deref(),
            ),
        })
    })
    .await
}

#[tauri::command]
pub async fn vault_rules_set(
    app: tauri::AppHandle,
    project_id: i64,
    rules: Rules,
) -> Result<Rules, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        save(&conn, project_id, &rules)
    })
    .await
}

/// Secrets d'un lancement : liste blanche appliquée, refus et injections tracés.
/// Retourne les couples (nom, valeur) à injecter.
pub fn injectable_secrets(
    conn: &Connection,
    store: &dyn Store,
    project_id: i64,
    rules: &Rules,
    agent_id: Option<i64>,
    cli_id: Option<&str>,
) -> Result<Vec<(String, String)>, String> {
    let (secrets, withheld) =
        crate::secrets::resolve_scoped(conn, store, project_id, Some(&rules.allowed_secrets))?;
    if !withheld.is_empty() {
        let _ = crate::audit::record(
            conn,
            "secrets_withheld",
            project_id,
            agent_id,
            cli_id,
            &withheld.join(", "),
        );
    }
    let names: Vec<String> = secrets.iter().map(|(n, _)| n.clone()).collect();
    let _ = record_injections(conn, project_id, agent_id, cli_id, &names);
    Ok(secrets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemStore;

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::projects::init(&c).unwrap();
        crate::agents::init(&c).unwrap();
        crate::secrets::init(&c).unwrap();
        init(&c).unwrap();
        c
    }

    fn add_project(c: &Connection, name: &str) -> i64 {
        c.execute(
            "INSERT INTO projects (name, path, added_at) VALUES (?1, ?1, 0)",
            params![name],
        )
        .unwrap();
        c.last_insert_rowid()
    }

    fn fake(tag: &str) -> String {
        format!("{tag}-fake9KpL2-zQ7x")
    }

    #[test]
    fn migration_garde_les_globaux_autorises_pour_les_projets_existants() {
        let c = Connection::open_in_memory().unwrap();
        crate::projects::init(&c).unwrap();
        crate::secrets::init(&c).unwrap();
        let st = MemStore::default();
        let p = add_project(&c, "a");
        crate::secrets::set(&c, &st, 0, "OLD_TOKEN", &fake("o")).unwrap();
        // Premier démarrage avec la fonctionnalité : migration.
        init(&c).unwrap();
        assert_eq!(load(&c, p).unwrap().allowed_secrets, vec!["OLD_TOKEN"]);
        let got = injectable_secrets(&c, &st, p, &load(&c, p).unwrap(), None, None).unwrap();
        assert!(got.iter().any(|(n, _)| n == "OLD_TOKEN"));
    }

    #[test]
    fn un_nouveau_secret_global_nest_injecte_nulle_part() {
        let c = conn();
        let st = MemStore::default();
        let p = add_project(&c, "a");
        crate::secrets::set(&c, &st, 0, "OLD", &fake("o")).unwrap();
        let rules = load(&c, p).unwrap();
        assert!(rules.allowed_secrets.is_empty());
        let got = injectable_secrets(&c, &st, p, &rules, Some(1), Some("claude")).unwrap();
        assert!(got.is_empty());
        // Refus tracé, sans valeur.
        let log = crate::audit::list_log(&c, 10).unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].kind, "secrets_withheld");
        assert_eq!(log[0].detail, "OLD");
        // Coché : injecté.
        let saved = save(
            &c,
            p,
            &Rules {
                allowed_secrets: vec!["OLD".into()],
                ..Rules::default()
            },
        )
        .unwrap();
        let got = injectable_secrets(&c, &st, p, &saved, Some(1), Some("claude")).unwrap();
        assert_eq!(got.len(), 1);
    }

    #[test]
    fn les_secrets_du_projet_restent_injectes_et_lhistorique_na_aucune_valeur() {
        let c = conn();
        let st = MemStore::default();
        let p = add_project(&c, "a");
        let q = add_project(&c, "b");
        let v = fake("projet");
        crate::secrets::set(&c, &st, p, "PROJ_ONLY", &v).unwrap();
        crate::secrets::set(&c, &st, 0, "G", &fake("g")).unwrap();
        let rules = load(&c, p).unwrap();
        let got = injectable_secrets(&c, &st, p, &rules, Some(5), Some("codex")).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "PROJ_ONLY");
        // Un autre projet ne voit pas le secret du premier.
        let other = injectable_secrets(&c, &st, q, &load(&c, q).unwrap(), None, None).unwrap();
        assert!(other.is_empty());
        let inj = list_injections(&c, 10).unwrap();
        assert_eq!(inj.len(), 1);
        assert_eq!(inj[0].scope, p);
        assert_eq!(inj[0].cli_id.as_deref(), Some("codex"));
        // Aucune valeur dans la base de l'historique ni du journal.
        let mut dump = String::new();
        for t in ["vault_injections", "audit_log", "vault_rules"] {
            let mut s = c.prepare(&format!("SELECT * FROM {t}")).unwrap();
            let n = s.column_count();
            let mut rows = s.query([]).unwrap();
            while let Some(r) = rows.next().unwrap() {
                for i in 0..n {
                    dump.push_str(&format!("{:?}|", r.get_ref(i).unwrap()));
                }
            }
        }
        assert!(!dump.contains("fake9KpL2"), "{dump}");
        let ov = overview(&c).unwrap();
        assert_eq!(ov.len(), 2);
        assert_eq!(ov[0].name, "G");
        assert!(ov[0].allowed_projects.is_empty());
        assert_eq!(
            ov[1].last_injection.as_ref().unwrap().cli_id.as_deref(),
            Some("codex")
        );
    }

    #[test]
    fn supprimer_un_global_retire_son_autorisation() {
        let c = conn();
        let st = MemStore::default();
        let p = add_project(&c, "a");
        crate::secrets::set(&c, &st, 0, "TOK", &fake("t")).unwrap();
        save(
            &c,
            p,
            &Rules {
                allowed_secrets: vec!["TOK".into(), "INEXISTANT".into()],
                ..Rules::default()
            },
        )
        .unwrap();
        assert_eq!(load(&c, p).unwrap().allowed_secrets, vec!["TOK"]);
        crate::secrets::delete(&c, &st, 0, "TOK").unwrap();
        assert!(load(&c, p).unwrap().allowed_secrets.is_empty());
        // Recréé : pas d'autorisation héritée.
        crate::secrets::set(&c, &st, 0, "TOK", &fake("t")).unwrap();
        assert!(load(&c, p).unwrap().allowed_secrets.is_empty());
    }

    #[test]
    fn cli_non_permise_est_refusee() {
        let open = Rules::default();
        assert!(check_cli(&open, "claude").is_ok());
        let r = Rules {
            allowed_clis: Some(vec!["claude".into()]),
            ..Rules::default()
        };
        assert!(check_cli(&r, "claude").is_ok());
        let e = check_cli(&r, "codex").unwrap_err();
        assert!(e.contains("codex"), "{e}");
        let none = Rules {
            allowed_clis: Some(vec![]),
            ..Rules::default()
        };
        assert!(check_cli(&none, "claude").is_err());
    }

    #[test]
    fn le_plafond_dautonomie_ramene_le_mode() {
        use PermissionMode::*;
        assert_eq!(cap_mode(FullAuto, None), FullAuto);
        assert_eq!(cap_mode(FullAuto, Some(Autonomy::Autonomous)), FullAuto);
        assert_eq!(cap_mode(FullAuto, Some(Autonomy::Balanced)), AutoEdit);
        assert_eq!(cap_mode(AutoEdit, Some(Autonomy::Cautious)), Ask);
        assert_eq!(cap_mode(Ask, Some(Autonomy::Balanced)), Ask);
        assert!(autonomy_exceeds(
            Autonomy::Autonomous,
            Some(Autonomy::Balanced)
        ));
        assert!(!autonomy_exceeds(
            Autonomy::Balanced,
            Some(Autonomy::Balanced)
        ));
        assert!(!autonomy_exceeds(Autonomy::Autonomous, None));
    }

    #[test]
    fn defauts_sans_aucune_restriction() {
        let none = || -> Vec<String> { panic!("MCP non lu sans liste") };
        for cli in ["claude", "codex", "agy", "grok"] {
            let r = restriction_args(cli, &Rules::default(), &none);
            assert_eq!(r, Restriction::default(), "{cli}");
        }
    }

    #[test]
    fn outils_web_coupes_seulement_ou_un_drapeau_existe() {
        let off = Rules {
            web_tools: false,
            ..Rules::default()
        };
        let none = || Vec::new();
        let c = restriction_args("claude", &off, &none);
        assert_eq!(c.args, vec!["--disallowedTools=WebFetch,WebSearch"]);
        assert!(!c.web_unsupported);
        let g = restriction_args("grok", &off, &none);
        assert_eq!(g.args, vec!["--disable-web-search"]);
        for cli in ["codex", "agy"] {
            let x = restriction_args(cli, &off, &none);
            assert!(x.args.is_empty() && x.web_unsupported, "{cli}");
        }
    }

    #[test]
    fn serveurs_mcp_non_listes_sont_refuses_pour_claude() {
        let rules = Rules {
            allowed_mcp: Some(vec!["github".into()]),
            ..Rules::default()
        };
        let names = || {
            vec![
                "github".into(),
                "slack".into(),
                "psas".into(),
                "my srv".into(),
            ]
        };
        let c = restriction_args("claude", &rules, &names);
        assert_eq!(c.args, vec!["--disallowedTools=mcp__slack,mcp__my_srv"]);
        assert!(!c.mcp_unsupported);
        // Combiné avec le web : un seul drapeau.
        let both = Rules {
            web_tools: false,
            ..rules
        };
        let c = restriction_args("claude", &both, &names);
        assert_eq!(
            c.args,
            vec!["--disallowedTools=WebFetch,WebSearch,mcp__slack,mcp__my_srv"]
        );
        let x = restriction_args("codex", &both, &names);
        assert!(x.mcp_unsupported && x.web_unsupported && x.args.is_empty());
    }
}
