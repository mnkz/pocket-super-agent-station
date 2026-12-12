//! Budgets durs (M6.2) : un budget en dollars par agent et un par projet et par
//! jour, réglés dans la station du projet.
//!
//! À 80 % : alerte. À 100 % : alerte ; en mode `stop`, les sessions de l'agent
//! (du projet, pour le budget du jour) sont tuées, marquées « arrêtées
//! (budget) », avec un événement dans le chat. Chaque palier ne se déclenche
//! qu'une fois par portée (agent, ou projet et jour).
//!
//! Mesure : la meilleure source disponible. Le direct OTLP (depuis le
//! démarrage de l'app) et les journaux (tout l'historique) mesurent la même
//! dépense : on retient la plus grande des deux, jamais leur somme.

use crate::agents;
use crate::alerts;
use crate::otel::OtelState;
use crate::projects;
use crate::station::{self, StationSettings};
use crate::terminal::{Status, Terminals};
use crate::usage::paths::Resolver;
use crate::usage::query::{self, AgentUsage};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, Ordering};
use tauri::{Emitter, Manager};

pub const WARN_PERCENT: f64 = 80.0;
pub const LIMIT_PERCENT: f64 = 100.0;
/// Marge avant de réarmer un palier (budget relevé, dépense revue à la baisse).
const HYSTERESIS: f64 = 5.0;
const DAY_MS: i64 = 86_400_000;
pub const STOP_REASON: &str = "budget";

// ---------- Jour local ----------

static TZ_MINUTES: AtomicI32 = AtomicI32::new(0);

/// Décalage local par rapport à UTC, communiqué par l'interface (UTC sinon).
pub fn set_tz_minutes(m: i32) {
    TZ_MINUTES.store(m.clamp(-14 * 60, 14 * 60), Ordering::Relaxed);
}

pub fn tz_ms() -> i64 {
    i64::from(TZ_MINUTES.load(Ordering::Relaxed)) * 60_000
}

/// Indice du jour local depuis l'epoch.
pub fn day_index(now_ms: i64) -> i64 {
    (now_ms + tz_ms()).div_euclid(DAY_MS)
}

pub fn day_start_ms(day: i64) -> i64 {
    day * DAY_MS - tz_ms()
}

#[tauri::command]
pub fn set_tz_offset(minutes: i32) {
    set_tz_minutes(minutes);
}

// ---------- Réglages, seuils (purs, testés) ----------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BudgetMode {
    #[default]
    Warn,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    Agent(i64),
    /// Projet et jour local.
    Day(i64, i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Crossing {
    /// 80 % atteints.
    Warn,
    /// 100 % atteints.
    Limit,
}

/// Paliers déjà signalés par portée.
#[derive(Debug, Default)]
pub struct Tracker {
    levels: HashMap<Scope, u8>,
}

fn level_for(percent: f64) -> u8 {
    if percent >= LIMIT_PERCENT {
        2
    } else if percent >= WARN_PERCENT {
        1
    } else {
        0
    }
}

impl Tracker {
    /// Franchissement nouveau, ou rien : un palier ne repart qu'après une
    /// baisse d'au moins `HYSTERESIS` points (budget relevé, par exemple).
    pub fn update(&mut self, scope: Scope, spent: f64, limit: f64) -> Option<Crossing> {
        if limit <= 0.0 {
            self.levels.remove(&scope);
            return None;
        }
        let pct = spent / limit * 100.0;
        let stored = self.levels.entry(scope).or_insert(0);
        let now = level_for(pct);
        if now > *stored {
            *stored = now;
            return Some(if now == 2 {
                Crossing::Limit
            } else {
                Crossing::Warn
            });
        }
        let lowered = level_for(pct + HYSTERESIS);
        if lowered < *stored {
            *stored = lowered;
        }
        None
    }

    /// Oublie les jours révolus et les agents disparus.
    pub fn prune(&mut self, today: i64, agents: &HashSet<i64>) {
        self.levels.retain(|s, _| match s {
            Scope::Agent(a) => agents.contains(a),
            Scope::Day(_, d) => *d == today,
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Notify,
    NotifyAndStop,
}

/// Que faire d'un franchissement : seul le palier de 100 % en mode `stop` arrête.
pub fn decide(crossing: Crossing, mode: BudgetMode) -> Action {
    match (crossing, mode) {
        (Crossing::Limit, BudgetMode::Stop) => Action::NotifyAndStop,
        _ => Action::Notify,
    }
}

// ---------- Dépense ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Métriques OTLP reçues en direct.
    Otlp,
    Logs,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Spent {
    pub usd: f64,
    pub source: Source,
}

/// Meilleure source : le direct s'il a déjà vu plus que les journaux (qui
/// retardent d'un événement), sinon les journaux (qui couvrent l'historique).
pub fn best(otlp: Option<f64>, logs: f64) -> Spent {
    match otlp {
        Some(o) if o > logs => Spent {
            usd: o,
            source: Source::Otlp,
        },
        _ => Spent {
            usd: logs,
            source: Source::Logs,
        },
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentSpent {
    pub agent_id: i64,
    pub name: String,
    pub spent: Spent,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectSpent {
    pub agents: Vec<AgentSpent>,
    /// Dépense du jour, tout le projet (agents et terminal du projet).
    pub day: Spent,
}

pub struct Inputs<'a> {
    pub agents: &'a [(i64, String)],
    /// Journaux, tout l'historique, par agent du projet.
    pub logs_total: &'a [AgentUsage],
    /// Journaux depuis minuit local.
    pub logs_day: &'a [AgentUsage],
    pub live_total: &'a HashMap<i64, f64>,
    pub live_day: &'a HashMap<i64, f64>,
}

fn logs_cost(list: &[AgentUsage], agent: Option<i64>) -> f64 {
    list.iter()
        .filter(|u| u.agent_id == agent)
        .map(|u| u.totals.cost_usd)
        .sum()
}

pub fn project_spent(i: &Inputs) -> ProjectSpent {
    let agents: Vec<AgentSpent> = i
        .agents
        .iter()
        .map(|(id, name)| AgentSpent {
            agent_id: *id,
            name: name.clone(),
            spent: best(
                i.live_total.get(id).copied(),
                logs_cost(i.logs_total, Some(*id)),
            ),
        })
        .collect();
    let mut day = logs_cost(i.logs_day, None);
    let mut live = false;
    for (id, _) in i.agents {
        let d = best(
            i.live_day.get(id).copied(),
            logs_cost(i.logs_day, Some(*id)),
        );
        live |= d.source == Source::Otlp;
        day += d.usd;
    }
    ProjectSpent {
        agents,
        day: Spent {
            usd: day,
            source: if live { Source::Otlp } else { Source::Logs },
        },
    }
}

/// Une mesure à comparer à sa limite.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub scope: Scope,
    pub project_id: i64,
    pub agent_id: Option<i64>,
    pub name: String,
    pub spent: Spent,
    pub limit: f64,
    pub mode: BudgetMode,
}

pub fn checks(project_id: i64, s: &StationSettings, ps: &ProjectSpent, day: i64) -> Vec<Check> {
    let mut out = Vec::new();
    if let Some(limit) = s.agent_budget_usd.filter(|l| *l > 0.0) {
        for a in &ps.agents {
            out.push(Check {
                scope: Scope::Agent(a.agent_id),
                project_id,
                agent_id: Some(a.agent_id),
                name: a.name.clone(),
                spent: a.spent,
                limit,
                mode: s.budget_mode,
            });
        }
    }
    if let Some(limit) = s.day_budget_usd.filter(|l| *l > 0.0) {
        out.push(Check {
            scope: Scope::Day(project_id, day),
            project_id,
            agent_id: None,
            name: String::new(),
            spent: ps.day,
            limit,
            mode: s.budget_mode,
        });
    }
    out
}

// ---------- Évaluation sur la base ----------

struct ProjectEval {
    project_id: i64,
    project_name: String,
    settings: StationSettings,
    spent: ProjectSpent,
}

fn eval_project(
    conn: &Connection,
    otel: &OtelState,
    project: &projects::Project,
    now: i64,
    full_history: bool,
) -> Result<ProjectEval, String> {
    let settings = station::load(conn, project.id)?;
    let agents: Vec<(i64, String)> = agents::list(conn, project.id)?
        .into_iter()
        .map(|a| (a.id, a.name))
        .collect();
    let resolver = Resolver::load(conn)?;
    let day = day_index(now);
    let wants_total = full_history || settings.agent_budget_usd.is_some();
    let logs_total = if wants_total {
        let g = query::load_groups(conn, None)?;
        query::by_agent(&g, &resolver, project.id, &agents)
    } else {
        Vec::new()
    };
    let g = query::load_groups(conn, Some(day_start_ms(day)))?;
    let logs_day = query::by_agent(&g, &resolver, project.id, &agents);
    let spent = project_spent(&Inputs {
        agents: &agents,
        logs_total: if wants_total { &logs_total } else { &logs_day },
        logs_day: &logs_day,
        live_total: &otel.totals(),
        live_day: &otel.day_costs(day),
    });
    Ok(ProjectEval {
        project_id: project.id,
        project_name: project.name.clone(),
        settings,
        spent,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentBudget {
    pub agent_id: i64,
    pub spent_usd: f64,
    pub source: Source,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetStatus {
    pub agent_limit_usd: Option<f64>,
    pub day_limit_usd: Option<f64>,
    pub mode: BudgetMode,
    pub day_spent_usd: f64,
    pub day_source: Source,
    pub agents: Vec<AgentBudget>,
}

pub fn status(
    conn: &Connection,
    otel: &OtelState,
    project_id: i64,
    now: i64,
) -> Result<BudgetStatus, String> {
    let project = projects::list(conn)?
        .into_iter()
        .find(|p| p.id == project_id)
        .ok_or("Projet introuvable")?;
    let e = eval_project(conn, otel, &project, now, true)?;
    Ok(BudgetStatus {
        agent_limit_usd: e.settings.agent_budget_usd,
        day_limit_usd: e.settings.day_budget_usd,
        mode: e.settings.budget_mode,
        day_spent_usd: e.spent.day.usd,
        day_source: e.spent.day.source,
        agents: e
            .spent
            .agents
            .iter()
            .map(|a| AgentBudget {
                agent_id: a.agent_id,
                spent_usd: a.spent.usd,
                source: a.spent.source,
            })
            .collect(),
    })
}

// ---------- État et déclenchement ----------

pub struct BudgetState {
    tracker: Mutex<Tracker>,
    db_path: PathBuf,
}

impl BudgetState {
    pub fn new(db_path: PathBuf) -> Self {
        Self {
            tracker: Mutex::new(Tracker::default()),
            db_path,
        }
    }
}

/// Évalue tous les budgets et agit sur les franchissements. Appelée après
/// chaque lot d'événements d'usage et chaque réception OTLP.
pub fn check(app: &tauri::AppHandle) {
    let Some(state) = app.try_state::<BudgetState>() else {
        return;
    };
    let Ok(conn) = crate::open_db(&state.db_path) else {
        return;
    };
    let Ok(list) = projects::list(&conn) else {
        return;
    };
    let now = crate::usage::ingest::now_ms();
    let day = day_index(now);
    let otel = app.state::<OtelState>();
    let mut hits: Vec<(Check, Crossing, String)> = Vec::new();
    let mut alive: HashSet<i64> = HashSet::new();
    for p in &list {
        let Ok(e) = eval_project(&conn, &otel, p, now, false) else {
            continue;
        };
        alive.extend(e.spent.agents.iter().map(|a| a.agent_id));
        let mut t = state.tracker.lock().unwrap_or_else(|x| x.into_inner());
        for c in checks(e.project_id, &e.settings, &e.spent, day) {
            if let Some(x) = t.update(c.scope, c.spent.usd, c.limit) {
                hits.push((c, x, e.project_name.clone()));
            }
        }
    }
    state
        .tracker
        .lock()
        .unwrap_or_else(|x| x.into_inner())
        .prune(day, &alive);
    for (c, crossing, project_name) in hits {
        apply(app, &conn, &c, crossing, &project_name);
    }
}

/// Sessions en cours à arrêter pour une portée.
fn running_sessions(app: &tauri::AppHandle, c: &Check) -> Vec<u32> {
    app.state::<Terminals>()
        .list()
        .into_iter()
        .filter(|s| s.status == Status::Running && s.project_id == c.project_id)
        .filter(|s| match c.agent_id {
            Some(a) => s.agent_id == Some(a),
            None => s.agent_id.is_some(),
        })
        .map(|s| s.session_id)
        .collect()
}

fn apply(
    app: &tauri::AppHandle,
    conn: &Connection,
    c: &Check,
    crossing: Crossing,
    project_name: &str,
) {
    let action = decide(crossing, c.mode);
    let mut stopped_agents: Vec<(i64, String)> = Vec::new();
    if action == Action::NotifyAndStop {
        let terminals = app.state::<Terminals>();
        for id in running_sessions(app, c) {
            let agent = terminals
                .list()
                .into_iter()
                .find(|s| s.session_id == id)
                .and_then(|s| s.agent_id);
            if terminals.kill_with_reason(id, Some(STOP_REASON)).is_ok()
                && let Some(a) = agent
                && !stopped_agents.iter().any(|(x, _)| *x == a)
            {
                let name = agents::get(conn, a).map(|x| x.name).unwrap_or_default();
                stopped_agents.push((a, name));
            }
        }
    }
    let label = if c.name.is_empty() {
        project_name
    } else {
        &c.name
    };
    alerts::budget_alert(
        app,
        c.agent_id,
        label,
        crossing == Crossing::Limit,
        c.agent_id.is_none(),
        c.spent.usd,
        c.limit,
        action == Action::NotifyAndStop,
    );
    for (aid, name) in stopped_agents {
        let meta = serde_json::json!({
            "name": name, "spentUsd": c.spent.usd, "limitUsd": c.limit,
            "scope": if c.agent_id.is_some() { "agent" } else { "day" },
        });
        if crate::chat::add(
            conn,
            c.project_id,
            crate::chat::ROLE_EVENT,
            &name,
            Some(aid),
            crate::chat::KIND_BUDGET,
            Some(&meta),
        )
        .is_ok()
        {
            let _ = app.emit("chat-changed", c.project_id);
        }
    }
    let _ = app.emit("budget-changed", c.project_id);
}

#[tauri::command]
pub async fn budget_status(app: tauri::AppHandle, project_id: i64) -> Result<BudgetStatus, String> {
    crate::blocking(move || {
        let db = app.state::<projects::Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        status(
            &conn,
            &app.state::<OtelState>(),
            project_id,
            crate::usage::ingest::now_ms(),
        )
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::query::Totals;

    fn usage(agent: Option<i64>, cost: f64) -> AgentUsage {
        AgentUsage {
            agent_id: agent,
            name: None,
            totals: Totals {
                cost_usd: cost,
                ..Totals::default()
            },
            sessions: 0,
        }
    }

    #[test]
    fn seuils_80_puis_100_une_seule_fois() {
        let mut t = Tracker::default();
        let s = Scope::Agent(1);
        assert_eq!(t.update(s, 7.9, 10.0), None);
        assert_eq!(t.update(s, 8.0, 10.0), Some(Crossing::Warn));
        assert_eq!(t.update(s, 9.0, 10.0), None);
        assert_eq!(t.update(s, 10.0, 10.0), Some(Crossing::Limit));
        // Pas de double déclenchement, même en continuant à dépenser.
        assert_eq!(t.update(s, 10.0, 10.0), None);
        assert_eq!(t.update(s, 25.0, 10.0), None);
        // Rebond autour du seuil : toujours rien.
        assert_eq!(t.update(s, 9.8, 10.0), None);
        assert_eq!(t.update(s, 10.2, 10.0), None);
        // Saut direct à 100 % : un seul franchissement, le plus haut.
        let mut t2 = Tracker::default();
        assert_eq!(t2.update(s, 12.0, 10.0), Some(Crossing::Limit));
        assert_eq!(t2.update(s, 13.0, 10.0), None);
    }

    #[test]
    fn rearmement_apres_relevement_du_budget() {
        let mut t = Tracker::default();
        let s = Scope::Agent(1);
        assert_eq!(t.update(s, 10.0, 10.0), Some(Crossing::Limit));
        // Budget relevé à 100 : on descend sous 75 %, puis un nouveau franchissement compte.
        assert_eq!(t.update(s, 10.0, 100.0), None);
        assert_eq!(t.update(s, 85.0, 100.0), Some(Crossing::Warn));
        // Budget retiré : état oublié.
        assert_eq!(t.update(s, 85.0, 0.0), None);
        assert_eq!(t.update(s, 85.0, 100.0), Some(Crossing::Warn));
    }

    #[test]
    fn portees_independantes_et_nouveau_jour() {
        let mut t = Tracker::default();
        assert_eq!(t.update(Scope::Agent(1), 9.0, 10.0), Some(Crossing::Warn));
        assert_eq!(t.update(Scope::Agent(2), 9.0, 10.0), Some(Crossing::Warn));
        assert_eq!(
            t.update(Scope::Day(1, 100), 11.0, 10.0),
            Some(Crossing::Limit)
        );
        assert_eq!(t.update(Scope::Day(1, 100), 12.0, 10.0), None);
        // Le lendemain, le même projet peut se redéclencher.
        assert_eq!(
            t.update(Scope::Day(1, 101), 11.0, 10.0),
            Some(Crossing::Limit)
        );
        t.prune(101, &HashSet::from([1]));
        assert_eq!(t.update(Scope::Agent(2), 9.0, 10.0), Some(Crossing::Warn));
        assert_eq!(t.update(Scope::Day(1, 101), 12.0, 10.0), None);
    }

    #[test]
    fn mode_warn_alerte_mode_stop_arrete_a_100() {
        use Action::{Notify, NotifyAndStop};
        assert_eq!(decide(Crossing::Warn, BudgetMode::Warn), Notify);
        assert_eq!(decide(Crossing::Warn, BudgetMode::Stop), Notify);
        assert_eq!(decide(Crossing::Limit, BudgetMode::Warn), Notify);
        assert_eq!(decide(Crossing::Limit, BudgetMode::Stop), NotifyAndStop);
        assert_eq!(BudgetMode::default(), BudgetMode::Warn);
    }

    #[test]
    fn meilleure_source_sans_double_comptage() {
        // Direct plus avancé que les journaux : direct.
        assert_eq!(
            best(Some(3.0), 2.0),
            Spent {
                usd: 3.0,
                source: Source::Otlp
            }
        );
        // Journaux plus gros (historique d'avant le démarrage) : journaux, pas la somme.
        assert_eq!(
            best(Some(1.0), 2.0),
            Spent {
                usd: 2.0,
                source: Source::Logs
            }
        );
        assert_eq!(
            best(None, 2.0),
            Spent {
                usd: 2.0,
                source: Source::Logs
            }
        );
    }

    #[test]
    fn depense_du_projet_et_controles() {
        let agents = vec![(1, "un".to_string()), (2, "deux".to_string())];
        let logs_total = [usage(Some(1), 2.0), usage(Some(2), 1.0), usage(None, 0.5)];
        let logs_day = [usage(Some(1), 1.0), usage(Some(2), 0.5), usage(None, 0.25)];
        let live_total = HashMap::from([(1, 3.0)]);
        let live_day = HashMap::from([(1, 1.5)]);
        let ps = project_spent(&Inputs {
            agents: &agents,
            logs_total: &logs_total,
            logs_day: &logs_day,
            live_total: &live_total,
            live_day: &live_day,
        });
        assert_eq!(
            ps.agents[0].spent,
            Spent {
                usd: 3.0,
                source: Source::Otlp
            }
        );
        assert_eq!(
            ps.agents[1].spent,
            Spent {
                usd: 1.0,
                source: Source::Logs
            }
        );
        // Jour : agent 1 direct (1,5), agent 2 journaux (0,5), terminal du projet (0,25).
        assert!((ps.day.usd - 2.25).abs() < 1e-9);
        assert_eq!(ps.day.source, Source::Otlp);

        let s = StationSettings {
            agent_budget_usd: Some(2.5),
            day_budget_usd: Some(2.0),
            budget_mode: BudgetMode::Stop,
            ..StationSettings::default()
        };
        let c = checks(9, &s, &ps, 100);
        assert_eq!(c.len(), 3);
        assert_eq!(c[0].scope, Scope::Agent(1));
        assert_eq!(c[0].limit, 2.5);
        assert_eq!(c[2].scope, Scope::Day(9, 100));
        assert_eq!(c[2].mode, BudgetMode::Stop);
        // Sans budget : aucun contrôle.
        assert!(checks(9, &StationSettings::default(), &ps, 100).is_empty());
    }

    #[test]
    fn jour_local() {
        set_tz_minutes(120);
        // 23:30 UTC = 01:30 le lendemain à UTC+2.
        let now = 5 * DAY_MS + 23 * 3_600_000 + 30 * 60_000;
        assert_eq!(day_index(now), 6);
        assert_eq!(day_start_ms(6), 6 * DAY_MS - 2 * 3_600_000);
        set_tz_minutes(0);
        assert_eq!(day_index(now), 5);
    }
}
