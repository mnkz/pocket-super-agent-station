//! Historique des agents d'un projet : les agents supprimés sont archivés
//! (instantané pris juste avant la suppression) et la commande `agent_history`
//! les réunit aux agents actuels, avec leur filiation (qui a créé qui).

use crate::agents::Agent;
use crate::projects::Db;
use crate::usage::paths::Resolver;
use crate::usage::query::{Group, by_agent, load_groups};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use tauri::Manager;

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

/// Un agent, actuel ou archivé.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub agent_id: i64,
    pub project_id: i64,
    pub name: String,
    pub role: Option<String>,
    pub cli_id: Option<String>,
    pub model: Option<String>,
    pub tier: Option<String>,
    pub parent_agent_id: Option<i64>,
    pub review_of: Option<i64>,
    /// `manual|mcp|bestof|taskgraph|night`.
    pub origin: String,
    pub created_at: i64,
    /// `None` tant que l'agent tourne.
    pub ended_at: Option<i64>,
    pub tokens: i64,
    pub cost_usd: f64,
    pub cost_partial: bool,
    /// `running|idle|done|stopped|failed|merged`.
    pub outcome: String,
    /// Supprimé : n'existe plus dans la vue « En cours ».
    pub archived: bool,
}

/// Colonnes d'une ligne d'historique (hors clé propre `row_id`).
const HIST_COLS: &str = "agent_id, project_id, name, role, cli_id, model, tier, parent_agent_id, review_of, origin, created_at, ended_at, tokens, cost_usd, cost_partial, outcome";

const HIST_TABLE: &str = "(
            row_id INTEGER PRIMARY KEY AUTOINCREMENT,
            agent_id INTEGER NOT NULL,
            project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            name TEXT NOT NULL,
            role TEXT,
            cli_id TEXT,
            model TEXT,
            tier TEXT,
            parent_agent_id INTEGER,
            review_of INTEGER,
            origin TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            ended_at INTEGER NOT NULL,
            tokens INTEGER NOT NULL,
            cost_usd REAL NOT NULL,
            cost_partial INTEGER NOT NULL,
            outcome TEXT NOT NULL,
            UNIQUE (agent_id, created_at)
        )";

/// Table d'archive ; supprimée avec le projet. Les ids d'agent peuvent être
/// réutilisés par SQLite après une suppression : la clé de l'historique est donc
/// propre (`row_id`) et une ligne est identifiée par (agent_id, created_at), pour
/// qu'un nouvel agent n'écrase jamais l'historique d'un ancien. Migration de
/// l'ancien schéma (clé `agent_id`) : lignes copiées sans perte.
pub fn init(conn: &Connection) -> Result<(), String> {
    let exists = conn
        .prepare("SELECT 1 FROM pragma_table_info('agent_history') LIMIT 1")
        .and_then(|mut s| s.exists([]))
        .map_err(db_err)?;
    if !exists {
        return conn
            .execute(&format!("CREATE TABLE agent_history {HIST_TABLE}"), [])
            .map(|_| ())
            .map_err(db_err);
    }
    let migrated = conn
        .prepare("SELECT 1 FROM pragma_table_info('agent_history') WHERE name = 'row_id'")
        .and_then(|mut s| s.exists([]))
        .map_err(db_err)?;
    if migrated {
        return Ok(());
    }
    conn.execute_batch(&format!(
        "BEGIN;
         CREATE TABLE agent_history_new {HIST_TABLE};
         INSERT INTO agent_history_new ({HIST_COLS}) SELECT {HIST_COLS} FROM agent_history ORDER BY created_at, agent_id;
         DROP TABLE agent_history;
         ALTER TABLE agent_history_new RENAME TO agent_history;
         COMMIT;"
    ))
    .map_err(|e| {
        let _ = conn.execute_batch("ROLLBACK");
        db_err(e)
    })
}

fn origin_of(conn: &Connection, a: &Agent) -> String {
    if a.parent_agent_id.is_some() {
        return "mcp".into();
    }
    let in_group = conn
        .query_row(
            "SELECT bestof_group FROM agents WHERE id = ?1",
            [a.id],
            |r| r.get::<_, Option<i64>>(0),
        )
        .optional()
        .ok()
        .flatten()
        .flatten()
        .is_some();
    if in_group {
        return "bestof".into();
    }
    let night = conn
        .query_row(
            "SELECT night FROM task_items WHERE agent_id = ?1 LIMIT 1",
            [a.id],
            |r| r.get::<_, i64>(0),
        )
        .optional()
        .ok()
        .flatten();
    match night {
        Some(0) => "taskgraph".into(),
        Some(_) => "night".into(),
        None => "manual".into(),
    }
}

/// Résultat final d'un agent à partir de ce que la base en sait.
fn outcome_of(conn: &Connection, a: &Agent) -> String {
    let picked = conn
        .query_row(
            "SELECT 1 FROM bestof_groups WHERE picked_agent_id = ?1",
            [a.id],
            |_| Ok(()),
        )
        .optional()
        .ok()
        .flatten()
        .is_some();
    if picked {
        return "merged".into();
    }
    let task: Option<String> = conn
        .query_row(
            "SELECT status FROM task_items WHERE agent_id = ?1 LIMIT 1",
            [a.id],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    if task.as_deref() == Some("failed") {
        return "failed".into();
    }
    if a.review_state.as_deref() == Some(crate::agents::REVIEW_CANCELLED)
        || a.session_state.as_deref() == Some("interrupted")
    {
        return "stopped".into();
    }
    match a.session_state.as_deref() {
        Some("running") => "running".into(),
        Some(_) => "done".into(),
        None => "idle".into(),
    }
}

/// Dernier modèle et dernière activité d'un agent dans les journaux.
fn last_model(groups: &[Group], resolver: &Resolver, id: i64) -> (Option<String>, Option<i64>) {
    let mut best: Option<(&Group, i64)> = None;
    for g in groups {
        if resolver.owner(&g.cwd).agent_id != Some(id)
            || g.model.trim().is_empty()
            || g.model.starts_with('<')
        {
            continue;
        }
        if best.is_none_or(|(_, ts)| g.last_ts > ts) {
            best = Some((g, g.last_ts));
        }
    }
    (
        best.map(|(g, _)| crate::agent_models::format_model(&g.model)),
        best.map(|(_, ts)| ts),
    )
}

fn role_of(conn: &Connection, a: &Agent) -> Option<String> {
    let pid = a.profile_id?;
    conn.query_row("SELECT role FROM profiles WHERE id = ?1", [pid], |r| {
        r.get(0)
    })
    .optional()
    .ok()
    .flatten()
}

/// Instantané d'agents actuels (avant suppression ou pour l'affichage).
fn snapshot(
    conn: &Connection,
    agents: &[Agent],
    project_id: i64,
) -> Result<Vec<HistoryEntry>, String> {
    let groups = load_groups(conn, None)?;
    let resolver = Resolver::load(conn)?;
    let names: Vec<(i64, String)> = agents.iter().map(|a| (a.id, a.name.clone())).collect();
    let usage = by_agent(&groups, &resolver, project_id, &names);
    Ok(agents
        .iter()
        .map(|a| {
            let u = usage.iter().find(|u| u.agent_id == Some(a.id));
            let (model, last) = last_model(&groups, &resolver, a.id);
            let outcome = outcome_of(conn, a);
            HistoryEntry {
                agent_id: a.id,
                project_id: a.project_id,
                name: a.name.clone(),
                role: role_of(conn, a),
                cli_id: a.cli_id.clone(),
                model,
                tier: a.tier.clone(),
                parent_agent_id: a.parent_agent_id,
                review_of: a.review_of,
                origin: origin_of(conn, a),
                // `agents.created_at` est en secondes ; l'historique parle en millisecondes.
                created_at: a.created_at * 1000,
                ended_at: if outcome == "running" { None } else { last },
                tokens: u.map_or(0, |u| {
                    u.totals.input + u.totals.output + u.totals.cache_read + u.totals.cache_write
                }),
                cost_usd: u.map_or(0.0, |u| u.totals.cost_usd),
                cost_partial: u.is_some_and(|u| u.totals.cost_partial),
                outcome,
                archived: false,
            }
        })
        .collect())
}

/// Écrit (ou met à jour) la ligne d'historique d'un agent. `forced` : issue
/// connue de l'appelant (fin de session) ; sinon déduite de la base. Une issue
/// déjà enregistrée « arrêté » ou « échec » n'est pas écrasée par « terminé ».
fn write_row(conn: &Connection, agent: &Agent, forced: Option<&str>) {
    let Ok(mut entries) = snapshot(conn, std::slice::from_ref(agent), agent.project_id) else {
        return;
    };
    let Some(e) = entries.pop() else { return };
    let ended = if forced.is_some() {
        crate::usage::ingest::now_ms()
    } else {
        e.ended_at.unwrap_or_else(crate::usage::ingest::now_ms)
    };
    let previous: Option<String> = conn
        .query_row(
            "SELECT outcome FROM agent_history WHERE agent_id = ?1 AND created_at = ?2",
            params![agent.id, e.created_at],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let mut outcome = match forced {
        Some(f) => f.to_string(),
        None if e.outcome == "running" => "stopped".to_string(),
        None => e.outcome,
    };
    if forced.is_none()
        && matches!(outcome.as_str(), "done" | "idle")
        && let Some(p) = previous.filter(|p| matches!(p.as_str(), "stopped" | "failed"))
    {
        outcome = p;
    }
    let _ = conn.execute(
        "INSERT INTO agent_history
         (agent_id, project_id, name, role, cli_id, model, tier, parent_agent_id, review_of, origin,
          created_at, ended_at, tokens, cost_usd, cost_partial, outcome)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)
         ON CONFLICT (agent_id, created_at) DO UPDATE SET
          project_id = excluded.project_id, name = excluded.name, role = excluded.role,
          cli_id = excluded.cli_id, model = excluded.model, tier = excluded.tier,
          parent_agent_id = excluded.parent_agent_id, review_of = excluded.review_of,
          origin = excluded.origin, ended_at = excluded.ended_at, tokens = excluded.tokens,
          cost_usd = excluded.cost_usd, cost_partial = excluded.cost_partial,
          outcome = excluded.outcome",
        params![
            e.agent_id,
            e.project_id,
            e.name,
            e.role,
            e.cli_id,
            e.model,
            e.tier,
            e.parent_agent_id,
            e.review_of,
            e.origin,
            e.created_at,
            ended,
            e.tokens,
            e.cost_usd,
            e.cost_partial,
            outcome,
        ],
    );
}

/// Coût cumulé (USD) d'un agent d'après les journaux d'usage, 0 si inconnu.
pub(crate) fn agent_cost(conn: &Connection, agent: &Agent) -> f64 {
    snapshot(conn, std::slice::from_ref(agent), agent.project_id)
        .ok()
        .and_then(|mut v| v.pop())
        .map_or(0.0, |e| e.cost_usd)
}

/// Archive un agent juste avant sa suppression. Une erreur d'archivage ne bloque
/// jamais la suppression.
pub fn archive(conn: &Connection, agent: &Agent) {
    write_row(conn, agent, None);
}

/// Issue d'une session d'après son code de sortie : arrêt volontaire, échec ou
/// terminé (les états `merged` et `failed` du graphe restent déduits de la base).
fn end_outcome(conn: &Connection, agent: &Agent, code: Option<u32>, stopped: bool) -> String {
    if stopped {
        return "stopped".into();
    }
    if code != Some(0) {
        return "failed".into();
    }
    match outcome_of(conn, agent).as_str() {
        "merged" => "merged".into(),
        _ => "done".into(),
    }
}

/// Fin d'une session d'agent, quelle qu'elle soit (`task_done`, arrêt, échec,
/// fusion) : une ligne est écrite tout de suite, avec les jetons et le coût du
/// moment. Le calcul lit les journaux d'usage : il se fait hors du thread appelant.
pub fn on_agent_ended(app: &tauri::AppHandle, agent_id: i64, code: Option<u32>, stopped: bool) {
    let app = app.clone();
    std::thread::spawn(move || {
        let db = app.state::<Db>();
        let Ok(conn) = db.0.lock() else { return };
        if let Ok(agent) = crate::agents::get(&conn, agent_id) {
            record_end(&conn, &agent, code, stopped);
        }
    });
}

pub fn record_end(conn: &Connection, agent: &Agent, code: Option<u32>, stopped: bool) {
    let outcome = end_outcome(conn, agent, code, stopped);
    write_row(conn, agent, Some(&outcome));
}

fn archived(conn: &Connection, project_id: i64) -> Result<Vec<HistoryEntry>, String> {
    conn.prepare(
        "SELECT agent_id, project_id, name, role, cli_id, model, tier, parent_agent_id, review_of, origin,
                created_at, ended_at, tokens, cost_usd, cost_partial, outcome
         FROM agent_history WHERE project_id = ?1 ORDER BY created_at, agent_id",
    )
    .map_err(db_err)?
    .query_map([project_id], |r| {
        Ok(HistoryEntry {
            agent_id: r.get(0)?,
            project_id: r.get(1)?,
            name: r.get(2)?,
            role: r.get(3)?,
            cli_id: r.get(4)?,
            model: r.get(5)?,
            tier: r.get(6)?,
            parent_agent_id: r.get(7)?,
            review_of: r.get(8)?,
            origin: r.get(9)?,
            created_at: r.get(10)?,
            ended_at: Some(r.get(11)?),
            tokens: r.get(12)?,
            cost_usd: r.get(13)?,
            cost_partial: r.get::<_, i64>(14)? != 0,
            outcome: r.get(15)?,
            archived: true,
        })
    })
    .map_err(db_err)?
    .collect::<Result<Vec<_>, _>>()
    .map_err(db_err)
}

/// Garde les « demandes » (racines) créées depuis `since`, avec tous leurs descendants
/// (enfants MCP, relecteurs). Une racine : ni parent ni auteur relu connu.
pub fn filter_since(entries: Vec<HistoryEntry>, since: Option<i64>) -> Vec<HistoryEntry> {
    let Some(since) = since else { return entries };
    let ids: HashSet<i64> = entries.iter().map(|e| e.agent_id).collect();
    let up = |e: &HistoryEntry| {
        e.parent_agent_id
            .or(e.review_of)
            .filter(|p| ids.contains(p))
    };
    let root_of = |e: &HistoryEntry| {
        let by_id: HashMap<i64, &HistoryEntry> = entries.iter().map(|x| (x.agent_id, x)).collect();
        let mut cur = e;
        for _ in 0..entries.len() {
            match up(cur).and_then(|p| by_id.get(&p)) {
                Some(p) => cur = p,
                None => break,
            }
        }
        cur.created_at
    };
    let keep: Vec<bool> = entries.iter().map(|e| root_of(e) >= since).collect();
    entries
        .into_iter()
        .zip(keep)
        .filter_map(|(e, k)| k.then_some(e))
        .collect()
}

/// Agents actuels et supprimés d'un projet, du plus ancien au plus récent.
pub fn history(
    conn: &Connection,
    project_id: i64,
    since: Option<i64>,
) -> Result<Vec<HistoryEntry>, String> {
    let live = crate::agents::list(conn, project_id)?;
    let mut rows = archived(conn, project_id)?;
    let mut snap = snapshot(conn, &live, project_id)?;
    // Un agent encore là a sa ligne de fin de session (écrite à l'arrêt) : elle
    // précise l'issue (arrêté, échec) que la base seule ne devine pas ; le
    // reste vient de l'instantané.
    for e in &mut snap {
        if let Some(r) = rows
            .iter()
            .find(|r| r.agent_id == e.agent_id && r.created_at == e.created_at)
            && matches!(e.outcome.as_str(), "done" | "idle")
            && matches!(r.outcome.as_str(), "stopped" | "failed")
        {
            e.outcome = r.outcome.clone();
        }
    }
    rows.retain(|r| {
        !live
            .iter()
            .any(|a| a.id == r.agent_id && a.created_at * 1000 == r.created_at)
    });
    let mut all = rows;
    all.extend(snap);
    all.sort_by_key(|e| (e.created_at, e.agent_id));
    Ok(filter_since(all, since))
}

#[tauri::command]
pub async fn agent_history(
    app: tauri::AppHandle,
    project_id: i64,
    since: Option<i64>,
) -> Result<Vec<HistoryEntry>, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        history(&conn, project_id, since)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: i64, parent: Option<i64>, created: i64) -> HistoryEntry {
        HistoryEntry {
            agent_id: id,
            project_id: 1,
            name: format!("a{id}"),
            role: None,
            cli_id: None,
            model: None,
            tier: None,
            parent_agent_id: parent,
            review_of: None,
            origin: "manual".into(),
            created_at: created,
            ended_at: None,
            tokens: 0,
            cost_usd: 0.0,
            cost_partial: false,
            outcome: "done".into(),
            archived: false,
        }
    }

    #[test]
    fn le_filtre_garde_les_descendants_de_la_racine() {
        // Racine 1 ancienne avec un enfant récent ; racine 3 récente.
        let all = vec![
            entry(1, None, 10),
            entry(2, Some(1), 500),
            entry(3, None, 400),
        ];
        let kept: Vec<i64> = filter_since(all.clone(), Some(300))
            .iter()
            .map(|e| e.agent_id)
            .collect();
        assert_eq!(kept, vec![3]);
        assert_eq!(filter_since(all, None).len(), 3);
    }

    #[test]
    fn archive_puis_historique() {
        let c = Connection::open_in_memory().unwrap();
        crate::projects::init(&c).unwrap();
        crate::agents::init(&c).unwrap();
        crate::usage::store::init(&c).unwrap();
        init(&c).unwrap();
        init(&c).unwrap(); // migration idempotente
        c.execute(
            "INSERT INTO projects (id, name, path, added_at) VALUES (1, 'p', 'C:/p', 0)",
            [],
        )
        .unwrap();
        for (id, parent) in [(1, None), (2, Some(1)), (3, Some(1))] {
            c.execute(
                "INSERT INTO agents (id, project_id, name, cli_id, branch, base_branch, worktree_path, created_at, parent_agent_id)
                 VALUES (?1, 1, ?2, 'claude', 'b', 'main', ?3, ?4, ?5)",
                params![id, format!("a{id}"), format!("C:/w/{id}"), id * 10, parent],
            )
            .unwrap();
        }
        let gone = crate::agents::get(&c, 3).unwrap();
        archive(&c, &gone);
        c.execute("DELETE FROM agents WHERE id = 3", []).unwrap();
        let h = history(&c, 1, None).unwrap();
        assert_eq!(h.len(), 3);
        let a3 = h.iter().find(|e| e.agent_id == 3).unwrap();
        assert!(a3.archived);
        assert_eq!((a3.origin.as_str(), a3.parent_agent_id), ("mcp", Some(1)));
        assert!(!h.iter().find(|e| e.agent_id == 2).unwrap().archived);
    }

    #[test]
    fn toute_fin_d_agent_ecrit_une_ligne() {
        let c = Connection::open_in_memory().unwrap();
        crate::projects::init(&c).unwrap();
        crate::agents::init(&c).unwrap();
        crate::usage::store::init(&c).unwrap();
        init(&c).unwrap();
        c.execute(
            "INSERT INTO projects (id, name, path, added_at) VALUES (1, 'p', 'C:/p', 0)",
            [],
        )
        .unwrap();
        for (id, parent) in [(1, None), (2, Some(1)), (3, Some(1))] {
            c.execute(
                "INSERT INTO agents (id, project_id, name, cli_id, branch, base_branch, worktree_path, created_at, parent_agent_id)
                 VALUES (?1, 1, ?2, 'claude', 'b', 'main', ?3, ?4, ?5)",
                params![id, format!("a{id}"), format!("C:/w/{id}"), id * 10, parent],
            )
            .unwrap();
        }
        let outcome = |id: i64| -> String {
            c.query_row(
                "SELECT outcome FROM agent_history WHERE agent_id = ?1",
                [id],
                |r| r.get(0),
            )
            .unwrap()
        };
        // Fin par task_done (code 0), arrêt manuel, échec : une ligne chacune.
        record_end(&c, &crate::agents::get(&c, 2).unwrap(), Some(0), false);
        record_end(&c, &crate::agents::get(&c, 3).unwrap(), Some(1), true);
        record_end(&c, &crate::agents::get(&c, 1).unwrap(), Some(2), false);
        assert_eq!(outcome(2), "done");
        assert_eq!(outcome(3), "stopped");
        assert_eq!(outcome(1), "failed");
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM agent_history", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 3);
        // Agents encore là : une seule entrée chacun, issue fidèle, pas archivés.
        let h = history(&c, 1, None).unwrap();
        assert_eq!(h.len(), 3);
        assert!(h.iter().all(|e| !e.archived));
        assert_eq!(
            h.iter().find(|e| e.agent_id == 3).unwrap().outcome,
            "stopped"
        );
        // La suppression ne perd pas l'issue « arrêté ».
        archive(&c, &crate::agents::get(&c, 3).unwrap());
        assert_eq!(outcome(3), "stopped");
    }

    #[test]
    fn id_reutilise_n_ecrase_pas_l_historique() {
        let c = Connection::open_in_memory().unwrap();
        c.pragma_update(None, "foreign_keys", true).unwrap();
        crate::projects::init(&c).unwrap();
        crate::agents::init(&c).unwrap();
        crate::usage::store::init(&c).unwrap();
        init(&c).unwrap();
        c.execute(
            "INSERT INTO projects (id, name, path, added_at) VALUES (1, 'p', 'C:/p', 0)",
            [],
        )
        .unwrap();
        let add = |name: &str, at: i64| {
            c.execute(
                "INSERT INTO agents (id, project_id, name, cli_id, branch, base_branch, worktree_path, created_at)
                 VALUES (7, 1, ?1, 'claude', 'b', 'main', 'C:/w', ?2)",
                params![name, at],
            )
            .unwrap();
            crate::agents::get(&c, 7).unwrap()
        };
        // Un agent d'id 7 est archivé puis supprimé ; un autre reprend l'id 7.
        let first = add("ancien", 100);
        archive(&c, &first);
        c.execute("DELETE FROM agents WHERE id = 7", []).unwrap();
        let second = add("nouveau", 200);
        archive(&c, &second);
        archive(&c, &second);
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM agent_history", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
        let names: Vec<String> = history(&c, 1, None)
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["ancien", "nouveau"]);
    }

    #[test]
    fn migration_de_l_ancien_schema_garde_les_lignes() {
        let c = Connection::open_in_memory().unwrap();
        crate::projects::init(&c).unwrap();
        c.execute(
            "INSERT INTO projects (id, name, path, added_at) VALUES (1, 'p', 'C:/p', 0)",
            [],
        )
        .unwrap();
        c.execute(
            "CREATE TABLE agent_history (
                agent_id INTEGER PRIMARY KEY, project_id INTEGER NOT NULL, name TEXT NOT NULL,
                role TEXT, cli_id TEXT, model TEXT, tier TEXT, parent_agent_id INTEGER,
                review_of INTEGER, origin TEXT NOT NULL, created_at INTEGER NOT NULL,
                ended_at INTEGER NOT NULL, tokens INTEGER NOT NULL, cost_usd REAL NOT NULL,
                cost_partial INTEGER NOT NULL, outcome TEXT NOT NULL)",
            [],
        )
        .unwrap();
        for (id, at) in [(1, 10), (2, 20)] {
            c.execute(
                "INSERT INTO agent_history VALUES (?1, 1, ?2, NULL, NULL, NULL, NULL, NULL, NULL, 'mcp', ?3, ?3, 5, 0.5, 0, 'done')",
                params![id, format!("a{id}"), at],
            )
            .unwrap();
        }
        init(&c).unwrap();
        init(&c).unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM agent_history", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
        let e = archived(&c, 1).unwrap();
        assert_eq!((e[0].name.as_str(), e[1].tokens), ("a1", 5));
    }
}
