//! Banc de mesure : mêmes tâches courtes lancées avec une CLI brute
//! (`baseline`) puis avec les leviers de la station (`optimized`), pour
//! comparer tokens, durée et taux de réussite. Exécution séquentielle,
//! annulable, résultats dans `bench_results`.
//!
//! Un vrai run consomme le quota des CLI : il ne démarre que sur demande
//! explicite. Les tests et l'E2E utilisent la CLI factice (`fake`, debug).

pub(crate) mod fake;
pub(crate) mod fixture;
mod fixture_files;
pub mod matrix;
mod parse;
mod process;
pub mod stats;
mod store;
pub(crate) mod suites;
pub(crate) mod tasks;
pub(crate) mod variants;

use crate::projects::Db;
use crate::routing::{Routing, Tier};
use crate::usage::{self, ingest, paths, pricing};
use parse::Tokens;
use rusqlite::Connection;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use store::BenchResult;
use tasks::Task;
use tauri::{Emitter, Manager};

pub use store::init;

pub const PROGRESS_EVENT: &str = "bench-progress";
const MAX_REPS: u32 = 10;

#[derive(Default)]
pub struct BenchState {
    cancel: Arc<AtomicBool>,
    running: Arc<Mutex<Option<i64>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub task_idx: usize,
    pub cli: String,
    pub variant: String,
    pub rep: u32,
}

/// Ordre d'exécution : tâche, CLI, répétition, variante. Les deux variantes
/// d'une même répétition se suivent, pour qu'une dérive (charge, quota) touche
/// les deux de la même façon.
pub fn build_jobs(tasks: &[usize], clis: &[String], variants: &[String], reps: u32) -> Vec<Job> {
    let mut jobs = Vec::new();
    for &task_idx in tasks {
        for cli in clis {
            for rep in 1..=reps {
                for variant in variants {
                    jobs.push(Job {
                        task_idx,
                        cli: cli.clone(),
                        variant: variant.clone(),
                        rep,
                    });
                }
            }
        }
    }
    jobs
}

/// Plafonds d'un vrai run. Sans plafond, tout est à `None`.
#[derive(Debug, Clone, Default)]
pub struct Caps {
    /// Hausse maximale du % hebdomadaire de la CLI depuis le départ.
    pub quota_pct: Option<f64>,
    /// Coût estimé maximal (somme des exécutions terminées), en $.
    pub cost_usd: Option<f64>,
    /// % hebdomadaire de chaque CLI au départ (absent = pas de donnée).
    pub quota_start: BTreeMap<String, f64>,
    /// Avertissement à émettre au début du run.
    pub warning: Option<String>,
}

/// % hebdomadaire (fenêtre la plus longue) du dernier instantané de la CLI,
/// lu dans `usage_quota` (alimentée par le relais statusline).
pub fn weekly_pct(conn: &Connection, cli: &str) -> Option<f64> {
    let snap = usage::store::load_rate(conn, cli).ok().flatten()?;
    [snap.primary, snap.secondary]
        .into_iter()
        .flatten()
        .max_by_key(|w| w.window_minutes)
        .map(|w| w.used_percent)
}

/// Les plafonds sont-ils atteints avant la prochaine exécution ?
fn cap_reached(caps: &Caps, cli: &str, spent: f64, pct_now: &dyn Fn(&str) -> Option<f64>) -> bool {
    if let (Some(cap), Some(start)) = (caps.quota_pct, caps.quota_start.get(cli))
        && let Some(now) = pct_now(cli)
        && now - start >= cap
    {
        return true;
    }
    caps.cost_usd.is_some_and(|c| spent >= c)
}

pub struct Cfg {
    pub root: PathBuf,
    pub run_id: i64,
    pub cli_paths: BTreeMap<String, PathBuf>,
    pub db_path: PathBuf,
    pub home: Option<PathBuf>,
    pub fake_delay: Duration,
    /// Table de routage des modèles (réglages), pour la variante `routed`.
    pub routing: Routing,
    /// Dossiers des suites externes (`ponytail`, `swebench`).
    pub suites: suites::Env,
    pub caps: Caps,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentJob {
    pub task_id: String,
    pub cli_id: String,
    pub variant: String,
    pub rep: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub run_id: i64,
    pub done: usize,
    pub total: usize,
    /// `running`, `done`, `cancelled`, `capped` (plafond de quota ou de coût
    /// atteint, résultats acquis gardés) ou `error`.
    pub status: &'static str,
    pub current: Option<CurrentJob>,
    pub result: Option<BenchResult>,
    pub error: Option<String>,
    /// Avertissement non bloquant (ex. aucune donnée de quota).
    pub warning: Option<String>,
}

fn tail(s: &str, max: usize) -> String {
    let t = s.trim();
    let n = t.chars().count();
    if n <= max {
        t.to_string()
    } else {
        t.chars().skip(n - max).collect()
    }
}

type EventRow = (String, i64, i64, i64, i64);

/// Somme des événements de journal dont le cwd est le dépôt du run.
fn sum_under(rows: &[EventRow], dir: &Path) -> Option<Tokens> {
    let ci = cfg!(windows);
    let base = paths::normalize_with(&dir.to_string_lossy(), ci);
    let mut t = Tokens::default();
    let mut any = false;
    for (cwd, i, o, cr, cw) in rows {
        if paths::is_under(&paths::normalize_with(cwd, ci), &base) {
            any = true;
            t.input += i;
            t.output += o;
            t.cache_read += cr;
            t.cache_write += cw;
        }
    }
    any.then_some(t)
}

/// Repli : tokens lus dans les journaux de la CLI (module `usage`), filtrés
/// sur le dossier du run. Les journaux arrivent parfois avec un léger retard.
fn log_tokens(cfg: &Cfg, cli: &str, dir: &Path, since_ms: i64) -> Option<Tokens> {
    let home = cfg.home.as_ref()?;
    let mut conn = Connection::open(&cfg.db_path).ok()?;
    conn.busy_timeout(Duration::from_secs(5)).ok()?;
    let roots = ingest::Roots::from_home(home);
    for attempt in 0..4 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(1));
        }
        let _ = ingest::scan(&mut conn, &roots, since_ms - 5_000);
        let rows: Vec<EventRow> = conn
            .prepare(
                "SELECT cwd, input, output, cache_read, cache_write
                 FROM usage_events WHERE cli_id = ?1 AND ts >= ?2",
            )
            .and_then(|mut s| {
                s.query_map(rusqlite::params![cli, since_ms - 5_000], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?
                .collect::<Result<_, _>>()
            })
            .unwrap_or_default();
        if let Some(t) = sum_under(&rows, dir) {
            return Some(t);
        }
    }
    None
}

/// Modèle le plus utilisé dans les journaux de la CLI pour ce dossier de run.
fn log_model(cfg: &Cfg, cli: &str, dir: &Path, since_ms: i64) -> Option<String> {
    let home = cfg.home.as_ref()?;
    let mut conn = Connection::open(&cfg.db_path).ok()?;
    conn.busy_timeout(Duration::from_secs(5)).ok()?;
    let _ = ingest::scan(&mut conn, &ingest::Roots::from_home(home), since_ms - 5_000);
    let rows: Vec<(String, String, i64)> = conn
        .prepare(
            "SELECT cwd, model, input + output + cache_read + cache_write
             FROM usage_events WHERE cli_id = ?1 AND ts >= ?2 AND model <> ''",
        )
        .and_then(|mut s| {
            s.query_map(rusqlite::params![cli, since_ms - 5_000], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<Result<_, _>>()
        })
        .ok()?;
    main_model_under(&rows, dir)
}

/// Modèle qui pèse le plus (tokens) parmi les événements du dossier du run.
fn main_model_under(rows: &[(String, String, i64)], dir: &Path) -> Option<String> {
    let ci = cfg!(windows);
    let base = paths::normalize_with(&dir.to_string_lossy(), ci);
    let mut weight: BTreeMap<&str, i64> = BTreeMap::new();
    for (cwd, model, tokens) in rows {
        if paths::is_under(&paths::normalize_with(cwd, ci), &base) {
            *weight.entry(model.as_str()).or_default() += tokens;
        }
    }
    weight
        .into_iter()
        .max_by_key(|(_, w)| *w)
        .map(|(m, _)| m.to_string())
}

/// Exécute une ligne du banc : fixture, plan, CLI, mesures, validation.
pub fn execute(job: &Job, task: &Task, cfg: &Cfg, cancel: &AtomicBool) -> BenchResult {
    let dir = cfg.root.join(format!(
        "{}-{}-{}-{}",
        task.id, job.cli, job.variant, job.rep
    ));
    let mut res = BenchResult {
        id: 0,
        run_id: cfg.run_id,
        task_id: task.id.clone(),
        cli_id: job.cli.clone(),
        variant: job.variant.clone(),
        rep: job.rep,
        input: 0,
        output: 0,
        cache_read: 0,
        cache_write: 0,
        tokens: 0,
        cost_usd: None,
        duration_ms: 0,
        success: false,
        detail: String::new(),
        source: "none".into(),
        error: String::new(),
        model: String::new(),
        src_loc: None,
        created_at: ingest::now_ms(),
    };
    // Suites externes : dépôt récupéré à la demande, prompt connu après préparation.
    let external = suites::is_external(task);
    let prepared = if external {
        suites::prepare(task, &dir, &cfg.suites)
    } else {
        tasks::generate(task, &dir).map(|()| task.clone())
    };
    let task = match &prepared {
        Ok(t) => t,
        Err(e) => {
            res.error = e.clone();
            return res;
        }
    };
    let pony = if variants::needs_ponytail(&job.variant) {
        match suites::ponytail::skill_text(&cfg.suites) {
            Ok(t) => Some(t),
            Err(e) => {
                res.error = e;
                return res;
            }
        }
    } else {
        None
    };
    let plan = variants::plan_full(
        &job.variant,
        &job.cli,
        task,
        &cfg.routing,
        pony.as_deref(),
        Some(&cfg.root.join("compact.db")),
        Some(&dir),
    )
    .and_then(|p| tasks::write_files(&dir, &p.files).map(|()| p))
    .and_then(|p| {
        if external {
            // Les fichiers du plan (AGENTS.md…) ne comptent pas dans le diff.
            suites::rebase(&dir)?;
        }
        Ok(p)
    });
    let plan = match plan {
        Ok(p) => p,
        Err(e) => {
            res.error = e;
            return res;
        }
    };
    let requested = variants::model_in_args(&plan.args).map(str::to_string);
    let started = Instant::now();
    let start_ms = ingest::now_ms();
    let outcome: Result<(String, String), String> = if job.cli == fake::FAKE_ID {
        if fake::enabled() {
            fake::run(
                task,
                &job.variant,
                job.rep,
                &dir,
                cancel,
                cfg.fake_delay,
                fake::Opts {
                    model: requested.as_deref(),
                    gold: external.then_some(&|d: &Path| suites::gold(task, d, &cfg.suites)),
                },
            )
            .map(|s| (s, String::new()))
        } else {
            Err("CLI factice réservée au mode debug".into())
        }
    } else if let Some(program) = cfg.cli_paths.get(&job.cli) {
        let timeout = Duration::from_secs(task.timeout_secs);
        process::run(program, &plan.args, &dir, timeout, cancel).and_then(|o| {
            if o.cancelled {
                Err("cancelled".into())
            } else if o.timed_out {
                Err(format!("Délai dépassé ({} s)", task.timeout_secs))
            } else if o.code != Some(0) && o.stdout.trim().is_empty() {
                Err(format!(
                    "Code de sortie {:?} : {}",
                    o.code,
                    tail(&o.stderr, 300)
                ))
            } else {
                Ok((o.stdout, o.stderr))
            }
        })
    } else {
        Err(format!("CLI introuvable : {}", job.cli))
    };
    res.duration_ms = started.elapsed().as_millis() as i64;
    let (stdout, stderr) = match outcome {
        Ok(v) => v,
        Err(e) => {
            res.error = e;
            (String::new(), String::new())
        }
    };
    let parsed = parse::parse(&job.cli, &stdout);
    if res.error.is_empty() && parsed.is_error {
        res.error = format!("La CLI signale une erreur : {}", tail(&stderr, 200));
    }
    let tokens = if let Some(t) = parsed.tokens {
        res.source = if job.cli == fake::FAKE_ID {
            "fake"
        } else {
            "cli"
        }
        .into();
        Some(t)
    } else if usage::SUPPORTED.contains(&job.cli.as_str()) && res.error != "cancelled" {
        let t = log_tokens(cfg, &job.cli, &dir, start_ms);
        if t.is_some() {
            res.source = "log".into();
        }
        t
    } else {
        None
    };
    if let Some(t) = tokens {
        res.input = t.input;
        res.output = t.output;
        res.cache_read = t.cache_read;
        res.cache_write = t.cache_write;
        res.tokens = t.total();
    }
    res.cost_usd = parsed.cost_usd;
    // Modèle réellement utilisé : sortie JSON, sinon journaux, sinon celui qu'on a demandé.
    res.model = parsed
        .model
        .clone()
        .or_else(|| {
            (usage::SUPPORTED.contains(&job.cli.as_str()) && res.error != "cancelled")
                .then(|| log_model(cfg, &job.cli, &dir, start_ms))
                .flatten()
        })
        .or(requested)
        .unwrap_or_default();
    if external {
        // Une CLI en échec ou annulée n'a rien produit à noter.
        if res.error != "cancelled" {
            let e = suites::evaluate(task, &dir, &cfg.suites);
            res.success = e.ok;
            res.detail = e.detail;
            if !e.ok {
                // Réponse finale de la CLI (tronquée) : comprendre un échec sans rejouer.
                let reply: String = parsed.text.chars().take(600).collect();
                res.detail = format!("{}\n--- réponse ---\n{reply}", res.detail);
            }
            res.src_loc = e.src_loc;
        }
        return res;
    }
    let v = tasks::validate(task, &dir, &format!("{}\n{}", parsed.text, stdout));
    res.success = v.ok;
    res.detail = v.failed.join("\n");
    res
}

/// Boucle séquentielle : tâches dans l'ordre de `jobs`, arrêt dès l'annulation
/// (la ligne en cours n'est pas enregistrée). Renvoie le statut final.
pub fn run_all(
    tasks: &[Task],
    jobs: &[Job],
    cfg: &Cfg,
    cancel: &AtomicBool,
    save: &dyn Fn(&BenchResult) -> Result<i64, String>,
    emit: &dyn Fn(Progress),
) -> &'static str {
    let total = jobs.len();
    let progress = |done: usize, status: &'static str| Progress {
        run_id: cfg.run_id,
        done,
        total,
        status,
        current: None,
        result: None,
        error: None,
        warning: None,
    };
    let quota_db = (cfg.caps.quota_pct.is_some() && !cfg.caps.quota_start.is_empty())
        .then(|| Connection::open(&cfg.db_path).ok())
        .flatten();
    let pct_now = |cli: &str| quota_db.as_ref().and_then(|c| weekly_pct(c, cli));
    let mut spent = 0.0_f64;
    if let Some(w) = &cfg.caps.warning {
        emit(Progress {
            warning: Some(w.clone()),
            ..progress(0, "running")
        });
    }
    for (i, job) in jobs.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            emit(progress(i, "cancelled"));
            return "cancelled";
        }
        if cap_reached(&cfg.caps, &job.cli, spent, &pct_now) {
            emit(progress(i, "capped"));
            return "capped";
        }
        let task = &tasks[job.task_idx];
        emit(Progress {
            current: Some(CurrentJob {
                task_id: task.id.clone(),
                cli_id: job.cli.clone(),
                variant: job.variant.clone(),
                rep: job.rep,
            }),
            ..progress(i, "running")
        });
        let mut res = execute(job, task, cfg, cancel);
        if cancel.load(Ordering::SeqCst) {
            emit(progress(i, "cancelled"));
            return "cancelled";
        }
        spent += res.cost_usd.unwrap_or(0.0);
        match save(&res) {
            Ok(id) => res.id = id,
            Err(e) => {
                emit(Progress {
                    error: Some(e),
                    ..progress(i, "error")
                });
                return "error";
            }
        }
        emit(Progress {
            result: Some(res),
            ..progress(i + 1, "running")
        });
    }
    emit(progress(total, "done"));
    "done"
}

// ---- Estimation ----

/// Prix moyen grossier en $ par million de tokens (cache compris), pour une
/// CLI dont on ne connaît pas le modèle.
fn blended_price(cli: &str) -> f64 {
    crate::adapters::get(cli).map_or(0.0, |a| a.blended_price)
}

/// Répartition des tokens d'une exécution, calée sur les runs réels de claude
/// (surtout du cache lu) : entrée, sortie, cache lu, cache écrit.
const MIX: (f64, f64, f64, f64) = (0.08, 0.07, 0.75, 0.10);

/// Prix en $ par million de tokens d'un modèle (alias de CLI compris), `None`
/// si la table de prix ne le connaît pas.
fn model_price(model: &str) -> Option<f64> {
    let p = pricing::price_for(&pricing::resolve_alias(model))?;
    Some(MIX.0 * p.input + MIX.1 * p.output + MIX.2 * p.cache_read + MIX.3 * p.cache_write)
}

/// Prix d'une exécution : modèle imposé par la variante, sinon modèle du niveau
/// `standard` de la table (hypothèse : la CLI utilise son modèle courant),
/// sinon prix moyen de la CLI.
fn run_price(cli: &str, forced: Option<&str>, routing: &Routing) -> f64 {
    let table_cli = if cli == fake::FAKE_ID { "claude" } else { cli };
    forced
        .map(str::to_string)
        .or_else(|| routing.model(table_cli, Tier::Standard))
        .and_then(|m| model_price(&m))
        .unwrap_or_else(|| blended_price(cli))
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CliEstimate {
    pub cli_id: String,
    pub runs: usize,
    pub tokens: u64,
    pub usd: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Estimate {
    pub runs: usize,
    pub tokens: u64,
    pub usd: f64,
    pub per_cli: Vec<CliEstimate>,
    /// Coût estimé par variante, tous CLI confondus.
    pub per_variant: BTreeMap<String, f64>,
}

pub fn estimate(
    tasks: &[&Task],
    clis: &[String],
    variants: &[String],
    reps: u32,
    routing: &Routing,
) -> Estimate {
    let mut per_variant: BTreeMap<String, f64> = BTreeMap::new();
    let per_cli: Vec<CliEstimate> = clis
        .iter()
        .map(|c| {
            let mut usd = 0.0;
            let mut tokens = 0u64;
            for v in variants {
                for t in tasks {
                    let forced = variants::variant_model(v, c, t, routing);
                    let n = t.est_tokens * u64::from(reps);
                    let cost = n as f64 / 1_000_000.0
                        * if c == fake::FAKE_ID {
                            0.0
                        } else {
                            run_price(c, forced.as_deref(), routing)
                        };
                    tokens += n;
                    usd += cost;
                    *per_variant.entry(v.clone()).or_default() += cost;
                }
            }
            CliEstimate {
                cli_id: c.clone(),
                runs: tasks.len() * variants.len() * reps as usize,
                tokens,
                usd,
            }
        })
        .collect();
    Estimate {
        runs: per_cli.iter().map(|c| c.runs).sum(),
        tokens: per_cli.iter().map(|c| c.tokens).sum(),
        usd: per_cli.iter().map(|c| c.usd).sum(),
        per_cli,
        per_variant,
    }
}

// ---- Commandes ----

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskInfo {
    id: String,
    title: tasks::Title,
    kind: String,
    /// Classe d'agent : `mechanical`, `dev`, `question`, `review` ou `tests`.
    class: String,
    /// `mini` (petits dépôts) ou `shop` (dépôt réaliste).
    suite: String,
    est_tokens: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskList {
    tasks: Vec<TaskInfo>,
    variants: Vec<variants::VariantDef>,
    /// La CLI factice est disponible (builds debug).
    fake: bool,
}

#[tauri::command]
pub fn bench_list_tasks() -> Result<TaskList, String> {
    Ok(TaskList {
        tasks: tasks::load_all()?
            .into_iter()
            .map(|t| TaskInfo {
                id: t.id,
                title: t.title,
                kind: t.kind,
                class: t.class,
                suite: t.suite,
                est_tokens: t.est_tokens,
            })
            .collect(),
        variants: variants::variants(),
        fake: fake::enabled(),
    })
}

fn select_tasks(all: Vec<Task>, ids: &Option<Vec<String>>) -> Result<Vec<Task>, String> {
    let sel: Vec<Task> = match ids {
        None => all,
        Some(ids) => all.into_iter().filter(|t| ids.contains(&t.id)).collect(),
    };
    if sel.is_empty() {
        return Err("Aucune tâche sélectionnée".into());
    }
    Ok(sel)
}

fn check_inputs(clis: &[String], variants: &[String], reps: u32) -> Result<(), String> {
    if clis.is_empty() || variants.is_empty() {
        return Err("Choisis au moins une CLI et une variante".into());
    }
    if !(1..=MAX_REPS).contains(&reps) {
        return Err(format!("Répétitions : 1 à {MAX_REPS}"));
    }
    let known = variants::variants();
    for v in variants {
        if !known.iter().any(|k| k.id == v) {
            return Err(format!("Variante inconnue : {v}"));
        }
    }
    Ok(())
}

/// Refuse un lancement dont une variante exige une variable d'environnement
/// absente (`bare` sans ANTHROPIC_API_KEY : OAuth est ignoré, tout échouerait).
fn check_env(
    clis: &[String],
    variants: &[String],
    get: impl Fn(&str) -> Option<String>,
) -> Result<(), String> {
    for c in clis {
        for v in variants {
            if let Some(var) = variants::required_env(v, c)
                && get(var).is_none_or(|x| x.trim().is_empty())
            {
                return Err(format!(
                    "La variante « {v} » exige {var} (le mode bare ignore la connexion OAuth)"
                ));
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub fn bench_estimate(
    app: tauri::AppHandle,
    clis: Vec<String>,
    variants: Vec<String>,
    reps: u32,
    task_ids: Option<Vec<String>>,
) -> Result<Estimate, String> {
    check_inputs(&clis, &variants, reps)?;
    let tasks = select_tasks(tasks::load_all()?, &task_ids)?;
    let refs: Vec<&Task> = tasks.iter().collect();
    let routing = {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        crate::settings::load(&conn)?.routing
    };
    Ok(estimate(&refs, &clis, &variants, reps, &routing))
}

#[tauri::command]
pub async fn bench_start(
    app: tauri::AppHandle,
    clis: Vec<String>,
    variants: Vec<String>,
    reps: u32,
    task_ids: Option<Vec<String>>,
    quota_cap_pct: Option<f64>,
    cost_cap_usd: Option<f64>,
) -> Result<i64, String> {
    crate::blocking(move || {
        start(
            &app,
            clis,
            variants,
            reps,
            task_ids,
            quota_cap_pct,
            cost_cap_usd,
        )
    })
    .await
}

/// Construit les plafonds : valide les valeurs, lit le % hebdomadaire de
/// départ de chaque CLI ; sans donnée, avertit (le plafond de coût, s'il est
/// donné, prend le relais).
fn make_caps(
    quota_pct: Option<f64>,
    cost_usd: Option<f64>,
    clis: &[String],
    read: &dyn Fn(&str) -> Option<f64>,
) -> Result<Caps, String> {
    for v in [quota_pct, cost_usd].into_iter().flatten() {
        if !v.is_finite() || v <= 0.0 {
            return Err("Les plafonds doivent être des nombres positifs".into());
        }
    }
    let mut caps = Caps {
        quota_pct,
        cost_usd,
        ..Caps::default()
    };
    if quota_pct.is_some() {
        let mut missing = Vec::new();
        for c in clis.iter().filter(|c| c.as_str() != fake::FAKE_ID) {
            match read(c) {
                Some(p) => {
                    caps.quota_start.insert(c.clone(), p);
                }
                None => missing.push(c.clone()),
            }
        }
        if !missing.is_empty() {
            caps.warning = Some(format!(
                "Aucune donnée de quota pour {} : plafond de quota ignoré{}",
                missing.join(", "),
                if cost_usd.is_some() {
                    ", plafond de coût estimé appliqué"
                } else {
                    ""
                }
            ));
        }
    }
    Ok(caps)
}

/// Dossier de base du banc : réglage `benchWorkDir` (ex. un disque spacieux), sinon app_data.
fn work_base(settings: &crate::settings::Settings, data: &Path) -> PathBuf {
    settings
        .bench_work_dir
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map_or_else(|| data.to_path_buf(), PathBuf::from)
}

fn start(
    app: &tauri::AppHandle,
    clis: Vec<String>,
    variants: Vec<String>,
    reps: u32,
    task_ids: Option<Vec<String>>,
    quota_cap_pct: Option<f64>,
    cost_cap_usd: Option<f64>,
) -> Result<i64, String> {
    check_inputs(&clis, &variants, reps)?;
    check_env(&clis, &variants, |n| std::env::var(n).ok())?;
    let state = app.state::<BenchState>();
    let mut running = state.running.lock().map_err(|e| e.to_string())?;
    if running.is_some() {
        return Err("Un run du banc est déjà en cours".into());
    }
    let tasks = select_tasks(tasks::load_all()?, &task_ids)?;
    let settings = {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        crate::settings::load(&conn)?
    };
    let mut cli_paths = BTreeMap::new();
    for c in &clis {
        if c == fake::FAKE_ID {
            if !fake::enabled() {
                return Err("CLI factice réservée au mode debug".into());
            }
            continue;
        }
        if !crate::clis::known_ids().contains(&c.as_str()) {
            return Err(format!("CLI inconnue : {c}"));
        }
        let p = crate::clis::cli_path(c, &settings.clis)
            .ok_or_else(|| format!("CLI introuvable : {c}"))?;
        cli_paths.insert(c.clone(), p);
    }
    let data = app.path().app_data_dir().map_err(|e| e.to_string())?;
    // Dossier de travail et caches des suites : réglage `benchWorkDir`, sinon app_data.
    let base = work_base(&settings, &data);
    let run_id = ingest::now_ms();
    let db_path = data.join("psas.db");
    let caps = make_caps(quota_cap_pct, cost_cap_usd, &clis, &|cli| {
        Connection::open(&db_path)
            .ok()
            .and_then(|c| weekly_pct(&c, cli))
    })?;
    let cfg = Cfg {
        root: base.join("bench").join(run_id.to_string()),
        run_id,
        cli_paths,
        db_path,
        home: app.path().home_dir().ok(),
        fake_delay: fake::default_delay(),
        routing: settings.routing.clone(),
        suites: suites::Env {
            cache_dir: base.join("bench-cache"),
        },
        caps,
    };
    std::fs::create_dir_all(&cfg.root).map_err(|e| format!("Dossier du banc : {e}"))?;
    let idx: Vec<usize> = (0..tasks.len()).collect();
    let jobs = build_jobs(&idx, &clis, &variants, reps);
    state.cancel.store(false, Ordering::SeqCst);
    *running = Some(run_id);
    drop(running);

    let cancel = Arc::clone(&state.cancel);
    let running = Arc::clone(&state.running);
    let handle = app.clone();
    std::thread::spawn(move || {
        let conn = Connection::open(&cfg.db_path).and_then(|c| {
            c.busy_timeout(Duration::from_secs(5))?;
            Ok(c)
        });
        let emit = |p: Progress| {
            let _ = handle.emit(PROGRESS_EVENT, p);
        };
        match conn {
            Ok(conn) => {
                run_all(
                    &tasks,
                    &jobs,
                    &cfg,
                    &cancel,
                    &|r| store::insert(&conn, r),
                    &emit,
                );
            }
            Err(e) => emit(Progress {
                run_id: cfg.run_id,
                done: 0,
                total: jobs.len(),
                status: "error",
                current: None,
                result: None,
                error: Some(e.to_string()),
                warning: None,
            }),
        }
        if let Ok(mut r) = running.lock() {
            *r = None;
        }
    });
    Ok(run_id)
}

/// Demande l'arrêt du run en cours (la CLI en cours est tuée).
#[tauri::command]
pub fn bench_cancel(state: tauri::State<BenchState>) {
    state.cancel.store(true, Ordering::SeqCst);
}

/// Supprime un run du banc (pas celui qui tourne).
#[tauri::command]
pub async fn bench_delete_run(app: tauri::AppHandle, run_id: i64) -> Result<usize, String> {
    crate::blocking(move || {
        if *app
            .state::<BenchState>()
            .running
            .lock()
            .map_err(|e| e.to_string())?
            == Some(run_id)
        {
            return Err("Ce run est en cours : annule-le d'abord".to_string());
        }
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        store::delete_run(&conn, run_id)
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunResults {
    run_id: Option<i64>,
    /// Runs enregistrés, du plus récent au plus ancien.
    runs: Vec<i64>,
    /// Run en cours, s'il y en a un.
    running: Option<i64>,
    rows: Vec<BenchResult>,
    aggregate: stats::Aggregate,
    /// Matrices modèle × classe (variantes « modèle fixe »), une par CLI.
    matrices: Vec<matrix::CliMatrix>,
}

fn load_run(conn: &Connection, run_id: Option<i64>) -> Result<RunResults, String> {
    let runs = store::run_ids(conn)?;
    let run_id = run_id.or_else(|| runs.first().copied());
    let rows = match run_id {
        Some(id) => store::load(conn, id)?,
        None => Vec::new(),
    };
    let routing = crate::settings::load(conn)
        .map(|s| s.routing)
        .unwrap_or_default();
    Ok(RunResults {
        run_id,
        runs,
        running: None,
        aggregate: stats::aggregate(&rows),
        matrices: matrix::compute(&rows, &tasks::load_all()?, &routing),
        rows,
    })
}

/// Plan d'application de la matrice d'une CLI, recalculé côté Rust.
fn matrix_plan(
    conn: &Connection,
    run_id: Option<i64>,
    cli_id: &str,
) -> Result<matrix::ApplyPlan, String> {
    let run = load_run(conn, run_id)?;
    let m = run
        .matrices
        .iter()
        .find(|m| m.cli_id == cli_id)
        .ok_or("Aucune matrice pour cette CLI dans ce run")?;
    let routing = crate::settings::load(conn)?.routing;
    Ok(matrix::plan_changes(
        m,
        &crate::profiles::list(conn)?,
        &routing,
    ))
}

/// Aperçu de « Appliquer aux profils » : rien n'est modifié.
#[tauri::command]
pub async fn bench_matrix_plan(
    app: tauri::AppHandle,
    run_id: Option<i64>,
    cli_id: String,
) -> Result<matrix::ApplyPlan, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        matrix_plan(&conn, run_id, &cli_id)
    })
    .await
}

/// Applique le plan (après confirmation côté interface) et renvoie ce qui a été écrit.
#[tauri::command]
pub async fn bench_matrix_apply(
    app: tauri::AppHandle,
    run_id: Option<i64>,
    cli_id: String,
) -> Result<matrix::ApplyPlan, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let plan = matrix_plan(&conn, run_id, &cli_id)?;
        matrix::apply(&conn, &plan)?;
        Ok(plan)
    })
    .await
}

#[tauri::command]
pub async fn bench_results(
    app: tauri::AppHandle,
    run_id: Option<i64>,
) -> Result<RunResults, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let mut r = load_run(&conn, run_id)?;
        r.running = *app
            .state::<BenchState>()
            .running
            .lock()
            .map_err(|e| e.to_string())?;
        Ok(r)
    })
    .await
}

/// Tableau Markdown du run (le dernier par défaut), pour le README.
#[tauri::command]
pub async fn bench_export(
    app: tauri::AppHandle,
    run_id: Option<i64>,
    lang: String,
) -> Result<String, String> {
    crate::blocking(move || {
        let r = {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            load_run(&conn, run_id)?
        };
        let all = tasks::load_all()?;
        let title = |id: &str| {
            all.iter().find(|t| t.id == id).map_or_else(
                || id.to_string(),
                |t| {
                    if lang == "en" {
                        t.title.en.clone()
                    } else {
                        t.title.fr.clone()
                    }
                },
            )
        };
        Ok(stats::markdown(&r.aggregate, &lang, &title))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("psas-benchrun-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn cfg(root: PathBuf, delay_ms: u64) -> Cfg {
        Cfg {
            root,
            run_id: 7,
            cli_paths: BTreeMap::new(),
            db_path: PathBuf::new(),
            home: None,
            fake_delay: Duration::from_millis(delay_ms),
            routing: Routing::default(),
            suites: suites::Env::default(),
            caps: Caps::default(),
        }
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn ordre_des_jobs() {
        let jobs = build_jobs(
            &[0, 1],
            &names(&["fake"]),
            &names(&["baseline", "optimized"]),
            2,
        );
        assert_eq!(jobs.len(), 8);
        assert_eq!((jobs[0].variant.as_str(), jobs[0].rep), ("baseline", 1));
        assert_eq!((jobs[1].variant.as_str(), jobs[1].rep), ("optimized", 1));
        assert_eq!((jobs[2].variant.as_str(), jobs[2].rep), ("baseline", 2));
        assert_eq!(jobs[4].task_idx, 1);
    }

    #[test]
    fn run_complet_avec_la_cli_factice() {
        let all = tasks::load_all().unwrap();
        let jobs = build_jobs(
            &[0, 1],
            &names(&["fake"]),
            &names(&["baseline", "optimized"]),
            1,
        );
        let c = Connection::open_in_memory().unwrap();
        store::init(&c).unwrap();
        let events = Mutex::new(Vec::<Progress>::new());
        let cancel = AtomicBool::new(false);
        let root = tmp("complet");
        let status = run_all(
            &all,
            &jobs,
            &cfg(root.clone(), 0),
            &cancel,
            &|r| store::insert(&c, r),
            &|p| events.lock().unwrap().push(p),
        );
        assert_eq!(status, "done");
        let rows = store::load(&c, 7).unwrap();
        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|r| r.tokens > 0 && r.source == "fake"));
        // fix-bug : réussi des deux côtés ; add-function : baseline échoue.
        assert!(rows[0].success && rows[1].success);
        assert!(!rows[2].success && rows[3].success);
        assert!(rows[1].tokens < rows[0].tokens);
        let agg = stats::aggregate(&rows);
        let o = &agg.summary.by_variant["optimized"];
        assert!(o.variation_pct.unwrap() < -30.0);
        assert_eq!(agg.summary.success_baseline, Some(0.5));
        assert_eq!(o.success_rate, Some(1.0));
        // Dossiers de travail : un par ligne, carte du projet seulement en optimized.
        assert!(!root.join("fix-bug-fake-baseline-1/AGENTS.md").exists());
        assert!(root.join("fix-bug-fake-optimized-1/AGENTS.md").is_file());
        let ev = events.lock().unwrap();
        assert_eq!(ev.last().unwrap().status, "done");
        assert_eq!(ev.iter().filter(|e| e.result.is_some()).count(), 4);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn set_pct(c: &Connection, cli: &str, pct: f64, ts: i64) {
        usage::store::save_rate(
            c,
            cli,
            &usage::RateSnapshot {
                ts,
                primary: Some(usage::RateWindow {
                    used_percent: 3.0,
                    window_minutes: 300,
                    resets_at: None,
                }),
                secondary: Some(usage::RateWindow {
                    used_percent: pct,
                    window_minutes: 10080,
                    resets_at: None,
                }),
            },
        )
        .unwrap();
    }

    #[test]
    fn plafond_de_quota_arrete_proprement() {
        let all = tasks::load_all().unwrap();
        let jobs = build_jobs(&[0, 1], &names(&["fake"]), &names(&["baseline"]), 2);
        let root = tmp("quota");
        let db = root.join("quota.db");
        let conn = Connection::open(&db).unwrap();
        usage::store::init(&conn).unwrap();
        // Lecture du départ : fenêtre hebdomadaire (la plus longue) de la CLI.
        set_pct(&conn, "claude", 40.0, 1);
        let caps = make_caps(Some(5.0), None, &names(&["claude"]), &|cli| {
            weekly_pct(&conn, cli)
        })
        .unwrap();
        assert_eq!(caps.quota_start["claude"], 40.0);
        assert!(caps.warning.is_none());
        // Run : la CLI factice « consomme » 2 points par ligne enregistrée.
        set_pct(&conn, "fake", 40.0, 1);
        let mut c = cfg(root.clone(), 0);
        c.db_path = db;
        c.caps = Caps {
            quota_pct: Some(5.0),
            quota_start: BTreeMap::from([("fake".to_string(), 40.0)]),
            ..Caps::default()
        };
        let store_c = Connection::open_in_memory().unwrap();
        store::init(&store_c).unwrap();
        let n = std::cell::Cell::new(0_i64);
        let events = Mutex::new(Vec::<Progress>::new());
        let status = run_all(
            &all,
            &jobs,
            &c,
            &AtomicBool::new(false),
            &|r| {
                n.set(n.get() + 1);
                set_pct(&conn, "fake", 40.0 + 2.0 * n.get() as f64, 1 + n.get());
                store::insert(&store_c, r)
            },
            &|p| events.lock().unwrap().push(p),
        );
        // 40 -> 46 après 3 lignes : la 4e n'est pas lancée, les 3 acquises restent.
        assert_eq!(status, "capped");
        assert_eq!(store::load(&store_c, 7).unwrap().len(), 3);
        assert_eq!(events.lock().unwrap().last().unwrap().status, "capped");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn plafond_de_cout_et_absence_de_donnee_de_quota() {
        let all = tasks::load_all().unwrap();
        let jobs = build_jobs(&[0, 1], &names(&["fake"]), &names(&["baseline"]), 2);
        let root = tmp("cout");
        let c0 = make_caps(Some(5.0), Some(1e-9), &names(&["claude"]), &|_| None).unwrap();
        assert!(c0.warning.as_deref().unwrap().contains("coût"));
        assert!(c0.quota_start.is_empty());
        let mut c = cfg(root.clone(), 0);
        c.caps = c0;
        let store_c = Connection::open_in_memory().unwrap();
        store::init(&store_c).unwrap();
        let events = Mutex::new(Vec::<Progress>::new());
        let status = run_all(
            &all,
            &jobs,
            &c,
            &AtomicBool::new(false),
            &|r| store::insert(&store_c, r),
            &|p| events.lock().unwrap().push(p),
        );
        // La 1re exécution coûte plus que 1e-9 $ : arrêt avant la 2e, la 1re est gardée.
        assert_eq!(status, "capped");
        assert_eq!(store::load(&store_c, 7).unwrap().len(), 1);
        let ev = events.lock().unwrap();
        assert!(ev[0].warning.is_some());
        assert!(make_caps(Some(-1.0), None, &[], &|_| None).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn variante_ponytail_avec_la_cli_factice() {
        let all = tasks::load_all().unwrap();
        let root = tmp("pony");
        let mut c = cfg(root.clone(), 0);
        let cache = suites::ponytail::cache_path(&suites::Env {
            cache_dir: root.join("cache"),
        });
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("SKILL.md"), "---\nname: p\n---\nSois bref.\n").unwrap();
        c.suites.cache_dir = root.join("cache");
        let job = Job {
            task_idx: 0,
            cli: "fake".into(),
            variant: "ponytail".into(),
            rep: 1,
        };
        let r = execute(&job, &all[0], &c, &AtomicBool::new(false));
        assert_eq!(r.error, "");
        let f = std::fs::read_to_string(root.join("fix-bug-fake-ponytail-1/.psas-ponytail.md"))
            .unwrap();
        assert_eq!(f, "Sois bref.\n");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn annulation_en_cours_de_run() {
        let all = tasks::load_all().unwrap();
        let jobs = build_jobs(
            &[0, 1],
            &names(&["fake"]),
            &names(&["baseline", "optimized"]),
            1,
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let saved = AtomicUsize::new(0);
        let events = Mutex::new(Vec::<Progress>::new());
        let c2 = Arc::clone(&cancel);
        let root = tmp("annule");
        let t = Instant::now();
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                c2.store(true, Ordering::SeqCst);
            });
            // Chaque ligne dure 5 s : seule l'annulation peut finir vite.
            let status = run_all(
                &all,
                &jobs,
                &cfg(root.clone(), 5_000),
                &cancel,
                &|_| {
                    saved.fetch_add(1, Ordering::SeqCst);
                    Ok(1)
                },
                &|p| events.lock().unwrap().push(p),
            );
            assert_eq!(status, "cancelled");
        });
        assert!(t.elapsed() < Duration::from_secs(4));
        assert_eq!(
            saved.load(Ordering::SeqCst),
            0,
            "la ligne interrompue n'est pas enregistrée"
        );
        assert_eq!(events.lock().unwrap().last().unwrap().status, "cancelled");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cli_introuvable_enregistre_une_erreur() {
        let all = tasks::load_all().unwrap();
        let job = Job {
            task_idx: 0,
            cli: "claude".into(),
            variant: "baseline".into(),
            rep: 1,
        };
        let root = tmp("introuvable");
        let r = execute(
            &job,
            &all[0],
            &cfg(root.clone(), 0),
            &AtomicBool::new(false),
        );
        assert!(r.error.contains("introuvable"));
        assert!(!r.success);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn journaux_filtres_sur_le_dossier_du_run() {
        let dir = Path::new("C:/data/bench/1/fix-bug-claude-baseline-1");
        let rows: Vec<EventRow> = vec![
            (
                "C:\\Data\\Bench\\1\\fix-bug-claude-baseline-1".into(),
                10,
                5,
                100,
                1,
            ),
            (
                "C:/data/bench/1/fix-bug-claude-baseline-1/src".into(),
                1,
                1,
                1,
                1,
            ),
            (
                "C:/data/bench/1/fix-bug-claude-baseline-10".into(),
                999,
                0,
                0,
                0,
            ),
            ("C:/autre".into(), 999, 0, 0, 0),
        ];
        let t = sum_under(&rows, dir).unwrap();
        if cfg!(windows) {
            assert_eq!(
                (t.input, t.output, t.cache_read, t.cache_write),
                (11, 6, 101, 2)
            );
        }
        assert_eq!(sum_under(&rows[3..], dir), None);
    }

    #[test]
    fn estimation_tient_compte_du_modele() {
        let all = tasks::load_all().unwrap();
        let refs: Vec<&Task> = all.iter().collect();
        let r = Routing::default();
        let e = estimate(
            &refs,
            &names(&["claude", "fake"]),
            &names(&["baseline", "optimized"]),
            3,
            &r,
        );
        assert_eq!(e.runs, all.len() * 2 * 3 * 2);
        let per_task: u64 = all.iter().map(|t| t.est_tokens).sum();
        assert_eq!(e.tokens, per_task * 2 * 3 * 2);
        assert!(e.usd > 0.0);
        assert_eq!(e.per_cli[1].usd, 0.0);
        // `routed` coûte moins que `baseline` : les tâches mécaniques passent sur haiku.
        let shop: Vec<&Task> = all.iter().filter(|t| t.suite == "shop").collect();
        let e = estimate(
            &shop,
            &names(&["claude"]),
            &names(&["baseline", "optimized", "routed"]),
            3,
            &r,
        );
        let (b, o, rt) = (
            e.per_variant["baseline"],
            e.per_variant["optimized"],
            e.per_variant["routed"],
        );
        assert_eq!(b, o, "optimized ne change pas le modèle");
        assert!(rt < b && rt > 0.0, "{rt} {b}");
        // Sans modèle light dans la table, routed = baseline.
        let mut none = Routing::default();
        none.0
            .get_mut("claude")
            .unwrap()
            .insert("light".into(), String::new());
        let e = estimate(
            &shop,
            &names(&["claude"]),
            &names(&["baseline", "routed"]),
            1,
            &none,
        );
        assert_eq!(e.per_variant["baseline"], e.per_variant["routed"]);
    }

    #[test]
    fn run_routed_enregistre_le_modele_et_le_cout() {
        let all = tasks::load_all().unwrap();
        let idx = |id: &str| all.iter().position(|t| t.id == id).unwrap();
        let jobs = build_jobs(
            &[idx("shop-rename"), idx("shop-bug")],
            &names(&["fake"]),
            &names(&["baseline", "optimized", "routed"]),
            1,
        );
        let c = Connection::open_in_memory().unwrap();
        store::init(&c).unwrap();
        let root = tmp("routed");
        let status = run_all(
            &all,
            &jobs,
            &cfg(root.clone(), 0),
            &AtomicBool::new(false),
            &|r| store::insert(&c, r),
            &|_| {},
        );
        assert_eq!(status, "done");
        let rows = store::load(&c, 7).unwrap();
        let model = |task: &str, variant: &str| {
            rows.iter()
                .find(|r| r.task_id == task && r.variant == variant)
                .unwrap()
        };
        // Mécanique : haiku seulement en routed ; raisonnement : modèle par défaut.
        assert_eq!(model("shop-rename", "routed").model, "claude-haiku-5-5");
        assert_eq!(model("shop-rename", "baseline").model, fake::DEFAULT_MODEL);
        assert_eq!(model("shop-rename", "optimized").model, fake::DEFAULT_MODEL);
        assert_eq!(model("shop-bug", "routed").model, fake::DEFAULT_MODEL);
        // Même nombre de tokens, coût bien plus bas sur le modèle léger.
        let (rt, op) = (
            model("shop-rename", "routed"),
            model("shop-rename", "optimized"),
        );
        assert_eq!(rt.tokens, op.tokens);
        assert!(rt.cost_usd.unwrap() < op.cost_usd.unwrap() / 5.0);
        assert!(
            rows.iter().all(|r| r.success),
            "{:?}",
            rows.iter().map(|r| &r.detail).collect::<Vec<_>>()
        );
        // Le plan routed a posé `--model haiku` ; la carte du projet est présente.
        assert!(root.join("shop-rename-fake-routed-1/AGENTS.md").is_file());
        let agg = stats::aggregate(&rows);
        assert_eq!(agg.variant_order, ["baseline", "optimized", "routed"]);
        let g = agg
            .groups
            .iter()
            .find(|g| g.task_id == "shop-rename")
            .unwrap();
        assert_eq!(g.variants["routed"].models, ["claude-haiku-5-5"]);
        assert!(agg.summary.by_variant["routed"].cost_variation_pct.unwrap() < -50.0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn matrice_de_modeles_avec_la_cli_factice() {
        let all = tasks::load_all().unwrap();
        let idx = |id: &str| all.iter().position(|t| t.id == id).unwrap();
        let jobs = build_jobs(
            &[idx("shop-rename"), idx("shop-review"), idx("shop-tests")],
            &names(&["fake"]),
            &names(&["model-light", "model-standard", "model-heavy"]),
            1,
        );
        let c = Connection::open_in_memory().unwrap();
        store::init(&c).unwrap();
        let root = tmp("matrice");
        let status = run_all(
            &all,
            &jobs,
            &cfg(root.clone(), 0),
            &AtomicBool::new(false),
            &|r| store::insert(&c, r),
            &|_| {},
        );
        assert_eq!(status, "done");
        let rows = store::load(&c, 7).unwrap();
        let model = |task: &str, v: &str| {
            rows.iter()
                .find(|r| r.task_id == task && r.variant == v)
                .unwrap()
        };
        assert_eq!(model("shop-tests", "model-light").model, "claude-haiku-5-5");
        assert_eq!(model("shop-tests", "model-heavy").model, "claude-opus-5-5");
        // La CLI factice « haiku » échoue sur les tests, réussit ailleurs.
        assert!(!model("shop-tests", "model-light").success);
        assert!(model("shop-tests", "model-standard").success);
        assert!(model("shop-review", "model-light").success);
        assert!(model("shop-rename", "model-light").success);
        let m = matrix::compute(&rows, &all, &Routing::default());
        let m = &m[0];
        let rec = |class: &str| {
            m.rows
                .iter()
                .find(|r| r.class == class)
                .unwrap()
                .recommended
                .clone()
        };
        assert_eq!(rec("mechanical").as_deref(), Some("model-light"));
        assert_eq!(rec("review").as_deref(), Some("model-light"));
        assert_eq!(rec("tests").as_deref(), Some("model-standard"));
        assert!(m.indicative);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn estimation_des_variantes_modele_fixe() {
        let all = tasks::load_all().unwrap();
        let shop: Vec<&Task> = all.iter().filter(|t| t.suite == "shop").collect();
        let e = estimate(
            &shop,
            &names(&["claude"]),
            &names(&["model-light", "model-standard", "model-heavy"]),
            1,
            &Routing::default(),
        );
        let (l, s, h) = (
            e.per_variant["model-light"],
            e.per_variant["model-standard"],
            e.per_variant["model-heavy"],
        );
        assert!(0.0 < l && l < s && s < h, "{l} {s} {h}");
        assert_eq!(e.runs, 7 * 3);
    }

    #[test]
    fn modele_principal_des_journaux() {
        let dir = Path::new("C:/data/bench/1/shop-rename-claude-routed-1");
        let rows: Vec<(String, String, i64)> = vec![
            (
                dir.to_string_lossy().into_owned(),
                "claude-haiku-5-5".into(),
                900,
            ),
            (
                dir.to_string_lossy().into_owned(),
                "claude-sonnet-5-5".into(),
                100,
            ),
            ("C:/autre".into(), "claude-opus-5-5".into(), 99_999),
        ];
        if cfg!(windows) {
            assert_eq!(
                main_model_under(&rows, dir).as_deref(),
                Some("claude-haiku-5-5")
            );
        }
        assert_eq!(main_model_under(&rows[2..], dir), None);
    }

    #[test]
    fn entrees_invalides_refusees() {
        assert!(check_inputs(&[], &names(&["baseline"]), 1).is_err());
        assert!(check_inputs(&names(&["claude"]), &names(&["x"]), 1).is_err());
        assert!(check_inputs(&names(&["claude"]), &names(&["baseline"]), 0).is_err());
        assert!(check_inputs(&names(&["claude"]), &names(&["baseline"]), 11).is_err());
        assert!(check_inputs(&names(&["claude"]), &names(&["baseline"]), 3).is_ok());
    }

    #[test]
    fn check_env_refuse_bare_sans_cle() {
        let c = vec!["claude".to_string()];
        let none = |_: &str| None;
        assert!(check_env(&c, &["bare".into()], none).is_err());
        assert!(check_env(&c, &["lean".into()], none).is_ok());
        assert!(check_env(&c, &["bare".into()], |_| Some("k".into())).is_ok());
        assert!(check_env(&["fake".to_string()], &["bare".into()], none).is_ok());
    }

    #[test]
    fn estimation_des_variantes_de_contexte() {
        let all = tasks::load_all().unwrap();
        let refs: Vec<&Task> = all.iter().collect();
        let vs: Vec<String> = [
            "baseline",
            "lean",
            "bare",
            "lean-effort",
            "lean-effort-routed",
            "short-prompt",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let e = estimate(&refs, &["claude".to_string()], &vs, 1, &Routing::default());
        assert_eq!(e.runs, refs.len() * vs.len());
        // Même modèle que la baseline : même coût estimé, sauf le routage.
        assert_eq!(e.per_variant["lean"], e.per_variant["baseline"]);
        assert!(e.per_variant["lean-effort-routed"] <= e.per_variant["lean-effort"]);
    }
}

/// Recette de bout en bout des suites externes avec la CLI factice : le faux
/// agent joue la solution de référence (doit réussir) puis un patch vide (doit
/// échouer). Réseau requis (et Docker pour swebench) : `#[ignore]`, lancée avec
/// `PSAS_SUITES_CACHE=<dossier> PSAS_SUITES_TASKS=<ids séparés par des virgules>
/// cargo test suites_e2e -- --ignored`.
#[cfg(test)]
mod suites_e2e {
    use super::*;

    fn run(task: &Task, variant: &str, root: &Path, cache: &Path) -> BenchResult {
        let cfg = Cfg {
            root: root.to_path_buf(),
            run_id: 1,
            cli_paths: BTreeMap::new(),
            db_path: PathBuf::new(),
            home: None,
            fake_delay: Duration::from_millis(0),
            routing: Routing::default(),
            suites: suites::Env {
                cache_dir: cache.to_path_buf(),
            },
            caps: Caps::default(),
        };
        let job = Job {
            task_idx: 0,
            cli: fake::FAKE_ID.into(),
            variant: variant.into(),
            rep: 1,
        };
        execute(&job, task, &cfg, &AtomicBool::new(false))
    }

    #[test]
    #[ignore = "réseau (et Docker pour swebench)"]
    fn reference_reussit_et_patch_vide_echoue() {
        let cache = PathBuf::from(std::env::var("PSAS_SUITES_CACHE").expect("PSAS_SUITES_CACHE"));
        let wanted = std::env::var("PSAS_SUITES_TASKS").expect("PSAS_SUITES_TASKS");
        let all = tasks::load_all().unwrap();
        let root = std::env::temp_dir().join(format!("psas-suites-e2e-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for id in wanted.split(',') {
            let mut task = all.iter().find(|t| t.id == id).expect(id).clone();
            let gold = run(&task, "optimized", &root.join("gold"), &cache);
            assert!(
                gold.success,
                "{id} référence : {} {}",
                gold.detail, gold.error
            );
            assert!(gold.src_loc.is_some(), "{id} : lignes ajoutées inconnues");
            task.fake.baseline_fails = true;
            let empty = run(&task, "baseline", &root.join("empty"), &cache);
            assert!(empty.error.is_empty(), "{id} vide : {}", empty.error);
            assert!(!empty.success, "{id} : un patch vide ne doit pas réussir");
            eprintln!(
                "{id}: référence ok (+{} lignes), patch vide rejeté : {}",
                gold.src_loc.unwrap_or(0),
                empty.detail
            );
        }
    }
}
