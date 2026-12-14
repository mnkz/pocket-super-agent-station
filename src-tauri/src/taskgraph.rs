//! Graphe de tâches avec dépendances (M8.2) : import d'un PRD découpé (spec-kit,
//! Task Master, markdown), puis lancement d'un agent par tâche dès que ses
//! dépendances sont terminées.
//!
//! Choix de dépendances implicites (spec-kit) : sans « depends on » explicite,
//! une tâche dépend de toutes celles de la phase (`## …`) non vide précédente.
//! Les tâches `[P]` d'une même phase restent donc parallèles.

use crate::agents;
use crate::projects::{self, Db};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use tauri::{Emitter, Manager};

pub const TODO: &str = "todo";
pub const RUNNING: &str = "running";
pub const DONE: &str = "done";
pub const FAILED: &str = "failed";
pub const BLOCKED: &str = "blocked";
/// Agent clôturé ou retiré avant la fin : à relancer, pas un échec.
pub const STOPPED: &str = "stopped";

/// Le projet de démonstration ne lance jamais de vraie CLI.
fn is_demo_project(conn: &Connection, project_id: i64) -> bool {
    crate::demo::project_id(conn) == Some(project_id)
}

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

// ---------------------------------------------------------------------------
// Parseurs (purs)

/// Tâche lue dans un fichier, avant enregistrement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskDef {
    pub ext_id: String,
    pub title: String,
    pub detail: String,
    pub deps: Vec<String>,
    pub done: bool,
}

/// `- [ ] reste` / `* [x] reste` : (coché, reste).
fn checkbox(line: &str) -> Option<(bool, &str)> {
    let t = line.trim_start();
    let t = t.strip_prefix("- ").or_else(|| t.strip_prefix("* "))?;
    let t = t.strip_prefix('[')?;
    let mut it = t.chars();
    let mark = it.next()?;
    let t = it.as_str().strip_prefix(']')?;
    match mark {
        ' ' => Some((false, t.trim())),
        'x' | 'X' => Some((true, t.trim())),
        _ => None,
    }
}

fn is_task_id(tok: &str) -> bool {
    let mut c = tok.chars();
    c.next() == Some('T') && tok.len() > 1 && c.all(|x| x.is_ascii_digit())
}

const DEP_MARKERS: &[&str] = &["depends on", "dépend de", "depend de", "dépend des"];

/// Sépare « description (depends on T001, T002) » en (description, dépendances).
fn split_deps(desc: &str) -> (String, Vec<String>) {
    let chars: Vec<char> = desc.chars().collect();
    let lower: Vec<char> = chars
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let mut found: Option<(usize, usize)> = None;
    for m in DEP_MARKERS {
        let mc: Vec<char> = m.chars().collect();
        if let Some(i) = lower.windows(mc.len()).position(|w| w == mc.as_slice())
            && found.is_none_or(|(f, _)| i < f)
        {
            found = Some((i, mc.len()));
        }
    }
    let Some((start, len)) = found else {
        return (desc.trim().to_string(), Vec::new());
    };
    let mut from = start;
    let mut paren = false;
    let mut k = start;
    while k > 0 && chars[k - 1] == ' ' {
        k -= 1;
    }
    if k > 0 && chars[k - 1] == '(' {
        from = k - 1;
        paren = true;
    }
    let body_start = start + len;
    let mut end = chars.len();
    if paren && let Some(p) = chars[body_start..].iter().position(|c| *c == ')') {
        end = body_start + p + 1;
    }
    let body_end = if paren && end > body_start && chars[end - 1] == ')' {
        end - 1
    } else {
        end
    };
    let body: String = chars[body_start..body_end].iter().collect();
    let deps: Vec<String> = body
        .split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_' || c == '.'))
        .map(|t| t.trim_end_matches('.'))
        .filter(|t| !t.is_empty() && t.chars().any(|c| c.is_ascii_digit()))
        .map(str::to_string)
        .collect();
    let before: String = chars[..from].iter().collect();
    let after: String = chars[end..].iter().collect();
    let title = format!("{} {}", before.trim(), after.trim())
        .trim()
        .trim_end_matches([',', ';', '-', ':'])
        .trim()
        .to_string();
    (title, deps)
}

/// spec-kit `tasks.md` : `- [ ] T001 [P] [US1] description (depends on T000)`.
pub fn parse_speckit(text: &str) -> Vec<TaskDef> {
    struct Raw {
        def: TaskDef,
        explicit: bool,
        phase: usize,
    }
    let mut raws: Vec<Raw> = Vec::new();
    let mut phase = 0usize;
    let mut phase_name = String::new();
    for line in text.lines() {
        if let Some(h) = line.strip_prefix("## ") {
            phase += 1;
            phase_name = h.trim().to_string();
            continue;
        }
        let Some((done, rest)) = checkbox(line) else {
            continue;
        };
        let Some((id, mut rest)) = rest.split_once(char::is_whitespace) else {
            continue;
        };
        if !is_task_id(id) {
            continue;
        }
        // Étiquettes `[P]`, `[US1]` entre l'identifiant et la description.
        loop {
            let r = rest.trim_start();
            match r.strip_prefix('[').and_then(|x| x.split_once(']')) {
                Some((_, after)) => rest = after,
                None => {
                    rest = r;
                    break;
                }
            }
        }
        let (title, deps) = split_deps(rest);
        raws.push(Raw {
            explicit: !deps.is_empty(),
            def: TaskDef {
                ext_id: id.to_string(),
                title,
                detail: if phase_name.is_empty() {
                    String::new()
                } else {
                    format!("Phase : {phase_name}")
                },
                deps,
                done,
            },
            phase,
        });
    }
    // Dépendances implicites : toutes les tâches de la phase non vide précédente.
    let mut phases: Vec<usize> = raws.iter().map(|r| r.phase).collect();
    phases.dedup();
    let mut prev: HashMap<usize, Vec<String>> = HashMap::new();
    for (i, p) in phases.iter().enumerate() {
        if i > 0 {
            let before = phases[i - 1];
            prev.insert(
                *p,
                raws.iter()
                    .filter(|r| r.phase == before)
                    .map(|r| r.def.ext_id.clone())
                    .collect(),
            );
        }
    }
    raws.into_iter()
        .map(|mut r| {
            if !r.explicit
                && let Some(p) = prev.get(&r.phase)
            {
                r.def.deps = p.clone();
            }
            r.def
        })
        .collect()
}

fn value_id(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Task Master `tasks.json` : `{"tasks":[…]}` ou forme taguée `{"master":{"tasks":[…]}}`.
pub fn parse_taskmaster(text: &str) -> Result<Vec<TaskDef>, String> {
    let root: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("JSON invalide : {e}"))?;
    let list = if root.get("tasks").is_some_and(|t| t.is_array()) {
        root.get("tasks")
    } else if root.get("master").and_then(|m| m.get("tasks")).is_some() {
        root.get("master").and_then(|m| m.get("tasks"))
    } else {
        root.as_object().and_then(|o| {
            o.values()
                .find(|v| v.get("tasks").is_some_and(|t| t.is_array()))
                .and_then(|v| v.get("tasks"))
        })
    };
    let arr = list
        .and_then(|l| l.as_array())
        .ok_or("Aucune liste « tasks » dans le JSON")?;
    let mut out = Vec::new();
    for (i, t) in arr.iter().enumerate() {
        let id = t
            .get("id")
            .and_then(value_id)
            .ok_or_else(|| format!("Tâche n°{} sans identifiant", i + 1))?;
        let title = t
            .get("title")
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("Tâche {id} sans titre"))?
            .to_string();
        let text_of = |k: &str| {
            t.get(k)
                .and_then(|x| x.as_str())
                .map(str::trim)
                .unwrap_or("")
                .to_string()
        };
        let (desc, details) = (text_of("description"), text_of("details"));
        let detail = match (desc.is_empty(), details.is_empty()) {
            (true, true) => String::new(),
            (false, true) => desc,
            (true, false) => details,
            (false, false) => format!("{desc}\n\n{details}"),
        };
        let deps = t
            .get("dependencies")
            .and_then(|d| d.as_array())
            .map(|a| a.iter().filter_map(value_id).collect())
            .unwrap_or_default();
        let status = t.get("status").and_then(|s| s.as_str()).unwrap_or("");
        out.push(TaskDef {
            ext_id: id,
            title,
            detail,
            deps,
            done: matches!(status, "done" | "completed"),
        });
    }
    Ok(out)
}

/// Markdown générique : cases à cocher, sans dépendances (identifiants 1, 2, 3…).
pub fn parse_markdown(text: &str) -> Vec<TaskDef> {
    text.lines()
        .filter_map(checkbox)
        .filter(|(_, t)| !t.is_empty())
        .enumerate()
        .map(|(i, (done, t))| TaskDef {
            ext_id: (i + 1).to_string(),
            title: t.to_string(),
            detail: String::new(),
            deps: Vec::new(),
            done,
        })
        .collect()
}

/// Détecte le format : JSON → Task Master ; cases avec identifiants `T001` →
/// spec-kit ; sinon markdown générique.
pub fn parse_auto(path: &str, text: &str) -> Result<Vec<TaskDef>, String> {
    let defs = if path.to_lowercase().ends_with(".json") || text.trim_start().starts_with('{') {
        parse_taskmaster(text)?
    } else {
        let s = parse_speckit(text);
        if s.is_empty() {
            parse_markdown(text)
        } else {
            s
        }
    };
    if defs.is_empty() {
        return Err("Aucune tâche trouvée dans le fichier".into());
    }
    Ok(defs)
}

// ---------------------------------------------------------------------------
// Validation et niveaux

/// Cycle dans les dépendances, sous la forme `A → B → A`.
fn find_cycle(defs: &[TaskDef]) -> Option<Vec<String>> {
    let idx: HashMap<&str, usize> = defs
        .iter()
        .enumerate()
        .map(|(i, d)| (d.ext_id.as_str(), i))
        .collect();
    // 0 = pas vu, 1 = en cours, 2 = fini
    let mut color = vec![0u8; defs.len()];
    fn visit(
        i: usize,
        defs: &[TaskDef],
        idx: &HashMap<&str, usize>,
        color: &mut [u8],
        stack: &mut Vec<usize>,
    ) -> Option<Vec<String>> {
        color[i] = 1;
        stack.push(i);
        for d in &defs[i].deps {
            let Some(&j) = idx.get(d.as_str()) else {
                continue;
            };
            if color[j] == 1 {
                let from = stack.iter().position(|x| *x == j).unwrap_or(0);
                let mut path: Vec<String> = stack[from..]
                    .iter()
                    .map(|k| defs[*k].ext_id.clone())
                    .collect();
                path.push(defs[j].ext_id.clone());
                return Some(path);
            }
            if color[j] == 0
                && let Some(c) = visit(j, defs, idx, color, stack)
            {
                return Some(c);
            }
        }
        stack.pop();
        color[i] = 2;
        None
    }
    for i in 0..defs.len() {
        if color[i] == 0
            && let Some(c) = visit(i, defs, &idx, &mut color, &mut Vec::new())
        {
            return Some(c);
        }
    }
    None
}

/// Identifiants uniques, dépendances connues, pas de cycle.
pub fn validate(defs: &[TaskDef]) -> Result<(), String> {
    let mut seen = HashSet::new();
    for d in defs {
        if !seen.insert(d.ext_id.as_str()) {
            return Err(format!("Identifiant en double : {}", d.ext_id));
        }
    }
    let unknown: Vec<String> = defs
        .iter()
        .flat_map(|d| {
            d.deps
                .iter()
                .filter(|x| !seen.contains(x.as_str()))
                .map(|x| format!("{} dépend de {x}", d.ext_id))
                .collect::<Vec<_>>()
        })
        .collect();
    if !unknown.is_empty() {
        return Err(format!("Dépendance inconnue : {}", unknown.join(" ; ")));
    }
    if let Some(c) = find_cycle(defs) {
        return Err(format!("Cycle de dépendances : {}", c.join(" → ")));
    }
    Ok(())
}

/// Niveau topologique de chaque tâche (0 = sans dépendance), dans l'ordre d'entrée.
pub fn levels(ids: &[String], deps: &[Vec<String>]) -> Vec<usize> {
    let idx: HashMap<&str, usize> = ids
        .iter()
        .enumerate()
        .map(|(i, d)| (d.as_str(), i))
        .collect();
    let mut lv = vec![0usize; ids.len()];
    // Relaxation bornée : un graphe valide converge en `n` passes.
    for _ in 0..=ids.len() {
        let mut changed = false;
        for (i, ds) in deps.iter().enumerate() {
            let want = ds
                .iter()
                .filter_map(|d| idx.get(d.as_str()))
                .map(|j| lv[*j] + 1)
                .max()
                .unwrap_or(0);
            if want > lv[i] && want <= ids.len() {
                lv[i] = want;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    lv
}

// ---------------------------------------------------------------------------
// Base de données

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TaskItem {
    pub id: i64,
    pub project_id: i64,
    pub ext_id: String,
    pub title: String,
    pub detail: String,
    pub deps: Vec<String>,
    pub status: String,
    pub agent_id: Option<i64>,
    pub tier: Option<String>,
    pub level: usize,
    /// Nom de l'agent qui a fait (ou fait) la tâche, gardé après le retrait de l'agent.
    pub agent_name: Option<String>,
    /// Coût (USD) de l'agent de la tâche, 0 si inconnu.
    pub cost_usd: f64,
    /// Durée de la tâche (secondes) : de son lancement à sa fin, ou jusqu'à maintenant.
    pub duration_secs: Option<i64>,
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub fn init(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS task_items (
            id INTEGER PRIMARY KEY,
            project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            ext_id TEXT NOT NULL,
            title TEXT NOT NULL,
            detail TEXT NOT NULL DEFAULT '',
            deps TEXT NOT NULL DEFAULT '[]',
            status TEXT NOT NULL DEFAULT 'todo',
            agent_id INTEGER,
            tier TEXT
        )",
        [],
    )
    .map_err(db_err)?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS task_settings (
            project_id INTEGER PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
            auto INTEGER NOT NULL DEFAULT 0
        )",
        [],
    )
    .map_err(db_err)?;
    for (col, ty) in [
        ("profile", "TEXT"),
        ("tier_hint", "TEXT"),
        ("owner", "INTEGER"),
        // Étapes de recette (`recipes.rs`) : les lignes avec `recipe_run_id` ne font
        // jamais partie du graphe de tâches ordinaire.
        ("kind", "TEXT"),
        ("check_cmd", "TEXT"),
        ("retries", "INTEGER NOT NULL DEFAULT 1"),
        ("attempts", "INTEGER NOT NULL DEFAULT 0"),
        ("of_ref", "TEXT NOT NULL DEFAULT '[]'"),
        ("recipe_run_id", "INTEGER"),
        ("last_output", "TEXT NOT NULL DEFAULT ''"),
        ("phase", "TEXT NOT NULL DEFAULT ''"),
        ("cost_usd", "REAL NOT NULL DEFAULT 0"),
        // Qui a fait la tâche (survit au retrait de l'agent) et quand.
        ("agent_name", "TEXT"),
        ("started_at", "INTEGER"),
        ("ended_at", "INTEGER"),
    ] {
        let has: bool = conn
            .query_row(
                "SELECT 1 FROM pragma_table_info('task_items') WHERE name = ?1",
                params![col],
                |_| Ok(true),
            )
            .optional()
            .map_err(db_err)?
            .unwrap_or(false);
        if !has {
            conn.execute(&format!("ALTER TABLE task_items ADD COLUMN {col} {ty}"), [])
                .map_err(db_err)?;
        }
    }
    Ok(())
}

/// Tâches du projet avec leur niveau, triées par niveau puis par ordre d'import.
pub fn list(conn: &Connection, project_id: i64) -> Result<Vec<TaskItem>, String> {
    // Un agent supprimé à la main ne finira jamais : sa tâche est arrêtée, à relancer
    // (sans agent encore = réservée par un lancement en cours, on n'y touche pas).
    let orphaned = conn
        .execute(
            "UPDATE task_items SET status = 'stopped', agent_id = NULL
             WHERE project_id = ?1 AND status = 'running' AND recipe_run_id IS NULL
               AND agent_id IS NOT NULL AND agent_id NOT IN (SELECT id FROM agents)",
            params![project_id],
        )
        .map_err(db_err)?;
    if orphaned > 0 {
        recompute_blocked(conn, project_id)?;
    }
    let mut stmt = conn
        .prepare(
            "SELECT id, project_id, ext_id, title, detail, deps, status, agent_id, tier,
                    agent_name, cost_usd, started_at, ended_at
             FROM task_items WHERE project_id = ?1 AND recipe_run_id IS NULL ORDER BY id",
        )
        .map_err(db_err)?;
    let mut items = stmt
        .query_map(params![project_id], |r| {
            let deps: String = r.get(5)?;
            let started: Option<i64> = r.get(11)?;
            let ended: Option<i64> = r.get(12)?;
            Ok(TaskItem {
                id: r.get(0)?,
                project_id: r.get(1)?,
                ext_id: r.get(2)?,
                title: r.get(3)?,
                detail: r.get(4)?,
                deps: serde_json::from_str(&deps).unwrap_or_default(),
                status: r.get(6)?,
                agent_id: r.get(7)?,
                tier: r.get(8)?,
                level: 0,
                agent_name: r.get(9)?,
                cost_usd: r.get(10)?,
                duration_secs: started.map(|s| (ended.unwrap_or_else(now_secs) - s).max(0)),
            })
        })
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?;
    // Tâches faites avant que le nom soit gardé : l'historique des agents le connaît.
    for t in items.iter_mut().filter(|t| t.agent_name.is_none()) {
        if let Some(a) = t.agent_id {
            t.agent_name = conn
                .query_row(
                    "SELECT name FROM agent_history WHERE agent_id = ?1 LIMIT 1",
                    params![a],
                    |r| r.get(0),
                )
                .ok();
        }
    }
    let ids: Vec<String> = items.iter().map(|t| t.ext_id.clone()).collect();
    let deps: Vec<Vec<String>> = items.iter().map(|t| t.deps.clone()).collect();
    for (t, l) in items.iter_mut().zip(levels(&ids, &deps)) {
        t.level = l;
    }
    items.sort_by_key(|t| (t.level, t.id));
    Ok(items)
}

pub fn get(conn: &Connection, task_id: i64) -> Result<TaskItem, String> {
    let project_id: i64 = conn
        .query_row(
            "SELECT project_id FROM task_items WHERE id = ?1",
            params![task_id],
            |r| r.get(0),
        )
        .map_err(|_| "Tâche introuvable".to_string())?;
    list(conn, project_id)?
        .into_iter()
        .find(|t| t.id == task_id)
        .ok_or_else(|| "Tâche introuvable".to_string())
}

pub fn is_auto(conn: &Connection, project_id: i64) -> bool {
    conn.query_row(
        "SELECT auto FROM task_settings WHERE project_id = ?1",
        params![project_id],
        |r| r.get::<_, i64>(0),
    )
    .map(|v| v != 0)
    .unwrap_or(false)
}

pub fn set_auto(conn: &Connection, project_id: i64, on: bool) -> Result<(), String> {
    conn.execute(
        "INSERT INTO task_settings (project_id, auto) VALUES (?1, ?2)
         ON CONFLICT(project_id) DO UPDATE SET auto = excluded.auto",
        params![project_id, on as i64],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Enregistre les tâches. Un graphe existant n'est remplacé que si `replace`.
pub fn import(
    conn: &Connection,
    project_id: i64,
    defs: &[TaskDef],
    replace: bool,
) -> Result<(), String> {
    validate(defs)?;
    let existing: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM task_items WHERE project_id = ?1 AND recipe_run_id IS NULL",
            params![project_id],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    if existing > 0 && !replace {
        return Err("Un graphe de tâches existe déjà pour ce projet".into());
    }
    conn.execute(
        "DELETE FROM task_items WHERE project_id = ?1 AND recipe_run_id IS NULL",
        params![project_id],
    )
    .map_err(db_err)?;
    for d in defs {
        conn.execute(
            "INSERT INTO task_items (project_id, ext_id, title, detail, deps, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                project_id,
                d.ext_id,
                d.title,
                d.detail,
                serde_json::to_string(&d.deps).unwrap_or_else(|_| "[]".into()),
                if d.done { DONE } else { TODO }
            ],
        )
        .map_err(db_err)?;
    }
    // Un nouveau plan démarre seul, sauf si l'utilisateur a mis ce projet en pause.
    conn.execute(
        "INSERT OR IGNORE INTO task_settings (project_id, auto) VALUES (?1, 1)",
        params![project_id],
    )
    .map_err(db_err)?;
    recompute_blocked(conn, project_id)
}

pub fn clear(conn: &Connection, project_id: i64) -> Result<(), String> {
    conn.execute(
        "DELETE FROM task_items WHERE project_id = ?1 AND recipe_run_id IS NULL",
        params![project_id],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Tâches à lancer : à faire, toutes dépendances terminées.
pub fn ready_ids(tasks: &[TaskItem]) -> Vec<i64> {
    let done: HashSet<&str> = tasks
        .iter()
        .filter(|t| t.status == DONE)
        .map(|t| t.ext_id.as_str())
        .collect();
    tasks
        .iter()
        .filter(|t| t.status == TODO && t.deps.iter().all(|d| done.contains(d.as_str())))
        .map(|t| t.id)
        .collect()
}

/// Tâches (à faire ou déjà bloquées) qui doivent être `blocked` : l'une de
/// leurs dépendances, directe ou non, a échoué.
pub fn blocked_ids(tasks: &[TaskItem]) -> HashSet<i64> {
    let mut bad: HashSet<&str> = tasks
        .iter()
        .filter(|t| t.status == FAILED || t.status == STOPPED)
        .map(|t| t.ext_id.as_str())
        .collect();
    let mut blocked: HashSet<i64> = HashSet::new();
    loop {
        let mut changed = false;
        for t in tasks {
            if (t.status == TODO || t.status == BLOCKED)
                && !blocked.contains(&t.id)
                && t.deps.iter().any(|d| bad.contains(d.as_str()))
            {
                blocked.insert(t.id);
                bad.insert(t.ext_id.as_str());
                changed = true;
            }
        }
        if !changed {
            return blocked;
        }
    }
}

/// Remet à jour `todo` / `blocked` d'après les échecs (idempotent).
pub fn recompute_blocked(conn: &Connection, project_id: i64) -> Result<(), String> {
    let tasks = list_raw(conn, project_id)?;
    let blocked = blocked_ids(&tasks);
    for t in &tasks {
        if t.status != TODO && t.status != BLOCKED {
            continue;
        }
        let want = if blocked.contains(&t.id) {
            BLOCKED
        } else {
            TODO
        };
        if want != t.status {
            conn.execute(
                "UPDATE task_items SET status = ?1 WHERE id = ?2",
                params![want, t.id],
            )
            .map_err(db_err)?;
        }
    }
    Ok(())
}

/// Comme `list` sans la réparation des orphelins (évite la récursion).
fn list_raw(conn: &Connection, project_id: i64) -> Result<Vec<TaskItem>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, ext_id, deps, status FROM task_items
             WHERE project_id = ?1 AND recipe_run_id IS NULL ORDER BY id",
        )
        .map_err(db_err)?;
    stmt.query_map(params![project_id], |r| {
        let deps: String = r.get(2)?;
        Ok(TaskItem {
            id: r.get(0)?,
            project_id,
            ext_id: r.get(1)?,
            title: String::new(),
            detail: String::new(),
            deps: serde_json::from_str(&deps).unwrap_or_default(),
            status: r.get(3)?,
            agent_id: None,
            tier: None,
            level: 0,
            agent_name: None,
            cost_usd: 0.0,
            duration_secs: None,
        })
    })
    .map_err(db_err)?
    .collect::<Result<Vec<_>, _>>()
    .map_err(db_err)
}

/// Fin de la session d'une tâche : `done` (sortie 0 non demandée) ou `failed`,
/// puis blocage des dépendants. Renvoie le projet et le succès.
pub fn finish_task(conn: &Connection, task_id: i64, ok: bool) -> Result<(i64, bool), String> {
    let project_id: i64 = conn
        .query_row(
            "SELECT project_id FROM task_items WHERE id = ?1",
            params![task_id],
            |r| r.get(0),
        )
        .map_err(|_| "Tâche introuvable".to_string())?;
    conn.execute(
        "UPDATE task_items SET status = ?1, ended_at = ?3 WHERE id = ?2 AND status = 'running'",
        params![if ok { DONE } else { FAILED }, task_id, now_secs()],
    )
    .map_err(db_err)?;
    // Qui a fait la tâche et ce qu'elle a coûté : gardé même si l'agent est retiré ensuite.
    let agent: Option<i64> = conn
        .query_row(
            "SELECT agent_id FROM task_items WHERE id = ?1",
            params![task_id],
            |r| r.get(0),
        )
        .ok()
        .flatten();
    if let Some(a) = agent.and_then(|a| agents::get(conn, a).ok()) {
        let cost = crate::history::agent_cost(conn, &a);
        let _ = conn.execute(
            "UPDATE task_items SET agent_name = ?1, cost_usd = ?2 WHERE id = ?3",
            params![a.name, cost, task_id],
        );
    }
    recompute_blocked(conn, project_id)?;
    Ok((project_id, ok))
}

/// Relance une tâche échouée ou bloquée : elle repasse à `todo` et ses
/// dépendants, si plus rien n'est en échec, sont débloqués.
pub fn retry(conn: &Connection, task_id: i64) -> Result<i64, String> {
    let t = get(conn, task_id)?;
    if t.status != FAILED && t.status != BLOCKED && t.status != STOPPED {
        return Err("Seule une tâche échouée ou bloquée peut être relancée".into());
    }
    conn.execute(
        "UPDATE task_items SET status = 'todo', agent_id = NULL, tier = NULL, agent_name = NULL,
                started_at = NULL, ended_at = NULL, cost_usd = 0 WHERE id = ?1",
        params![task_id],
    )
    .map_err(db_err)?;
    recompute_blocked(conn, t.project_id)?;
    Ok(t.project_id)
}

// ---------------------------------------------------------------------------
// Modification du plan (avant ou pendant l'exécution)

fn defs_of(tasks: &[TaskItem]) -> Vec<TaskDef> {
    tasks
        .iter()
        .map(|t| TaskDef {
            ext_id: t.ext_id.clone(),
            title: t.title.clone(),
            detail: t.detail.clone(),
            deps: t.deps.clone(),
            done: false,
        })
        .collect()
}

fn dedup(deps: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for d in deps {
        let d = d.trim();
        if !d.is_empty() && !out.iter().any(|x| x == d) {
            out.push(d.to_string());
        }
    }
    out
}

fn save_deps(conn: &Connection, id: i64, deps: &[String]) -> Result<(), String> {
    conn.execute(
        "UPDATE task_items SET deps = ?1 WHERE id = ?2",
        params![
            serde_json::to_string(deps).unwrap_or_else(|_| "[]".into()),
            id
        ],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Ajoute une tâche au plan : identifiant `T<n>` libre, mêmes validations que
/// l'import (dépendances connues, pas de cycle). Renvoie la tâche créée.
pub fn add_task(
    conn: &Connection,
    project_id: i64,
    title: &str,
    detail: &str,
    deps: &[String],
) -> Result<TaskItem, String> {
    let title = title.trim();
    if title.is_empty() {
        return Err("Le titre de la tâche est vide".into());
    }
    let tasks = list(conn, project_id)?;
    if tasks.len() >= MAX_PLAN_TASKS {
        return Err(format!("Plan trop long (max {MAX_PLAN_TASKS} tâches)"));
    }
    let mut n = tasks.len() + 1;
    let ext_id = loop {
        let id = format!("T{n}");
        if !tasks.iter().any(|t| t.ext_id == id) {
            break id;
        }
        n += 1;
    };
    let deps = dedup(deps);
    let mut defs = defs_of(&tasks);
    defs.push(TaskDef {
        ext_id: ext_id.clone(),
        title: title.to_string(),
        detail: detail.trim().to_string(),
        deps: deps.clone(),
        done: false,
    });
    validate(&defs)?;
    conn.execute(
        "INSERT INTO task_items (project_id, ext_id, title, detail, deps, status)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            project_id,
            ext_id,
            title,
            detail.trim(),
            serde_json::to_string(&deps).unwrap_or_else(|_| "[]".into()),
            TODO
        ],
    )
    .map_err(db_err)?;
    recompute_blocked(conn, project_id)?;
    list(conn, project_id)?
        .into_iter()
        .find(|t| t.ext_id == ext_id)
        .ok_or_else(|| "Tâche introuvable".to_string())
}

/// Retire une tâche (pas une tâche en cours) ; les tâches qui en dépendaient
/// n'attendent plus rien d'elle. Renvoie le projet.
pub fn delete_task(conn: &Connection, task_id: i64) -> Result<i64, String> {
    let t = get(conn, task_id)?;
    if t.status == RUNNING {
        return Err(
            "Une tâche en cours ne peut pas être supprimée : arrête son agent d'abord".into(),
        );
    }
    conn.execute("DELETE FROM task_items WHERE id = ?1", params![task_id])
        .map_err(db_err)?;
    for o in list(conn, t.project_id)? {
        if o.deps.contains(&t.ext_id) {
            let rest: Vec<String> = o.deps.iter().filter(|d| **d != t.ext_id).cloned().collect();
            save_deps(conn, o.id, &rest)?;
        }
    }
    recompute_blocked(conn, t.project_id)?;
    Ok(t.project_id)
}

/// Remplace les dépendances d'une tâche pas encore commencée (cycles refusés).
pub fn set_deps(conn: &Connection, task_id: i64, deps: &[String]) -> Result<i64, String> {
    let t = get(conn, task_id)?;
    if t.status == RUNNING || t.status == DONE {
        return Err("Les dépendances d'une tâche en cours ou terminée ne changent plus".into());
    }
    let deps = dedup(deps);
    let mut defs = defs_of(&list(conn, t.project_id)?);
    if let Some(d) = defs.iter_mut().find(|d| d.ext_id == t.ext_id) {
        d.deps = deps.clone();
    }
    validate(&defs)?;
    save_deps(conn, task_id, &deps)?;
    recompute_blocked(conn, t.project_id)?;
    Ok(t.project_id)
}

/// Change le titre et la consigne d'une tâche pas encore terminée.
pub fn edit_task(
    conn: &Connection,
    task_id: i64,
    title: &str,
    detail: &str,
) -> Result<i64, String> {
    let t = get(conn, task_id)?;
    if title.trim().is_empty() {
        return Err("Le titre de la tâche est vide".into());
    }
    if t.status == RUNNING || t.status == DONE {
        return Err("Une tâche en cours ou terminée ne se modifie plus".into());
    }
    conn.execute(
        "UPDATE task_items SET title = ?1, detail = ?2 WHERE id = ?3",
        params![title.trim(), detail.trim(), task_id],
    )
    .map_err(db_err)?;
    Ok(t.project_id)
}

/// Passe une tâche : elle est marquée faite sans agent (travail fait à la main
/// ou par l'orchestrateur) et ses dépendants se débloquent.
pub fn skip_task(conn: &Connection, task_id: i64) -> Result<i64, String> {
    let t = get(conn, task_id)?;
    if t.status == RUNNING || t.status == DONE {
        return Err("Seule une tâche à faire, bloquée ou échouée peut être passée".into());
    }
    conn.execute(
        "UPDATE task_items SET status = 'done', agent_id = NULL, agent_name = NULL, tier = NULL,
                ended_at = ?1 WHERE id = ?2",
        params![now_secs(), task_id],
    )
    .map_err(db_err)?;
    recompute_blocked(conn, t.project_id)?;
    Ok(t.project_id)
}

/// Une tâche d'un plan soumis par l'orchestrateur (outil `submit_plan`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanTask {
    pub ext_id: String,
    pub title: String,
    pub brief: String,
    pub deps: Vec<String>,
    /// `light|standard|heavy` : niveau de modèle voulu.
    pub tier: Option<String>,
    /// Nom du profil d'agent qui exécutera la tâche (déjà résolu).
    pub profile: Option<String>,
}

/// Plafond de tâches d'un plan.
pub const MAX_PLAN_TASKS: usize = 40;

/// Importe un plan de l'orchestrateur `owner` dans le graphe du projet : mêmes
/// validations que l'import de fichier (`validate`), plus profil, niveau et
/// auteur gardés pour le lancement. Renvoie les identifiants prêts à lancer.
pub fn submit_plan(
    conn: &Connection,
    project_id: i64,
    owner: i64,
    tasks: &[PlanTask],
    replace: bool,
) -> Result<Vec<String>, String> {
    if tasks.is_empty() {
        return Err("Le plan est vide".into());
    }
    if tasks.len() > MAX_PLAN_TASKS {
        return Err(format!("Plan trop long (max {MAX_PLAN_TASKS} tâches)"));
    }
    let defs: Vec<TaskDef> = tasks
        .iter()
        .map(|t| TaskDef {
            ext_id: t.ext_id.clone(),
            title: t.title.clone(),
            detail: t.brief.clone(),
            deps: t.deps.clone(),
            done: false,
        })
        .collect();
    import(conn, project_id, &defs, replace)?;
    for t in tasks {
        conn.execute(
            "UPDATE task_items SET profile = ?1, tier_hint = ?2, owner = ?3
             WHERE project_id = ?4 AND ext_id = ?5",
            params![t.profile, t.tier, owner, project_id, t.ext_id],
        )
        .map_err(db_err)?;
    }
    let all = list(conn, project_id)?;
    let ready = ready_ids(&all);
    Ok(all
        .iter()
        .filter(|t| ready.contains(&t.id))
        .map(|t| t.ext_id.clone())
        .collect())
}

/// (profil, niveau voulu, orchestrateur auteur) d'une tâche.
pub fn hints(conn: &Connection, task_id: i64) -> (Option<String>, Option<String>, Option<i64>) {
    conn.query_row(
        "SELECT profile, tier_hint, owner FROM task_items WHERE id = ?1",
        params![task_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .unwrap_or((None, None, None))
}

/// `spawn_agent` cite une tâche du plan : elle passe `running` avec son agent
/// pour que la fin de l'agent la marque `done` ou `failed`. Une tâche absente,
/// déjà prise ou aux dépendances inachevées est refusée.
pub fn claim(
    conn: &Connection,
    project_id: i64,
    ext_id: &str,
    agent_id: i64,
) -> Result<i64, String> {
    let tasks = list(conn, project_id)?;
    let t = tasks
        .iter()
        .find(|t| t.ext_id == ext_id)
        .ok_or_else(|| format!("Tâche inconnue : {ext_id}"))?;
    if t.status != TODO {
        return Err(format!("La tâche {ext_id} est déjà {}", t.status));
    }
    if !ready_ids(&tasks).contains(&t.id) {
        return Err(format!(
            "La tâche {ext_id} attend ses dépendances ({})",
            t.deps.join(", ")
        ));
    }
    set_status(conn, t.id, RUNNING, Some(agent_id), None)?;
    Ok(t.id)
}

/// Annule `claim` (le lancement de l'agent a échoué).
pub fn unclaim(conn: &Connection, task_id: i64) {
    let _ = set_status(conn, task_id, TODO, None, None);
}

/// Brief envoyé à l'agent : sa tâche seulement, les titres des dépendances
/// terminées, jamais le PRD entier. `deps` = (id, titre, branche de l'agent).
pub fn build_brief(task: &TaskItem, deps: &[(String, String, Option<String>)]) -> String {
    let mut out = format!("Tâche {} : {}\n", task.ext_id, task.title);
    if !task.detail.trim().is_empty() {
        out.push_str(&format!("\n{}\n", task.detail.trim()));
    }
    if !deps.is_empty() {
        out.push_str("\nTâches déjà terminées dont celle-ci dépend :\n");
        for (id, title, _) in deps {
            out.push_str(&format!("- {id} : {title}\n"));
        }
        let branches: Vec<&str> = deps.iter().filter_map(|d| d.2.as_deref()).collect();
        if branches.len() > 1 {
            out.push_str(&format!(
                "Leur travail est sur les branches {} : fais `git merge` de chacune avant de commencer.\n",
                branches.join(", ")
            ));
        }
    }
    out.push_str("\nNe traite que cette tâche.");
    out
}

// ---------------------------------------------------------------------------
// Lancement

/// Un seul lancement groupé à la fois (évite de démarrer deux fois une tâche).
static LAUNCH: Mutex<()> = Mutex::new(());

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchReport {
    pub launched: Vec<String>,
    /// La limite `maxAgents` du projet a empêché de lancer toutes les tâches prêtes.
    pub limit_reached: bool,
    pub errors: Vec<String>,
}

fn changed(app: &tauri::AppHandle, project_id: i64) {
    let _ = app.emit("taskgraph-changed", project_id);
    let _ = app.emit("sessions-changed", ());
}

fn set_status(
    conn: &Connection,
    id: i64,
    status: &str,
    agent: Option<i64>,
    tier: Option<&str>,
) -> Result<(), String> {
    conn.execute(
        "UPDATE task_items SET status = ?1, agent_id = ?2, tier = ?3 WHERE id = ?4",
        params![status, agent, tier, id],
    )
    .map_err(db_err)?;
    if let (RUNNING, Some(a)) = (status, agent) {
        // Début de la tâche et nom de son agent, pour la durée et la trace.
        conn.execute(
            "UPDATE task_items SET started_at = ?1, ended_at = NULL,
                    agent_name = (SELECT name FROM agents WHERE id = ?2) WHERE id = ?3",
            params![now_secs(), a, id],
        )
        .map_err(db_err)?;
    }
    Ok(())
}

/// L'agent va être retiré : son nom reste sur ses tâches du graphe.
pub fn remember_agent(conn: &Connection, agent: &agents::Agent) {
    let _ = conn.execute(
        "UPDATE task_items SET agent_name = COALESCE(agent_name, ?1)
         WHERE agent_id = ?2 AND recipe_run_id IS NULL",
        params![agent.name, agent.id],
    );
}

/// Lance les tâches prêtes, dans la limite de `maxAgents`.
pub fn launch_ready(app: &tauri::AppHandle, project_id: i64) -> Result<LaunchReport, String> {
    launch_filtered(app, project_id, None, None)
}

/// Comme `launch_ready`. `only` : seules ces tâches (file de nuit, CLI imposée
/// par `cli`) ; sans `only`, les tâches réservées par une nuit programmée sont écartées.
pub fn launch_filtered(
    app: &tauri::AppHandle,
    project_id: i64,
    only: Option<&HashSet<i64>>,
    cli: Option<&str>,
) -> Result<LaunchReport, String> {
    let _guard = LAUNCH.lock().map_err(|e| e.to_string())?;
    let db = app.state::<Db>();
    let demo = {
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        is_demo_project(&conn, project_id)
    };
    if demo {
        return Ok(LaunchReport::default());
    }
    let root = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("worktrees");
    let mut report = LaunchReport::default();
    let (tasks, profiles) = {
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        (list(&conn, project_id)?, crate::profiles::list(&conn)?)
    };
    let default_profile = profiles
        .iter()
        .find(|p| p.role == crate::profiles::Role::Dev)
        .or_else(|| {
            profiles
                .iter()
                .find(|p| p.role != crate::profiles::Role::Orchestrator)
        })
        .cloned()
        .ok_or("Aucun profil d'agent disponible")?;
    let reserved = if only.is_none() {
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        crate::night::reserved_ids(&conn, project_id)
    } else {
        HashSet::new()
    };
    for id in ready_ids(&tasks) {
        if only.is_some_and(|o| !o.contains(&id)) || reserved.contains(&id) {
            continue;
        }
        let Some(task) = tasks.iter().find(|t| t.id == id) else {
            continue;
        };
        let (wanted, tier_hint, owner) = {
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            if crate::station::check_agent_limit(&conn, project_id).is_err() {
                report.limit_reached = true;
                break;
            }
            // Réservation avant le lancement : la tâche n'est plus « prête ».
            set_status(&conn, id, RUNNING, None, None)?;
            hints(&conn, id)
        };
        // Profil voulu par le plan (s'il existe encore et n'est pas un orchestrateur).
        let mut profile = wanted
            .and_then(|w| {
                profiles
                    .iter()
                    .find(|p| {
                        p.role != crate::profiles::Role::Orchestrator
                            && p.name.eq_ignore_ascii_case(&w)
                    })
                    .cloned()
            })
            .unwrap_or_else(|| default_profile.clone());
        if let Some(c) = cli {
            profile.cli_id = c.to_string();
        }
        let extra = LaunchHints {
            tier: tier_hint.as_deref().and_then(crate::routing::Tier::parse),
            owner,
        };
        match launch_one(app, &root, &profile, task, &tasks, &extra) {
            Ok((agent, tier)) => {
                let conn = db.0.lock().map_err(|e| e.to_string())?;
                set_status(&conn, id, RUNNING, Some(agent), tier.as_deref())?;
                report.launched.push(task.ext_id.clone());
            }
            Err(e) => {
                let conn = db.0.lock().map_err(|e| e.to_string())?;
                set_status(&conn, id, FAILED, None, None)?;
                recompute_blocked(&conn, project_id)?;
                report.errors.push(format!("{} : {e}", task.ext_id));
            }
        }
    }
    changed(app, project_id);
    Ok(report)
}

/// Précisions d'un plan de l'orchestrateur pour le lancement d'une tâche.
pub(crate) struct LaunchHints {
    pub tier: Option<crate::routing::Tier>,
    pub owner: Option<i64>,
}

/// Crée l'agent de la tâche et démarre sa CLI. Renvoie (agent, niveau).
pub(crate) fn launch_one(
    app: &tauri::AppHandle,
    root: &Path,
    profile: &crate::profiles::Profile,
    task: &TaskItem,
    all: &[TaskItem],
    extra: &LaunchHints,
) -> Result<(i64, Option<String>), String> {
    let db = app.state::<Db>();
    let demo = {
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        is_demo_project(&conn, task.project_id)
    };
    if demo {
        return Err("Le projet de démonstration ne lance pas de vraie CLI".into());
    }
    // Dépendances terminées : titre et branche de leur agent.
    let deps: Vec<(String, String, Option<String>, Option<String>)> = {
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        task.deps
            .iter()
            .filter_map(|d| all.iter().find(|t| &t.ext_id == d))
            .map(|t| {
                let ag = t.agent_id.and_then(|a| agents::get(&conn, a).ok());
                (
                    t.ext_id.clone(),
                    t.title.clone(),
                    ag.as_ref().map(|a| a.branch.clone()),
                    ag.map(|a| a.worktree_path),
                )
            })
            .collect()
    };
    // Une seule dépendance avec un agent : on part de son travail.
    let with_work: Vec<&(String, String, Option<String>, Option<String>)> =
        deps.iter().filter(|d| d.2.is_some()).collect();
    let start = match with_work.as_slice() {
        [one] if task.deps.len() == 1 => one
            .3
            .as_deref()
            .and_then(|wt| crate::git::snapshot_commit(Path::new(wt)).ok()),
        _ => None,
    };
    let brief_deps: Vec<(String, String, Option<String>)> = deps
        .iter()
        .map(|d| {
            (
                d.0.clone(),
                d.1.clone(),
                if start.is_some() { None } else { d.2.clone() },
            )
        })
        .collect();
    let mut brief = build_brief(task, &brief_deps);
    if let Ok(conn) = db.0.lock() {
        brief.push_str(&crate::spec::task_addendum(&conn, task.project_id));
    }
    let name: String = format!("{} {}", task.ext_id, task.title)
        .chars()
        .take(48)
        .collect();
    let mut agent = agents::create_from(
        &db.0,
        root,
        task.project_id,
        &name,
        Some(&profile.cli_id),
        Some(profile.id),
        start.as_deref(),
        None,
    )?;
    let mut tier = None;
    if crate::routing::is_auto(profile.model.as_deref()) {
        let text = format!("{}\n{}", task.title, task.detail);
        let t = extra
            .tier
            .unwrap_or_else(|| crate::routing::classify(&text));
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let t = crate::visual_quality::tier_for(&conn, task.project_id, profile.role, t, &text);
        if let Err(e) = agents::set_tier(&conn, &mut agent, t) {
            drop(conn);
            let _ = agents::remove(&db.0, agent.id, true);
            return Err(e);
        }
        tier = Some(t.as_str().to_string());
    }
    app.state::<crate::terminal::Terminals>()
        .mark_auto(agent.id);
    // Plan de l'orchestrateur : l'agent lui est rattaché (suivi dans le chat, avis de fin).
    if let Some(owner) = extra.owner
        && let Ok(conn) = db.0.lock()
        && agents::get(&conn, owner).is_ok()
    {
        let _ = conn.execute(
            "UPDATE agents SET parent_agent_id = ?1 WHERE id = ?2",
            params![owner, agent.id],
        );
    }
    if let Err(e) = crate::terminal::launch(
        app,
        agent.project_id,
        agent.cli_id.clone(),
        Some(agent.id),
        120,
        32,
        Some(&brief),
    ) {
        let _ = agents::remove(&db.0, agent.id, true);
        return Err(format!("Démarrage de l'agent impossible : {e}"));
    }
    Ok((agent.id, tier))
}

fn agent_running(app: &tauri::AppHandle, agent_id: i64) -> bool {
    use crate::terminal::{Status, Terminals};
    app.state::<Terminals>()
        .list()
        .iter()
        .any(|s| s.agent_id == Some(agent_id) && matches!(s.status, Status::Running))
}

/// Une session d'agent vient de se terminer : si c'est celle d'une tâche, la
/// marque `done` ou `failed`, bloque les dépendants et, en mode auto, lance
/// les suivantes (hors du thread appelant : git est lent).
pub fn on_agent_ended(app: &tauri::AppHandle, agent_id: i64, code: Option<u32>, stopped: bool) {
    let app = app.clone();
    std::thread::spawn(move || {
        if agent_running(&app, agent_id) {
            return;
        }
        let db = app.state::<Db>();
        let result = {
            let Ok(conn) = db.0.lock() else { return };
            let task: Option<i64> = conn
                .query_row(
                    "SELECT id FROM task_items
                     WHERE agent_id = ?1 AND status = 'running' AND recipe_run_id IS NULL",
                    params![agent_id],
                    |r| r.get(0),
                )
                .ok();
            match task {
                Some(task) => finish_task(&conn, task, code == Some(0) && !stopped)
                    .map(|(p, _)| (p, true, slot_wanted(&conn, p))),
                // Pas une tâche du graphe : la place libérée peut servir à
                // une tâche prête restée en attente de la limite `maxAgents`.
                None => match crate::agents::get(&conn, agent_id) {
                    Ok(a) => Ok((a.project_id, false, slot_wanted(&conn, a.project_id))),
                    Err(_) => return,
                },
            }
        };
        let Ok((project_id, finished, wanted)) = result else {
            return;
        };
        if finished {
            changed(&app, project_id);
            crate::spec::tasks_changed(&app, project_id);
        }
        if wanted {
            let _ = launch_ready(&app, project_id);
        }
    });
}

/// Mode auto et au moins une tâche prête : une place libérée doit servir.
fn slot_wanted(conn: &Connection, project_id: i64) -> bool {
    is_auto(conn, project_id)
        && list(conn, project_id)
            .map(|t| !ready_ids(&t).is_empty())
            .unwrap_or(false)
}

/// L'agent d'une tâche est relancé après une interruption : la tâche repasse
/// `running` (la chaîne auto continue à sa fin) et les dépendants sont
/// débloqués. Renvoie le projet de la tâche, s'il y en a une.
pub fn on_agent_resumed(conn: &Connection, agent_id: i64) -> Result<Option<i64>, String> {
    let row: Option<(i64, i64)> = conn
        .query_row(
            "SELECT id, project_id FROM task_items
             WHERE agent_id = ?1 AND status IN ('running', 'failed', 'stopped') AND recipe_run_id IS NULL",
            params![agent_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    let Some((task, project_id)) = row else {
        return Ok(None);
    };
    conn.execute(
        "UPDATE task_items SET status = 'running' WHERE id = ?1",
        params![task],
    )
    .map_err(db_err)?;
    recompute_blocked(conn, project_id)?;
    Ok(Some(project_id))
}

// ---------------------------------------------------------------------------
// Commandes

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskGraph {
    pub tasks: Vec<TaskItem>,
    pub auto: bool,
}

fn graph(conn: &Connection, project_id: i64) -> Result<TaskGraph, String> {
    Ok(TaskGraph {
        tasks: list(conn, project_id)?,
        auto: is_auto(conn, project_id),
    })
}

#[tauri::command]
pub async fn taskgraph_import(
    app: tauri::AppHandle,
    project_id: i64,
    path: String,
    replace: bool,
) -> Result<TaskGraph, String> {
    crate::blocking(move || {
        let bytes = std::fs::read(&path).map_err(|e| format!("Lecture de {path} : {e}"))?;
        let text = String::from_utf8_lossy(&bytes);
        let defs = parse_auto(&path, &text)?;
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        if !projects::list(&conn)?.iter().any(|p| p.id == project_id) {
            return Err("Projet introuvable".into());
        }
        import(&conn, project_id, &defs, replace)?;
        let g = graph(&conn, project_id)?;
        drop(conn);
        changed(&app, project_id);
        if g.auto {
            // Plan automatique : les tâches prêtes partent tout de suite.
            let a = app.clone();
            std::thread::spawn(move || {
                let _ = launch_ready(&a, project_id);
            });
        }
        Ok(g)
    })
    .await
}

#[tauri::command]
pub async fn taskgraph_list(app: tauri::AppHandle, project_id: i64) -> Result<TaskGraph, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        graph(&conn, project_id)
    })
    .await
}

#[tauri::command]
pub async fn taskgraph_launch_ready(
    app: tauri::AppHandle,
    project_id: i64,
) -> Result<LaunchReport, String> {
    crate::blocking(move || launch_ready(&app, project_id)).await
}

#[tauri::command]
pub async fn taskgraph_set_auto(
    app: tauri::AppHandle,
    project_id: i64,
    on: bool,
) -> Result<bool, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        set_auto(&conn, project_id, on)?;
        drop(conn);
        if on {
            let _ = launch_ready(&app, project_id);
        }
        changed(&app, project_id);
        Ok(on)
    })
    .await
}

#[tauri::command]
pub async fn taskgraph_retry(app: tauri::AppHandle, task_id: i64) -> Result<(), String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let project_id = {
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            retry(&conn, task_id)?
        };
        changed(&app, project_id);
        // Mode auto : la tâche relancée (et ses suivantes prêtes) repart tout de suite.
        let auto =
            db.0.lock()
                .map(|c| is_auto(&c, project_id))
                .unwrap_or(false);
        if auto {
            let _ = launch_ready(&app, project_id);
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn taskgraph_clear(app: tauri::AppHandle, project_id: i64) -> Result<(), String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        clear(&conn, project_id)?;
        drop(conn);
        changed(&app, project_id);
        Ok(())
    })
    .await
}

/// Après une modification du plan : événement, et en mode auto les tâches prêtes partent.
fn after_edit(app: &tauri::AppHandle, project_id: i64) {
    changed(app, project_id);
    let auto = app
        .state::<Db>()
        .0
        .lock()
        .map(|c| is_auto(&c, project_id))
        .unwrap_or(false);
    if auto {
        let _ = launch_ready(app, project_id);
    }
}

#[tauri::command]
pub async fn taskgraph_add(
    app: tauri::AppHandle,
    project_id: i64,
    title: String,
    detail: String,
    deps: Vec<String>,
) -> Result<TaskItem, String> {
    crate::blocking(move || {
        let t = {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            // L'ajout ne touche pas à l'état pause/auto du plan.
            add_task(&conn, project_id, &title, &detail, &deps)?
        };
        after_edit(&app, project_id);
        Ok(t)
    })
    .await
}

#[tauri::command]
pub async fn taskgraph_delete(app: tauri::AppHandle, task_id: i64) -> Result<(), String> {
    crate::blocking(move || {
        let project_id = {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            delete_task(&conn, task_id)?
        };
        after_edit(&app, project_id);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn taskgraph_set_deps(
    app: tauri::AppHandle,
    task_id: i64,
    deps: Vec<String>,
) -> Result<(), String> {
    crate::blocking(move || {
        let project_id = {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            set_deps(&conn, task_id, &deps)?
        };
        after_edit(&app, project_id);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn taskgraph_edit(
    app: tauri::AppHandle,
    task_id: i64,
    title: String,
    detail: String,
) -> Result<(), String> {
    crate::blocking(move || {
        let project_id = {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            edit_task(&conn, task_id, &title, &detail)?
        };
        changed(&app, project_id);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn taskgraph_skip(app: tauri::AppHandle, task_id: i64) -> Result<(), String> {
    crate::blocking(move || {
        let project_id = {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            skip_task(&conn, task_id)?
        };
        crate::spec::tasks_changed(&app, project_id);
        after_edit(&app, project_id);
        Ok(())
    })
    .await
}

/// Lance tout de suite une tâche prête (même si le plan est en pause).
#[tauri::command]
pub async fn taskgraph_launch_task(
    app: tauri::AppHandle,
    task_id: i64,
) -> Result<LaunchReport, String> {
    crate::blocking(move || {
        let t = {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            get(&conn, task_id)?
        };
        let only: HashSet<i64> = HashSet::from([task_id]);
        launch_filtered(&app, t.project_id, Some(&only), None)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::test_util::temp_repo;

    const SPECKIT: &str = "# Tasks: Démo\n\n## Phase 1: Setup\n\n- [x] T001 Créer le projet\n- [ ] T002 [P] Configurer le lint\n\n## Phase 2: Core\n\n- [ ] T003 [P] [US1] Écrire le modèle (depends on T001)\n- [ ] T004 Écrire l'API dépend de T002, T003\n\n## Phase 3: Polish\n\n- [ ] T005 Documentation\n";

    fn def(id: &str, deps: &[&str]) -> TaskDef {
        TaskDef {
            ext_id: id.into(),
            title: format!("titre {id}"),
            detail: String::new(),
            deps: deps.iter().map(|s| s.to_string()).collect(),
            done: false,
        }
    }

    fn db_with_project(name: &str) -> (Connection, i64) {
        let repo = temp_repo(name);
        let c = Connection::open_in_memory().unwrap();
        projects::init(&c).unwrap();
        agents::init(&c).unwrap();
        init(&c).unwrap();
        let p = projects::add(&c, &repo.to_string_lossy()).unwrap();
        (c, p.id)
    }

    fn status_of(c: &Connection, pid: i64, ext: &str) -> String {
        list(c, pid)
            .unwrap()
            .into_iter()
            .find(|t| t.ext_id == ext)
            .unwrap()
            .status
    }

    fn run_task(c: &Connection, pid: i64, ext: &str) -> i64 {
        let id = list(c, pid)
            .unwrap()
            .into_iter()
            .find(|t| t.ext_id == ext)
            .unwrap()
            .id;
        set_status(c, id, RUNNING, None, None).unwrap();
        // Un agent fictif évite la réparation des orphelins.
        c.execute(
            "INSERT OR REPLACE INTO agents (id, project_id, name, branch, base_branch, worktree_path, created_at)
             VALUES (?1, ?2, 'a', 'b', 'main', '', 0)",
            params![id + 1000, pid],
        )
        .unwrap();
        c.execute(
            "UPDATE task_items SET agent_id = ?1 WHERE id = ?2",
            params![id + 1000, id],
        )
        .unwrap();
        id
    }

    #[test]
    fn coherence_apres_reprise_d_un_agent_interrompu() {
        let (c, pid) = db_with_project("resume");
        let defs = vec![def("a", &[]), def("b", &["a"]), def("c", &[])];
        import(&c, pid, &defs, true).unwrap();
        let a = run_task(&c, pid, "a");
        let agent: i64 = c
            .query_row("SELECT agent_id FROM task_items WHERE id = ?1", [a], |r| {
                r.get(0)
            })
            .unwrap();
        crate::resume::set_state(&c, agent, crate::resume::INTERRUPTED, 1).unwrap();
        // Interrompue : la tâche reste `running`, la suivante attend.
        assert_eq!(status_of(&c, pid, "a"), RUNNING);
        assert_eq!(status_of(&c, pid, "b"), TODO);
        // Une tâche marquée en échec par la coupure revient `running`, ses dépendants se débloquent.
        c.execute("UPDATE task_items SET status = 'failed' WHERE id = ?1", [a])
            .unwrap();
        recompute_blocked(&c, pid).unwrap();
        assert_eq!(status_of(&c, pid, "b"), BLOCKED);
        assert_eq!(on_agent_resumed(&c, agent).unwrap(), Some(pid));
        crate::resume::set_state(&c, agent, crate::resume::RUNNING, 1).unwrap();
        assert_eq!(status_of(&c, pid, "a"), RUNNING);
        assert_eq!(status_of(&c, pid, "b"), TODO);
        // À la fin de l'agent repris, la chaîne continue : `b` devient prête.
        let (_, ok) = finish_task(&c, a, true).unwrap();
        assert!(ok);
        assert_eq!(status_of(&c, pid, "a"), DONE);
        let ready = ready_ids(&list(&c, pid).unwrap());
        assert_eq!(ready.len(), 2);
        // Un agent sans tâche : rien à faire.
        assert_eq!(on_agent_resumed(&c, 424242).unwrap(), None);
    }

    #[test]
    fn speckit_dependances_explicites_et_implicites() {
        let d = parse_speckit(SPECKIT);
        assert_eq!(d.len(), 5);
        assert!(d[0].done && !d[1].done);
        assert_eq!(d[0].title, "Créer le projet");
        assert!(d[0].deps.is_empty() && d[1].deps.is_empty());
        // Explicite : (depends on T001), l'étiquette [US1] est retirée.
        assert_eq!(d[2].title, "Écrire le modèle");
        assert_eq!(d[2].deps, vec!["T001"]);
        // Explicite en français.
        assert_eq!(d[3].title, "Écrire l'API");
        assert_eq!(d[3].deps, vec!["T002", "T003"]);
        // Implicite : toute la phase précédente.
        assert_eq!(d[4].deps, vec!["T003", "T004"]);
        assert_eq!(d[4].detail, "Phase : Phase 3: Polish");
        assert!(validate(&d).is_ok());
    }

    #[test]
    fn taskmaster_plat_et_tague() {
        let flat = r#"{"tasks":[
            {"id":1,"title":"A","description":"da","details":"dd","dependencies":[],"status":"done"},
            {"id":2,"title":"B","dependencies":[1],"status":"pending"}]}"#;
        let d = parse_taskmaster(flat).unwrap();
        assert_eq!(d.len(), 2);
        assert!(d[0].done && !d[1].done);
        assert_eq!(d[0].detail, "da\n\ndd");
        assert_eq!(d[1].deps, vec!["1"]);
        let tagged = r#"{"master":{"tasks":[{"id":"x","title":"Z","dependencies":[]}]}}"#;
        let t = parse_taskmaster(tagged).unwrap();
        assert_eq!(t[0].ext_id, "x");
        assert!(parse_taskmaster("{\"foo\":1}").is_err());
        assert!(parse_taskmaster("pas du json").is_err());
        assert!(parse_taskmaster(r#"{"tasks":[{"id":1}]}"#).is_err());
    }

    #[test]
    fn markdown_generique_sans_dependances() {
        let d = parse_markdown("# Plan\n- [ ] faire a\n  * [x] faire b\n- texte\n- [ ] faire c\n");
        assert_eq!(d.len(), 3);
        assert_eq!(d[1].ext_id, "2");
        assert!(d[1].done);
        assert!(d.iter().all(|t| t.deps.is_empty()));
    }

    #[test]
    fn detection_du_format() {
        assert_eq!(parse_auto("t.md", SPECKIT).unwrap().len(), 5);
        assert_eq!(
            parse_auto("t.md", "- [ ] a\n- [ ] b").unwrap()[0].ext_id,
            "1"
        );
        assert_eq!(
            parse_auto("tasks.json", r#"{"tasks":[{"id":1,"title":"A"}]}"#)
                .unwrap()
                .len(),
            1
        );
        assert!(parse_auto("t.md", "rien ici").is_err());
    }

    #[test]
    fn cycle_et_dependance_inconnue() {
        let e = validate(&[def("A", &["C"]), def("B", &["A"]), def("C", &["B"])]).unwrap_err();
        assert!(e.contains("Cycle") && e.contains("A → C → B → A"), "{e}");
        let e = validate(&[def("A", &["A"])]).unwrap_err();
        assert!(e.contains("A → A"), "{e}");
        let e = validate(&[def("A", &["Z"])]).unwrap_err();
        assert!(e.contains("A dépend de Z"), "{e}");
        let e = validate(&[def("A", &[]), def("A", &[])]).unwrap_err();
        assert!(e.contains("double"), "{e}");
        assert!(validate(&[def("A", &[]), def("B", &["A"])]).is_ok());
    }

    #[test]
    fn niveaux_topologiques() {
        let ids: Vec<String> = ["A", "B", "C", "D"].iter().map(|s| s.to_string()).collect();
        let deps = vec![
            vec![],
            vec!["A".to_string()],
            vec!["A".to_string(), "B".to_string()],
            vec![],
        ];
        assert_eq!(levels(&ids, &deps), vec![0, 1, 2, 0]);
    }

    #[test]
    fn pretes_quand_les_dependances_sont_terminees() {
        let (c, pid) = db_with_project("tg-ready");
        let mut a = def("A", &[]);
        a.done = true;
        import(
            &c,
            pid,
            &[a, def("B", &["A"]), def("C", &["B"]), def("D", &[])],
            false,
        )
        .unwrap();
        let ready: Vec<String> = ready_ids(&list(&c, pid).unwrap())
            .into_iter()
            .map(|id| get(&c, id).unwrap().ext_id)
            .collect();
        assert_eq!(ready.len(), 2);
        assert!(ready.contains(&"B".to_string()) && ready.contains(&"D".to_string()));
        // Remplacement : refusé sans `replace`.
        assert!(import(&c, pid, &[def("X", &[])], false).is_err());
        assert!(import(&c, pid, &[def("X", &[])], true).is_ok());
        assert_eq!(list(&c, pid).unwrap().len(), 1);
    }

    #[test]
    fn echec_bloque_les_dependants_et_retry_reprend() {
        let (c, pid) = db_with_project("tg-block");
        import(
            &c,
            pid,
            &[
                def("A", &[]),
                def("B", &["A"]),
                def("C", &["B"]),
                def("D", &[]),
            ],
            false,
        )
        .unwrap();
        let a = run_task(&c, pid, "A");
        finish_task(&c, a, false).unwrap();
        assert_eq!(status_of(&c, pid, "A"), FAILED);
        assert_eq!(status_of(&c, pid, "B"), BLOCKED);
        assert_eq!(status_of(&c, pid, "C"), BLOCKED);
        assert_eq!(status_of(&c, pid, "D"), TODO);
        // Retry de A : les dépendants sont débloqués.
        retry(&c, a).unwrap();
        assert_eq!(status_of(&c, pid, "A"), TODO);
        assert_eq!(status_of(&c, pid, "B"), TODO);
        assert_eq!(status_of(&c, pid, "C"), TODO);
        // Succès : A done, B devient prête.
        let a = run_task(&c, pid, "A");
        finish_task(&c, a, true).unwrap();
        let tasks = list(&c, pid).unwrap();
        let ready: Vec<String> = ready_ids(&tasks)
            .into_iter()
            .map(|id| get(&c, id).unwrap().ext_id)
            .collect();
        assert!(ready.contains(&"B".to_string()) && !ready.contains(&"C".to_string()));
        // Retry refusé sur une tâche qui n'a pas échoué.
        assert!(retry(&c, a).is_err());
    }

    #[test]
    fn agent_supprime_rend_la_tache_arretee() {
        let (c, pid) = db_with_project("tg-orphan");
        import(&c, pid, &[def("A", &[]), def("B", &["A"])], false).unwrap();
        let a = run_task(&c, pid, "A");
        c.execute("DELETE FROM agents", []).unwrap();
        assert_eq!(status_of(&c, pid, "A"), STOPPED);
        assert_eq!(status_of(&c, pid, "B"), BLOCKED);
        let _ = a;
    }

    #[test]
    fn brief_limite_a_la_tache_et_aux_dependances() {
        let (c, pid) = db_with_project("tg-brief");
        let mut b = def("B", &["A"]);
        b.detail = "faire B".into();
        import(&c, pid, &[def("A", &[]), b, def("Z", &[])], false).unwrap();
        let task = list(&c, pid)
            .unwrap()
            .into_iter()
            .find(|t| t.ext_id == "B")
            .unwrap();
        let brief = build_brief(&task, &[("A".into(), "titre A".into(), None)]);
        assert!(brief.contains("Tâche B") && brief.contains("faire B"));
        assert!(brief.contains("- A : titre A"));
        assert!(!brief.contains("titre Z"));
        let multi = build_brief(
            &task,
            &[
                ("A".into(), "ta".into(), Some("psas/a".into())),
                ("C".into(), "tc".into(), Some("psas/c".into())),
            ],
        );
        assert!(multi.contains("psas/a, psas/c"));
    }

    #[test]
    fn reglage_auto_par_projet() {
        let (c, pid) = db_with_project("tg-auto");
        assert!(!is_auto(&c, pid));
        set_auto(&c, pid, true).unwrap();
        assert!(is_auto(&c, pid));
        set_auto(&c, pid, false).unwrap();
        assert!(!is_auto(&c, pid));
    }

    #[test]
    fn nouveau_plan_automatique_sauf_pause_choisie() {
        let (c, pid) = db_with_project("autodef");
        assert!(!is_auto(&c, pid));
        import(&c, pid, &[def("a", &[])], true).unwrap();
        assert!(is_auto(&c, pid));
        set_auto(&c, pid, false).unwrap();
        import(&c, pid, &[def("a", &[])], true).unwrap();
        assert!(!is_auto(&c, pid), "la pause de l'utilisateur est respectée");
    }

    #[test]
    fn ajout_de_tache_ne_change_pas_la_pause() {
        let (c, pid) = db_with_project("add-pause");
        add_task(&c, pid, "a", "", &[]).unwrap();
        assert!(!is_auto(&c, pid), "sans réglage : hors auto, comme côté UI");
        set_auto(&c, pid, true).unwrap();
        add_task(&c, pid, "b", "", &[]).unwrap();
        assert!(is_auto(&c, pid));
        set_auto(&c, pid, false).unwrap();
        add_task(&c, pid, "c", "", &[]).unwrap();
        assert!(!is_auto(&c, pid));
    }

    #[test]
    fn agent_retire_donne_tache_arretee_et_relancable() {
        let (c, pid) = db_with_project("stopped");
        import(&c, pid, &[def("A", &[]), def("B", &["A"])], true).unwrap();
        let a = list(&c, pid).unwrap()[0].id;
        c.execute(
            "UPDATE task_items SET status = 'running', agent_id = 9999 WHERE id = ?1",
            [a],
        )
        .unwrap();
        let l = list(&c, pid).unwrap();
        assert_eq!(l[0].status, STOPPED);
        assert_eq!(l[1].status, BLOCKED);
        retry(&c, a).unwrap();
        let l = list(&c, pid).unwrap();
        assert_eq!((l[0].status.as_str(), l[1].status.as_str()), (TODO, TODO));
    }

    #[test]
    fn projet_demo_reconnu_pour_la_garde() {
        let (c, pid) = db_with_project("demo-guard");
        crate::demo::init(&c).unwrap();
        assert!(!is_demo_project(&c, pid));
        c.execute(
            "INSERT INTO demo_state (id, project_id, dir, started_at) VALUES (1, ?1, '', 0)",
            [pid],
        )
        .unwrap();
        assert!(is_demo_project(&c, pid));
    }

    #[test]
    fn trace_de_l_agent_gardee_apres_fin_et_retrait() {
        let (c, pid) = db_with_project("trace");
        import(&c, pid, &[def("a", &[]), def("b", &["a"])], true).unwrap();
        let a = run_task(&c, pid, "a");
        set_status(&c, a, RUNNING, Some(a + 1000), None).unwrap();
        finish_task(&c, a, true).unwrap();
        let t = get(&c, a).unwrap();
        assert_eq!(t.agent_name.as_deref(), Some("a"));
        assert!(t.duration_secs.is_some());
        // L'agent est retiré (clôture) : le nom reste sur la tâche.
        c.execute("DELETE FROM agents WHERE id = ?1", [a + 1000])
            .unwrap();
        let t = get(&c, a).unwrap();
        assert_eq!(t.status, DONE);
        assert_eq!(t.agent_name.as_deref(), Some("a"));
    }

    #[test]
    fn ajout_suppression_dependances_et_cycles() {
        let (c, pid) = db_with_project("edit");
        import(&c, pid, &[def("T1", &[]), def("T2", &["T1"])], true).unwrap();
        let t3 = add_task(&c, pid, " Nouvelle ", "consigne", &["T2".to_string()]).unwrap();
        assert_eq!(t3.ext_id, "T3");
        assert_eq!(t3.title, "Nouvelle");
        assert_eq!(t3.deps, vec!["T2"]);
        assert!(add_task(&c, pid, "x", "", &["ZZ".to_string()]).is_err());
        assert!(add_task(&c, pid, "  ", "", &[]).is_err());
        // Cycle refusé : T1 ne peut pas dépendre de T3 (T3 -> T2 -> T1).
        let t1 = get(&c, list(&c, pid).unwrap()[0].id).unwrap();
        assert!(set_deps(&c, t1.id, &["T3".to_string()]).is_err());
        assert!(set_deps(&c, t1.id, &["T1".to_string()]).is_err());
        // T3 passe devant : plus de dépendance, elle est prête.
        set_deps(&c, t3.id, &[]).unwrap();
        assert!(ready_ids(&list(&c, pid).unwrap()).contains(&t3.id));
        // Supprimer T1 : T2 n'attend plus rien.
        delete_task(&c, t1.id).unwrap();
        let t2 = list(&c, pid)
            .unwrap()
            .into_iter()
            .find(|t| t.ext_id == "T2")
            .unwrap();
        assert!(t2.deps.is_empty());
        // Une tâche en cours ne se supprime ni ne se modifie.
        let run = run_task(&c, pid, "T2");
        assert!(delete_task(&c, run).is_err());
        assert!(edit_task(&c, run, "z", "").is_err());
        assert!(set_deps(&c, run, &[]).is_err());
    }

    #[test]
    fn passer_une_tache_debloque_les_suivantes() {
        let (c, pid) = db_with_project("skip");
        import(&c, pid, &[def("a", &[]), def("b", &["a"])], true).unwrap();
        let a = list(&c, pid).unwrap()[0].id;
        let b = list(&c, pid).unwrap()[1].id;
        edit_task(&c, a, "Nouveau titre", "détail").unwrap();
        assert_eq!(get(&c, a).unwrap().title, "Nouveau titre");
        skip_task(&c, a).unwrap();
        let t = get(&c, a).unwrap();
        assert_eq!((t.status.as_str(), t.agent_name), (DONE, None));
        assert_eq!(ready_ids(&list(&c, pid).unwrap()), vec![b]);
        assert!(skip_task(&c, a).is_err());
    }
}
