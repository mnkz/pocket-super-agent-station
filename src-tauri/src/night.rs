//! Mode nuit (M13.2) : une file de tâches du graphe lancée au prochain reset
//! de quota d'une CLI (ou à une heure fixe), avec budget max et heure de fin,
//! puis un rapport par projet à la fin. L'app doit rester ouverte : la veille
//! est empêchée tant qu'une nuit est programmée ou en cours.
//!
//! Les tâches de la file portent `task_items.night = 1`. Le rapport ne garde
//! que des agrégats (tâches, coûts, tokens, diff, alertes), jamais de conversation.

use crate::projects::Db;
use crate::taskgraph::{self, TaskItem};
use crate::usage::{ingest, paths::Resolver, query, quota};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};
use tauri::{Emitter, Manager};

const DAY_MS: i64 = 86_400_000;
const MIN_MS: i64 = 60_000;
const TICK_SECS: u64 = 5;
/// Nombre de rapports gardés par projet.
const KEEP_REPORTS: i64 = 10;

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

// ---------------------------------------------------------------------------
// Horloge injectable (debug seulement)

static CLOCK_OFFSET: AtomicI64 = AtomicI64::new(0);

/// Heure du déclencheur : l'heure réelle, décalée en debug par `night_debug_clock`.
pub fn now_ms() -> i64 {
    let off = if cfg!(debug_assertions) {
        CLOCK_OFFSET.load(Ordering::Relaxed)
    } else {
        0
    };
    ingest::now_ms() + off
}

// ---------------------------------------------------------------------------
// Calculs purs

/// Prochaine occurrence, strictement après `now`, de l'heure locale `min_of_day`
/// (minutes depuis minuit) pour un fuseau `tz_min` (minutes à l'est d'UTC).
pub fn next_local(now: i64, tz_min: i64, min_of_day: i64) -> i64 {
    let off = tz_min * MIN_MS;
    let local = now + off;
    let mut t = local.div_euclid(DAY_MS) * DAY_MS + min_of_day.clamp(0, 1439) * MIN_MS;
    if t <= local {
        t += DAY_MS;
    }
    t - off
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TriggerSource {
    Quota,
    Fixed,
}

/// Heure de déclenchement : reset de quota connu et futur de la CLI (la fenêtre
/// épuisée si une l'est, sinon le reset le plus proche), sinon l'heure fixe.
pub fn trigger(
    now: i64,
    tz_min: i64,
    windows: &[quota::QuotaWindow],
    fixed_min: Option<i64>,
) -> Option<(i64, TriggerSource)> {
    let future: Vec<(&quota::QuotaWindow, i64)> = windows
        .iter()
        .filter_map(|w| w.resets_at.map(|r| (w, r * 1000)))
        .filter(|(_, r)| *r > now)
        .collect();
    let blocker = future
        .iter()
        .filter(|(w, _)| w.used_percent >= 90.0)
        .map(|(_, r)| *r)
        .max();
    let at = blocker.or_else(|| future.iter().map(|(_, r)| *r).min());
    if let Some(at) = at {
        return Some((at, TriggerSource::Quota));
    }
    fixed_min.map(|m| (next_local(now, tz_min, m), TriggerSource::Fixed))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    Budget,
    EndTime,
}

/// Raison d'arrêter la nuit (budget d'abord : c'est le plus grave).
pub fn stop_reason(
    now: i64,
    end_at: i64,
    spent_usd: f64,
    tokens: i64,
    budget_usd: Option<f64>,
    budget_tokens: Option<i64>,
) -> Option<Stop> {
    if budget_usd.is_some_and(|b| spent_usd >= b) || budget_tokens.is_some_and(|b| tokens >= b) {
        return Some(Stop::Budget);
    }
    (now >= end_at).then_some(Stop::EndTime)
}

/// Tâches de la file prêtes à partir (dépendances terminées).
pub fn pick_ready(tasks: &[TaskItem], night: &HashSet<i64>) -> Vec<i64> {
    taskgraph::ready_ids(tasks)
        .into_iter()
        .filter(|id| night.contains(id))
        .collect()
}

/// La file est épuisée : rien en cours, rien de prêt.
pub fn queue_exhausted(tasks: &[TaskItem], night: &HashSet<i64>) -> bool {
    !tasks
        .iter()
        .any(|t| night.contains(&t.id) && t.status == "running")
        && pick_ready(tasks, night).is_empty()
}

// ---------------------------------------------------------------------------
// Base

pub fn init(conn: &Connection) -> Result<(), String> {
    let has: bool = conn
        .prepare("SELECT 1 FROM pragma_table_info('task_items') WHERE name = 'night'")
        .map_err(db_err)?
        .exists([])
        .map_err(db_err)?;
    if !has {
        conn.execute(
            "ALTER TABLE task_items ADD COLUMN night INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .map_err(db_err)?;
    }
    conn.execute(
        "CREATE TABLE IF NOT EXISTS night_plans (
            project_id INTEGER PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
            cli TEXT NOT NULL,
            budget_usd REAL,
            budget_tokens INTEGER,
            end_min INTEGER NOT NULL,
            fixed_min INTEGER,
            state TEXT NOT NULL,
            trigger_at INTEGER NOT NULL,
            trigger_source TEXT NOT NULL,
            end_at INTEGER NOT NULL,
            started_at INTEGER,
            usage_since INTEGER
        )",
        [],
    )
    .map_err(db_err)?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS night_reports (
            id INTEGER PRIMARY KEY,
            project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            created_at INTEGER NOT NULL,
            seen INTEGER NOT NULL DEFAULT 0,
            data TEXT NOT NULL
        )",
        [],
    )
    .map_err(db_err)?;
    Ok(())
}

/// Tâches réservées par une nuit programmée ou en cours : le lancement
/// ordinaire (mode auto, « Lancer les prêtes ») les laisse à la file de nuit.
pub fn reserved_ids(conn: &Connection, project_id: i64) -> HashSet<i64> {
    night_ids(conn, project_id)
}

fn night_ids(conn: &Connection, project_id: i64) -> HashSet<i64> {
    let Ok(mut stmt) = conn.prepare(
        "SELECT t.id FROM task_items t
         JOIN night_plans p ON p.project_id = t.project_id
         WHERE t.project_id = ?1 AND t.night = 1",
    ) else {
        return HashSet::new();
    };
    stmt.query_map(params![project_id], |r| r.get::<_, i64>(0))
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub project_id: i64,
    pub cli: String,
    pub budget_usd: Option<f64>,
    pub budget_tokens: Option<i64>,
    pub end_min: i64,
    pub fixed_min: Option<i64>,
    /// `scheduled` ou `running`.
    pub state: String,
    pub trigger_at: i64,
    pub trigger_source: String,
    pub end_at: i64,
    pub started_at: Option<i64>,
    #[serde(skip)]
    pub usage_since: Option<i64>,
    pub task_ids: Vec<i64>,
}

fn load_plan(conn: &Connection, project_id: i64) -> Result<Option<Plan>, String> {
    let row = conn
        .query_row(
            "SELECT cli, budget_usd, budget_tokens, end_min, fixed_min, state, trigger_at,
                    trigger_source, end_at, started_at, usage_since
             FROM night_plans WHERE project_id = ?1",
            params![project_id],
            |r| {
                Ok(Plan {
                    project_id,
                    cli: r.get(0)?,
                    budget_usd: r.get(1)?,
                    budget_tokens: r.get(2)?,
                    end_min: r.get(3)?,
                    fixed_min: r.get(4)?,
                    state: r.get(5)?,
                    trigger_at: r.get(6)?,
                    trigger_source: r.get(7)?,
                    end_at: r.get(8)?,
                    started_at: r.get(9)?,
                    usage_since: r.get(10)?,
                    task_ids: Vec::new(),
                })
            },
        )
        .optional()
        .map_err(db_err)?;
    Ok(row.map(|mut p| {
        let mut ids: Vec<i64> = night_ids(conn, project_id).into_iter().collect();
        ids.sort_unstable();
        p.task_ids = ids;
        p
    }))
}

fn all_plans(conn: &Connection) -> Result<Vec<Plan>, String> {
    let ids: Vec<i64> = conn
        .prepare("SELECT project_id FROM night_plans")
        .map_err(db_err)?
        .query_map([], |r| r.get(0))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    let mut out = Vec::new();
    for id in ids {
        if let Some(p) = load_plan(conn, id)? {
            out.push(p);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Rapport (pur)

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReportTask {
    pub ext_id: String,
    pub title: String,
    /// `done`, `failed`, `stopped` (arrêtée par la fin de nuit) ou `not_started`.
    pub outcome: String,
    pub agent: Option<String>,
    pub branch: Option<String>,
    pub files: usize,
    pub insertions: usize,
    pub deletions: usize,
    pub cost_usd: f64,
    pub tokens: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReportAlert {
    /// `secrets`, `waste`, `budget`, `end_time`, `unlaunched`.
    pub kind: String,
    pub subject: String,
    pub value: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub project_id: i64,
    pub project_name: String,
    pub cli: String,
    pub started_at: Option<i64>,
    pub finished_at: i64,
    pub duration_ms: i64,
    /// `done`, `budget`, `end_time`, `cancelled` ou `missed`.
    pub stop: String,
    pub budget_usd: Option<f64>,
    pub budget_tokens: Option<i64>,
    pub spent_usd: f64,
    pub tokens: i64,
    pub done: usize,
    pub failed: usize,
    pub not_started: usize,
    pub tasks: Vec<ReportTask>,
    pub alerts: Vec<ReportAlert>,
}

/// Faits recueillis sur l'agent d'une tâche.
#[derive(Debug, Clone, Default)]
pub struct AgentFacts {
    pub name: String,
    pub branch: String,
    pub files: usize,
    pub insertions: usize,
    pub deletions: usize,
    pub cost_usd: f64,
    pub tokens: i64,
    pub secrets: usize,
    pub wasted_tokens: i64,
    pub waste_severity: String,
}

#[derive(Debug, Clone)]
pub struct TaskFacts {
    pub ext_id: String,
    pub title: String,
    pub status: String,
    pub stopped: bool,
    pub agent: Option<AgentFacts>,
}

pub struct ReportInput {
    pub project_id: i64,
    pub project_name: String,
    pub cli: String,
    pub started_at: Option<i64>,
    pub finished_at: i64,
    pub stop: String,
    pub budget_usd: Option<f64>,
    pub budget_tokens: Option<i64>,
    pub tasks: Vec<TaskFacts>,
}

pub fn build_report(i: ReportInput) -> Report {
    let mut alerts = Vec::new();
    let mut tasks = Vec::new();
    let (mut done, mut failed, mut not_started) = (0, 0, 0);
    let (mut spent_usd, mut tokens) = (0.0, 0);
    for t in &i.tasks {
        let outcome = match (t.status.as_str(), t.stopped, t.agent.is_some()) {
            ("done", _, _) => "done",
            (_, true, _) => "stopped",
            ("failed", _, _) => "failed",
            ("running", _, _) => "stopped",
            _ => "not_started",
        };
        match outcome {
            "done" => done += 1,
            "failed" | "stopped" => failed += 1,
            _ => not_started += 1,
        }
        let a = t.agent.clone().unwrap_or_default();
        spent_usd += a.cost_usd;
        tokens += a.tokens;
        if a.secrets > 0 {
            alerts.push(ReportAlert {
                kind: "secrets".into(),
                subject: t.ext_id.clone(),
                value: a.secrets as i64,
            });
        }
        if a.waste_severity == "medium" || a.waste_severity == "high" {
            alerts.push(ReportAlert {
                kind: "waste".into(),
                subject: t.ext_id.clone(),
                value: a.wasted_tokens,
            });
        }
        tasks.push(ReportTask {
            ext_id: t.ext_id.clone(),
            title: t.title.clone(),
            outcome: outcome.into(),
            agent: t.agent.as_ref().map(|x| x.name.clone()),
            branch: t.agent.as_ref().map(|x| x.branch.clone()),
            files: a.files,
            insertions: a.insertions,
            deletions: a.deletions,
            cost_usd: a.cost_usd,
            tokens: a.tokens,
        });
    }
    if i.stop == "budget" || i.stop == "end_time" {
        alerts.insert(
            0,
            ReportAlert {
                kind: i.stop.clone(),
                subject: String::new(),
                value: not_started as i64,
            },
        );
    } else if not_started > 0 {
        alerts.insert(
            0,
            ReportAlert {
                kind: "unlaunched".into(),
                subject: String::new(),
                value: not_started as i64,
            },
        );
    }
    Report {
        project_id: i.project_id,
        project_name: i.project_name,
        cli: i.cli,
        started_at: i.started_at,
        finished_at: i.finished_at,
        duration_ms: i.started_at.map_or(0, |s| (i.finished_at - s).max(0)),
        stop: i.stop,
        budget_usd: i.budget_usd,
        budget_tokens: i.budget_tokens,
        spent_usd,
        tokens,
        done,
        failed,
        not_started,
        tasks,
        alerts,
    }
}

fn fmt_dur(ms: i64) -> String {
    let m = ms / MIN_MS;
    if m >= 60 {
        format!("{} h {:02} min", m / 60, m % 60)
    } else {
        format!("{m} min")
    }
}

fn fmt_time(ts: i64, tz_min: i64) -> String {
    let local = (ts + tz_min * MIN_MS).div_euclid(MIN_MS);
    let day = local.div_euclid(1440);
    let (h, m) = (local.rem_euclid(1440) / 60, local.rem_euclid(1440) % 60);
    // Date civile depuis les jours (algorithme de Hinnant).
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{m:02}")
}

/// Rapport en Markdown (agrégats seulement).
pub fn to_markdown(r: &Report, en: bool, tz_min: i64) -> String {
    let tr = |fr: &'static str, en_: &'static str| if en { en_ } else { fr };
    let mut o = String::new();
    o.push_str(&format!(
        "# {} — {}\n\n",
        tr("Rapport de nuit", "Night report"),
        r.project_name
    ));
    let stop = match r.stop.as_str() {
        "done" => tr("file terminée", "queue finished"),
        "budget" => tr("budget atteint", "budget reached"),
        "end_time" => tr("heure de fin atteinte", "end time reached"),
        "cancelled" => tr("annulée", "cancelled"),
        _ => tr("déclencheur manqué", "trigger missed"),
    };
    o.push_str(&format!("- CLI : {}\n", r.cli));
    if let Some(s) = r.started_at {
        o.push_str(&format!(
            "- {} : {} → {} ({})\n",
            tr("Période", "Period"),
            fmt_time(s, tz_min),
            fmt_time(r.finished_at, tz_min),
            fmt_dur(r.duration_ms)
        ));
    }
    o.push_str(&format!("- {} : {stop}\n", tr("Arrêt", "Stopped")));
    o.push_str(&format!(
        "- {} : {} {} / {} {} / {} {}\n",
        tr("Tâches", "Tasks"),
        r.done,
        tr("finies", "done"),
        r.failed,
        tr("échouées", "failed"),
        r.not_started,
        tr("non lancées", "not started")
    ));
    o.push_str(&format!(
        "- {} : {:.2} USD, {} tokens\n\n",
        tr("Coût", "Cost"),
        r.spent_usd,
        r.tokens
    ));
    o.push_str(&format!(
        "| {} | {} | {} | {} | {} | {} |\n|---|---|---|---|---|---|\n",
        tr("Tâche", "Task"),
        tr("Résultat", "Result"),
        tr("Branche", "Branch"),
        "Diff",
        "USD",
        "Tokens"
    ));
    for t in &r.tasks {
        let out = match t.outcome.as_str() {
            "done" => tr("finie", "done"),
            "failed" => tr("échouée", "failed"),
            "stopped" => tr("arrêtée", "stopped"),
            _ => tr("non lancée", "not started"),
        };
        o.push_str(&format!(
            "| {} {} | {out} | {} | {} {} +{} −{} | {:.2} | {} |\n",
            t.ext_id,
            t.title.replace('|', "/"),
            t.branch.as_deref().unwrap_or("—"),
            t.files,
            tr("fichiers", "files"),
            t.insertions,
            t.deletions,
            t.cost_usd,
            t.tokens
        ));
    }
    if !r.alerts.is_empty() {
        o.push_str(&format!("\n## {}\n\n", tr("Alertes", "Alerts")));
        for a in &r.alerts {
            let line = match a.kind.as_str() {
                "secrets" => format!(
                    "{} {} : {} {}",
                    tr("Secrets détectés", "Secrets detected"),
                    a.subject,
                    a.value,
                    tr("occurrence(s)", "finding(s)")
                ),
                "waste" => format!(
                    "{} {} : ~{} tokens",
                    tr("Gaspillage", "Waste"),
                    a.subject,
                    a.value
                ),
                "budget" => format!(
                    "{} ({} {})",
                    tr("Budget de la nuit atteint", "Night budget reached"),
                    a.value,
                    tr("tâche(s) non lancée(s)", "task(s) not started")
                ),
                "end_time" => format!(
                    "{} ({} {})",
                    tr("Heure de fin atteinte", "End time reached"),
                    a.value,
                    tr("tâche(s) non lancée(s)", "task(s) not started")
                ),
                _ => format!(
                    "{} : {}",
                    tr(
                        "Tâches non lancées (bloquées)",
                        "Tasks not started (blocked)"
                    ),
                    a.value
                ),
            };
            o.push_str(&format!("- {line}\n"));
        }
    }
    o
}

// ---------------------------------------------------------------------------
// Veille

#[cfg(windows)]
fn keep_awake(on: bool) {
    use windows_sys::Win32::System::Power::{
        ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
    };
    // L'état est lié au thread appelant : seul le thread du déclencheur l'appelle.
    let flags = if on {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    // SAFETY: appel sans pointeur, drapeaux valides.
    unsafe {
        SetThreadExecutionState(flags);
    }
}

#[cfg(not(windows))]
fn keep_awake(_on: bool) {}

// ---------------------------------------------------------------------------
// Exécution

static TICK: Mutex<()> = Mutex::new(());

fn changed(app: &tauri::AppHandle, project_id: i64) {
    let _ = app.emit("night-changed", project_id);
}

fn tz_min() -> i64 {
    crate::budget::tz_ms() / MIN_MS
}

/// Coût et tokens des agents de la nuit depuis son début.
fn measure(
    app: &tauri::AppHandle,
    conn: &Connection,
    project_id: i64,
    agents: &[(i64, String)],
    since: i64,
) -> Result<HashMap<i64, (f64, i64)>, String> {
    let groups = query::load_groups(conn, Some(since))?;
    let resolver = Resolver::load(conn)?;
    let usage = query::by_agent(&groups, &resolver, project_id, agents);
    let live = app
        .try_state::<crate::otel::OtelState>()
        .map(|o| o.totals())
        .unwrap_or_default();
    let mut out = HashMap::new();
    for u in usage {
        let Some(id) = u.agent_id else { continue };
        let usd = crate::budget::best(live.get(&id).copied(), u.totals.cost_usd).usd;
        out.insert(
            id,
            (usd, u.totals.input + u.totals.output + u.totals.cache_write),
        );
    }
    Ok(out)
}

fn night_agents(conn: &Connection, tasks: &[TaskItem], ids: &HashSet<i64>) -> Vec<(i64, String)> {
    tasks
        .iter()
        .filter(|t| ids.contains(&t.id))
        .filter_map(|t| t.agent_id)
        .filter_map(|a| crate::agents::get(conn, a).ok())
        .map(|a| (a.id, a.name))
        .collect()
}

fn clear_plan(conn: &Connection, project_id: i64) -> Result<(), String> {
    conn.execute(
        "UPDATE task_items SET night = 0 WHERE project_id = ?1",
        params![project_id],
    )
    .map_err(db_err)?;
    conn.execute(
        "DELETE FROM night_plans WHERE project_id = ?1",
        params![project_id],
    )
    .map_err(db_err)?;
    Ok(())
}

/// Termine la nuit : arrête les sessions en cours, produit le rapport, libère la file.
fn finish(app: &tauri::AppHandle, conn: &Connection, plan: &Plan, stop: &str, now: i64) {
    let Ok(tasks) = taskgraph::list(conn, plan.project_id) else {
        return;
    };
    let ids: HashSet<i64> = plan.task_ids.iter().copied().collect();
    // Sessions encore en cours : arrêtées proprement (SIGKILL du PTY), marquées « arrêtées ».
    let stopped: HashSet<i64> = tasks
        .iter()
        .filter(|t| ids.contains(&t.id) && t.status == "running")
        .map(|t| t.id)
        .collect();
    if !stopped.is_empty() {
        let terms = app.state::<crate::terminal::Terminals>();
        for s in terms.list() {
            if s.status == crate::terminal::Status::Running
                && s.agent_id.is_some_and(|a| {
                    tasks
                        .iter()
                        .any(|t| stopped.contains(&t.id) && t.agent_id == Some(a))
                })
            {
                let _ = terms.kill_with_reason(s.session_id, Some("night"));
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(800));
    }
    let report = gather_report(app, conn, plan, &tasks, &ids, &stopped, stop, now);
    let _ = clear_plan(conn, plan.project_id);
    if let Ok(json) = serde_json::to_string(&report) {
        let _ = conn.execute(
            "INSERT INTO night_reports (project_id, created_at, data) VALUES (?1, ?2, ?3)",
            params![plan.project_id, now, json],
        );
        let _ = conn.execute(
            "DELETE FROM night_reports WHERE project_id = ?1 AND id NOT IN
             (SELECT id FROM night_reports WHERE project_id = ?1 ORDER BY id DESC LIMIT ?2)",
            params![plan.project_id, KEEP_REPORTS],
        );
    }
    notify(app, &report);
    changed(app, plan.project_id);
    let _ = app.emit("night-reports-changed", ());
}

#[allow(clippy::too_many_arguments)]
fn gather_report(
    app: &tauri::AppHandle,
    conn: &Connection,
    plan: &Plan,
    tasks: &[TaskItem],
    ids: &HashSet<i64>,
    stopped: &HashSet<i64>,
    stop: &str,
    now: i64,
) -> Report {
    let agents = night_agents(conn, tasks, ids);
    let since = plan.usage_since.unwrap_or_else(ingest::now_ms);
    let costs = measure(app, conn, plan.project_id, &agents, since).unwrap_or_default();
    let waste = waste_by_agent(app, conn, plan.project_id);
    let db = app.state::<Db>();
    let mut facts = Vec::new();
    for t in tasks.iter().filter(|t| ids.contains(&t.id)) {
        let agent = t
            .agent_id
            .and_then(|a| crate::agents::get(conn, a).ok())
            .map(|a| {
                let st =
                    crate::git::diff_stats(std::path::Path::new(&a.worktree_path), a.diff_base())
                        .unwrap_or_default();
                let secrets = crate::secretscan::scan_worktree(
                    &db.0,
                    plan.project_id,
                    std::path::Path::new(&a.worktree_path),
                    &a.base_branch,
                )
                .map(|f| f.len())
                .unwrap_or(0);
                let (cost, tokens) = costs.get(&a.id).copied().unwrap_or((0.0, 0));
                let (wasted, sev) = waste.get(&a.id).cloned().unwrap_or((0, "low".into()));
                AgentFacts {
                    name: a.name,
                    branch: a.branch,
                    files: st.files_changed,
                    insertions: st.insertions,
                    deletions: st.deletions,
                    cost_usd: cost,
                    tokens,
                    secrets,
                    wasted_tokens: wasted,
                    waste_severity: sev,
                }
            });
        facts.push(TaskFacts {
            ext_id: t.ext_id.clone(),
            title: t.title.clone(),
            status: t.status.clone(),
            stopped: stopped.contains(&t.id),
            agent,
        });
    }
    let name = crate::projects::list(conn)
        .ok()
        .and_then(|l| l.into_iter().find(|p| p.id == plan.project_id))
        .map(|p| p.name)
        .unwrap_or_default();
    build_report(ReportInput {
        project_id: plan.project_id,
        project_name: name,
        cli: plan.cli.clone(),
        started_at: plan.started_at,
        finished_at: now,
        stop: stop.into(),
        budget_usd: plan.budget_usd,
        budget_tokens: plan.budget_tokens,
        tasks: facts,
    })
}

/// Gaspillage (tokens, gravité) par agent, sur les 2 derniers jours.
fn waste_by_agent(
    app: &tauri::AppHandle,
    conn: &Connection,
    project_id: i64,
) -> HashMap<i64, (i64, String)> {
    use crate::usage::waste;
    let Ok(home) = app.path().home_dir() else {
        return HashMap::new();
    };
    let roots = ingest::Roots::from_home(&home);
    let now = ingest::now_ms();
    let (Ok(groups), Ok(resolver)) = (
        query::load_groups(conn, Some(now - 2 * DAY_MS)),
        Resolver::load(conn),
    ) else {
        return HashMap::new();
    };
    let f = waste::WasteFilter {
        project_id: Some(project_id),
        days: Some(2),
        ..Default::default()
    };
    waste::build_report(&groups, &resolver, &roots, &f, now)
        .agents
        .into_iter()
        .map(|a| (a.agent_id, (a.wasted_tokens, a.severity.to_string())))
        .collect()
}

fn notify(app: &tauri::AppHandle, r: &Report) {
    let en = app
        .state::<Db>()
        .0
        .lock()
        .ok()
        .and_then(|c| crate::settings::load(&c).ok())
        .is_some_and(|s| crate::alerts::is_english(s.language));
    let msg = if en {
        format!(
            "Night report, {}: {} done, {} failed, {} not started, {:.2} USD",
            r.project_name, r.done, r.failed, r.not_started, r.spent_usd
        )
    } else {
        format!(
            "Rapport de nuit, {} : {} finie(s), {} échouée(s), {} non lancée(s), {:.2} USD",
            r.project_name, r.done, r.failed, r.not_started, r.spent_usd
        )
    };
    crate::alerts::dispatch(
        app,
        crate::alerts::AlertKind::Night,
        None,
        &r.project_name,
        msg,
        r.failed > 0,
    );
}

/// Un passage du déclencheur sur tous les projets.
pub fn tick(app: &tauri::AppHandle) {
    let _g = TICK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(db_path) = app.try_state::<NightState>().map(|s| s.db_path.clone()) else {
        return;
    };
    let Ok(conn) = crate::open_db(&db_path) else {
        return;
    };
    let plans = all_plans(&conn).unwrap_or_default();
    keep_awake(!plans.is_empty());
    let now = now_ms();
    for plan in plans {
        let _ = tick_plan(app, &conn, plan, now);
    }
}

fn tick_plan(
    app: &tauri::AppHandle,
    conn: &Connection,
    mut plan: Plan,
    now: i64,
) -> Result<(), String> {
    let pid = plan.project_id;
    if plan.state == "scheduled" {
        if now < plan.trigger_at {
            return Ok(());
        }
        if now >= plan.end_at {
            finish(app, conn, &plan, "missed", now);
            return Ok(());
        }
        let since = ingest::now_ms();
        conn.execute(
            "UPDATE night_plans SET state = 'running', started_at = ?1, usage_since = ?2
             WHERE project_id = ?3",
            params![now, since, pid],
        )
        .map_err(db_err)?;
        plan.state = "running".into();
        plan.started_at = Some(now);
        plan.usage_since = Some(since);
        changed(app, pid);
    }
    let tasks = taskgraph::list(conn, pid)?;
    let ids: HashSet<i64> = plan.task_ids.iter().copied().collect();
    let agents = night_agents(conn, &tasks, &ids);
    let costs = measure(app, conn, pid, &agents, plan.usage_since.unwrap_or(now))?;
    let usd: f64 = costs.values().map(|c| c.0).sum();
    let tokens: i64 = costs.values().map(|c| c.1).sum();
    if let Some(s) = stop_reason(
        now,
        plan.end_at,
        usd,
        tokens,
        plan.budget_usd,
        plan.budget_tokens,
    ) {
        let why = if s == Stop::Budget {
            "budget"
        } else {
            "end_time"
        };
        finish(app, conn, &plan, why, now);
        return Ok(());
    }
    if queue_exhausted(&tasks, &ids) {
        finish(app, conn, &plan, "done", now);
        return Ok(());
    }
    if !pick_ready(&tasks, &ids).is_empty() {
        let r = taskgraph::launch_filtered(app, pid, Some(&ids), Some(&plan.cli))?;
        if !r.launched.is_empty() || !r.errors.is_empty() {
            changed(app, pid);
        }
    }
    Ok(())
}

pub struct NightState {
    db_path: std::path::PathBuf,
}

impl NightState {
    pub fn new(db_path: std::path::PathBuf) -> Self {
        Self { db_path }
    }
}

/// Démarre le thread du déclencheur (il porte aussi l'état de veille).
pub fn start(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(TICK_SECS));
            tick(&app);
        }
    });
}

// ---------------------------------------------------------------------------
// Commandes

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NightInfo {
    pub plan: Option<Plan>,
    /// Reset de quota connu de chaque CLI (ms), pour proposer le déclencheur.
    pub resets: HashMap<String, i64>,
    /// Décalage d'horloge de debug (ms).
    pub clock_offset: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanInput {
    pub cli: String,
    pub budget_usd: Option<f64>,
    pub budget_tokens: Option<i64>,
    /// Minutes depuis minuit (heure locale).
    pub end_min: i64,
    pub fixed_min: Option<i64>,
    pub task_ids: Vec<i64>,
}

fn cli_windows(conn: &Connection, cli: &str, now: i64) -> Vec<quota::QuotaWindow> {
    let Ok(s) = crate::settings::load(conn) else {
        return Vec::new();
    };
    quota::status(conn, &s, now)
        .unwrap_or_default()
        .into_iter()
        .find(|q| q.cli_id == cli)
        .map(|q| q.windows)
        .unwrap_or_default()
}

fn schedule_in(conn: &Connection, project_id: i64, i: PlanInput, now: i64) -> Result<(), String> {
    if !crate::clis::known_ids().contains(&i.cli.as_str()) {
        return Err("CLI inconnue".into());
    }
    if i.task_ids.is_empty() {
        return Err("Aucune tâche sélectionnée".into());
    }
    if i.budget_usd.is_none() && i.budget_tokens.is_none() {
        return Err("Définis un budget maximal (USD ou tokens)".into());
    }
    if i.budget_usd.is_some_and(|b| b <= 0.0) || i.budget_tokens.is_some_and(|b| b <= 0) {
        return Err("Le budget doit être positif".into());
    }
    if !(0..1440).contains(&i.end_min) || i.fixed_min.is_some_and(|m| !(0..1440).contains(&m)) {
        return Err("Heure invalide".into());
    }
    let tz = tz_min();
    let windows = cli_windows(conn, &i.cli, now);
    let (trigger_at, source) = trigger(now, tz, &windows, i.fixed_min)
        .ok_or("Reset de quota inconnu pour cette CLI : choisis une heure de lancement")?;
    let end_at = next_local(trigger_at, tz, i.end_min);
    let tasks = taskgraph::list(conn, project_id)?;
    for id in &i.task_ids {
        match tasks.iter().find(|t| t.id == *id) {
            Some(t) if t.status == "todo" || t.status == "blocked" => {}
            Some(_) => return Err("Seules les tâches à faire peuvent entrer dans la file".into()),
            None => return Err("Tâche introuvable".into()),
        }
    }
    if load_plan(conn, project_id)?.is_some() {
        return Err("Une nuit est déjà programmée pour ce projet".into());
    }
    conn.execute(
        "UPDATE task_items SET night = 0 WHERE project_id = ?1",
        params![project_id],
    )
    .map_err(db_err)?;
    for id in &i.task_ids {
        conn.execute("UPDATE task_items SET night = 1 WHERE id = ?1", params![id])
            .map_err(db_err)?;
    }
    conn.execute(
        "INSERT INTO night_plans (project_id, cli, budget_usd, budget_tokens, end_min, fixed_min,
            state, trigger_at, trigger_source, end_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'scheduled', ?7, ?8, ?9)",
        params![
            project_id,
            i.cli,
            i.budget_usd,
            i.budget_tokens,
            i.end_min,
            i.fixed_min,
            trigger_at,
            match source {
                TriggerSource::Quota => "quota",
                TriggerSource::Fixed => "fixed",
            },
            end_at
        ],
    )
    .map_err(db_err)?;
    Ok(())
}

#[tauri::command]
pub async fn night_info(app: tauri::AppHandle, project_id: i64) -> Result<NightInfo, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let now = now_ms();
        let s = crate::settings::load(&conn)?;
        let mut resets = HashMap::new();
        for q in quota::status(&conn, &s, now)? {
            let w: Vec<quota::QuotaWindow> = q.windows;
            if let Some((at, TriggerSource::Quota)) = trigger(now, 0, &w, None) {
                resets.insert(q.cli_id, at);
            }
        }
        Ok(NightInfo {
            plan: load_plan(&conn, project_id)?,
            resets,
            clock_offset: if cfg!(debug_assertions) {
                CLOCK_OFFSET.load(Ordering::Relaxed)
            } else {
                0
            },
        })
    })
    .await
}

#[tauri::command]
pub async fn night_schedule(
    app: tauri::AppHandle,
    project_id: i64,
    input: PlanInput,
) -> Result<(), String> {
    crate::blocking(move || {
        {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            schedule_in(&conn, project_id, input, now_ms())?;
        }
        changed(&app, project_id);
        let _ = app.emit("taskgraph-changed", project_id);
        tick(&app);
        Ok(())
    })
    .await
}

/// Annule la nuit : la file est libérée ; si elle tournait, un rapport est produit.
#[tauri::command]
pub async fn night_cancel(app: tauri::AppHandle, project_id: i64) -> Result<(), String> {
    crate::blocking(move || {
        let _g = TICK.lock().unwrap_or_else(|e| e.into_inner());
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let Some(plan) = load_plan(&conn, project_id)? else {
            return Ok(());
        };
        if plan.state == "running" {
            drop(conn);
            let c = crate::open_db(&app.state::<NightState>().db_path)?;
            finish(&app, &c, &plan, "cancelled", now_ms());
        } else {
            clear_plan(&conn, project_id)?;
            drop(conn);
        }
        changed(&app, project_id);
        let _ = app.emit("taskgraph-changed", project_id);
        Ok(())
    })
    .await
}

/// Nuits programmées ou en cours, tous projets (indicateur global).
#[tauri::command]
pub async fn night_active(app: tauri::AppHandle) -> Result<Vec<Plan>, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        all_plans(&conn)
    })
    .await
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredReport {
    pub id: i64,
    pub created_at: i64,
    pub seen: bool,
    pub report: Report,
}

fn load_reports(conn: &Connection, only_unseen: bool) -> Result<Vec<StoredReport>, String> {
    let sql = if only_unseen {
        "SELECT id, created_at, seen, data FROM night_reports WHERE seen = 0 ORDER BY id DESC"
    } else {
        "SELECT id, created_at, seen, data FROM night_reports ORDER BY id DESC LIMIT 30"
    };
    let mut stmt = conn.prepare(sql).map_err(db_err)?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .map_err(db_err)?;
    let mut out = Vec::new();
    for row in rows {
        let (id, created_at, seen, data) = row.map_err(db_err)?;
        if let Ok(report) = serde_json::from_str::<Report>(&data) {
            out.push(StoredReport {
                id,
                created_at,
                seen: seen != 0,
                report,
            });
        }
    }
    Ok(out)
}

/// Rapports non lus (carte de l'Accueil).
#[tauri::command]
pub async fn night_reports(app: tauri::AppHandle) -> Result<Vec<StoredReport>, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        load_reports(&conn, true)
    })
    .await
}

#[tauri::command]
pub async fn night_report_dismiss(app: tauri::AppHandle, id: i64) -> Result<(), String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE night_reports SET seen = 1 WHERE id = ?1",
            params![id],
        )
        .map_err(db_err)?;
        drop(conn);
        let _ = app.emit("night-reports-changed", ());
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn night_report_export(
    app: tauri::AppHandle,
    id: i64,
    lang: String,
) -> Result<String, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let all = load_reports(&conn, false)?;
        let r = all
            .into_iter()
            .find(|r| r.id == id)
            .ok_or("Rapport introuvable")?;
        Ok(to_markdown(&r.report, lang == "en", tz_min()))
    })
    .await
}

/// Debug : décale l'horloge du déclencheur (ms) puis fait un passage.
#[tauri::command]
pub async fn night_debug_clock(app: tauri::AppHandle, offset_ms: i64) -> Result<i64, String> {
    if !cfg!(debug_assertions) {
        return Err("Disponible en debug seulement".into());
    }
    CLOCK_OFFSET.store(offset_ms, Ordering::Relaxed);
    crate::blocking(move || {
        tick(&app);
        Ok(now_ms())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: i64 = 3_600_000;

    fn win(pct: f64, resets_at: Option<i64>) -> quota::QuotaWindow {
        quota::QuotaWindow {
            label: "primary".into(),
            window_minutes: 300,
            used_percent: pct,
            resets_at,
            used: None,
            limit: None,
        }
    }

    fn task(id: i64, ext: &str, status: &str, deps: &[&str]) -> TaskItem {
        TaskItem {
            id,
            project_id: 1,
            ext_id: ext.into(),
            title: ext.into(),
            detail: String::new(),
            deps: deps.iter().map(|d| d.to_string()).collect(),
            status: status.into(),
            agent_id: None,
            tier: None,
            level: 0,
            agent_name: None,
            cost_usd: 0.0,
            duration_secs: None,
        }
    }

    #[test]
    fn heure_locale_suivante() {
        // 2026-01-01 22:00 UTC, fuseau +60 : 23:00 local ; 03:00 local = demain.
        let now = 1_767_304_800_000; // 2026-01-01T22:00:00Z
        let t = next_local(now, 60, 3 * 60);
        assert_eq!(t, now + 4 * H); // 03:00 local = 02:00 UTC le 2
        // Heure déjà passée aujourd'hui, ou égale : demain.
        assert_eq!(next_local(now, 60, 23 * 60), now + 24 * H);
        assert_eq!(next_local(now, 60, 23 * 60 + 1), now + 60_000);
        // Fuseau négatif.
        assert_eq!(next_local(now, -300, 17 * 60 + 30), now + 30 * 60_000);
    }

    #[test]
    fn declencheur_reset_connu_inconnu() {
        let now = 1_000_000_000_000;
        // Reset connu : prioritaire sur l'heure fixe.
        let w = [win(100.0, Some((now + 2 * H) / 1000))];
        assert_eq!(
            trigger(now, 0, &w, Some(180)),
            Some((now + 2 * H, TriggerSource::Quota))
        );
        // Plusieurs fenêtres : l'épuisée l'emporte sur la plus proche.
        let w = [
            win(10.0, Some((now + H) / 1000)),
            win(95.0, Some((now + 9 * H) / 1000)),
        ];
        assert_eq!(trigger(now, 0, &w, None).unwrap().0, now + 9 * H);
        // Aucune épuisée : la plus proche.
        let w = [
            win(10.0, Some((now + 3 * H) / 1000)),
            win(20.0, Some((now + H) / 1000)),
        ];
        assert_eq!(trigger(now, 0, &w, None).unwrap().0, now + H);
        // Reset périmé ou absent : heure fixe, sinon rien.
        let old = [win(100.0, Some((now - H) / 1000)), win(1.0, None)];
        assert_eq!(trigger(now, 0, &old, None), None);
        let (at, src) = trigger(now, 120, &old, Some(3 * 60)).unwrap();
        assert_eq!(src, TriggerSource::Fixed);
        assert_eq!(at, next_local(now, 120, 180));
        assert!(at > now && at - now <= 24 * H);
    }

    #[test]
    fn arret_budget_ou_heure_de_fin() {
        let end = 1_000;
        assert_eq!(stop_reason(10, end, 1.0, 10, Some(2.0), Some(100)), None);
        assert_eq!(
            stop_reason(10, end, 2.0, 10, Some(2.0), None),
            Some(Stop::Budget)
        );
        assert_eq!(
            stop_reason(10, end, 0.0, 100, None, Some(100)),
            Some(Stop::Budget)
        );
        assert_eq!(
            stop_reason(end, end, 0.0, 0, Some(5.0), None),
            Some(Stop::EndTime)
        );
        // Le budget prime sur l'heure de fin.
        assert_eq!(
            stop_reason(end + 1, end, 9.0, 0, Some(5.0), None),
            Some(Stop::Budget)
        );
    }

    #[test]
    fn taches_pretes_de_la_file() {
        let tasks = vec![
            task(1, "T1", "done", &[]),
            task(2, "T2", "todo", &["T1"]),
            task(3, "T3", "todo", &["T2"]),
            task(4, "T4", "todo", &[]),
            task(5, "T5", "todo", &["T9"]),
        ];
        let night: HashSet<i64> = [2, 3, 5].into_iter().collect();
        // T4 est prête mais hors file ; T3 attend T2 ; T5 dépend d'une tâche inconnue.
        assert_eq!(pick_ready(&tasks, &night), vec![2]);
        assert!(!queue_exhausted(&tasks, &night));
        // Rien de prêt ni en cours : file épuisée.
        let tasks = vec![
            task(1, "T1", "failed", &[]),
            task(2, "T2", "blocked", &["T1"]),
        ];
        let night: HashSet<i64> = [2].into_iter().collect();
        assert!(queue_exhausted(&tasks, &night));
        // Une tâche en cours empêche la fin.
        let tasks = vec![
            task(1, "T1", "running", &[]),
            task(2, "T2", "todo", &["T1"]),
        ];
        let night: HashSet<i64> = [1, 2].into_iter().collect();
        assert!(!queue_exhausted(&tasks, &night));
    }

    fn facts(ext: &str, status: &str, stopped: bool, agent: Option<AgentFacts>) -> TaskFacts {
        TaskFacts {
            ext_id: ext.into(),
            title: format!("Tâche {ext}"),
            status: status.into(),
            stopped,
            agent,
        }
    }

    fn agent(cost: f64, tokens: i64, secrets: usize, sev: &str) -> AgentFacts {
        AgentFacts {
            name: "a".into(),
            branch: "psas/a".into(),
            files: 2,
            insertions: 10,
            deletions: 3,
            cost_usd: cost,
            tokens,
            secrets,
            wasted_tokens: 5000,
            waste_severity: sev.into(),
        }
    }

    #[test]
    fn rapport_agrege() {
        let r = build_report(ReportInput {
            project_id: 1,
            project_name: "Démo".into(),
            cli: "claude".into(),
            started_at: Some(1_000),
            finished_at: 1_000 + 90 * MIN_MS,
            stop: "budget".into(),
            budget_usd: Some(5.0),
            budget_tokens: None,
            tasks: vec![
                facts("T1", "done", false, Some(agent(1.5, 1000, 0, "low"))),
                facts("T2", "failed", false, Some(agent(0.5, 200, 2, "high"))),
                facts("T3", "running", true, Some(agent(0.25, 50, 0, "low"))),
                facts("T4", "todo", false, None),
            ],
        });
        assert_eq!((r.done, r.failed, r.not_started), (1, 2, 1));
        assert_eq!(r.tasks[2].outcome, "stopped");
        assert_eq!(r.tasks[3].outcome, "not_started");
        assert!((r.spent_usd - 2.25).abs() < 1e-9);
        assert_eq!(r.tokens, 1250);
        assert_eq!(r.duration_ms, 90 * MIN_MS);
        let kinds: Vec<&str> = r.alerts.iter().map(|a| a.kind.as_str()).collect();
        assert_eq!(kinds, vec!["budget", "secrets", "waste"]);
        assert_eq!(r.alerts[0].value, 1);
        assert_eq!(r.alerts[1].subject, "T2");
        // Fin normale avec tâches bloquées : alerte « non lancées ».
        let r2 = build_report(ReportInput {
            project_id: 1,
            project_name: "Démo".into(),
            cli: "codex".into(),
            started_at: None,
            finished_at: 5,
            stop: "done".into(),
            budget_usd: None,
            budget_tokens: Some(10),
            tasks: vec![facts("T1", "blocked", false, None)],
        });
        assert_eq!(r2.alerts[0].kind, "unlaunched");
        assert_eq!(r2.duration_ms, 0);
    }

    #[test]
    fn markdown_sans_contenu() {
        let r = build_report(ReportInput {
            project_id: 1,
            project_name: "Démo".into(),
            cli: "claude".into(),
            started_at: Some(0),
            finished_at: 3 * H,
            stop: "end_time".into(),
            budget_usd: Some(5.0),
            budget_tokens: None,
            tasks: vec![facts("T1", "done", false, Some(agent(1.0, 10, 1, "low")))],
        });
        let fr = to_markdown(&r, false, 0);
        assert!(fr.contains("# Rapport de nuit — Démo"));
        assert!(fr.contains("1970-01-01 00:00 → 1970-01-01 03:00 (3 h 00 min)"));
        assert!(fr.contains("psas/a"));
        assert!(fr.contains("Secrets détectés"));
        let en = to_markdown(&r, true, 0);
        assert!(en.contains("# Night report — Démo"));
        assert!(en.contains("End time reached"));
    }

    #[test]
    fn programmation_marque_la_file() {
        let conn = Connection::open_in_memory().unwrap();

        crate::projects::init(&conn).unwrap();
        crate::agents::init(&conn).unwrap();
        taskgraph::init(&conn).unwrap();
        init(&conn).unwrap();
        // Un second init ne casse rien (colonne déjà présente).
        init(&conn).unwrap();
        conn.execute(
            "INSERT INTO projects (id, name, path, added_at) VALUES (1, 'p', 'D:/p', 0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_items (project_id, ext_id, title) VALUES (1, 'T1', 'a'), (1, 'T2', 'b')",
            [],
        )
        .unwrap();
        let input = |ids: Vec<i64>, usd| PlanInput {
            cli: "claude".into(),
            budget_usd: usd,
            budget_tokens: None,
            end_min: 7 * 60,
            fixed_min: Some(3 * 60),
            task_ids: ids,
        };
        let now = 1_767_304_800_000;
        assert!(schedule_in(&conn, 1, input(vec![], Some(1.0)), now).is_err());
        assert!(schedule_in(&conn, 1, input(vec![1], None), now).is_err());
        schedule_in(&conn, 1, input(vec![2], Some(1.0)), now).unwrap();
        let p = load_plan(&conn, 1).unwrap().unwrap();
        assert_eq!(p.task_ids, vec![2]);
        assert_eq!(p.state, "scheduled");
        assert!(p.end_at > p.trigger_at);
        assert_eq!(reserved_ids(&conn, 1), [2].into_iter().collect());
        // Une seconde nuit est refusée ; annuler libère la file.
        assert!(schedule_in(&conn, 1, input(vec![1], Some(1.0)), now).is_err());
        clear_plan(&conn, 1).unwrap();
        assert!(reserved_ids(&conn, 1).is_empty());
    }
}
