//! Banc de mesure : mêmes tâches courtes lancées avec une CLI brute
//! (`baseline`) puis avec les leviers de la station (`optimized`), pour
//! comparer tokens, durée et taux de réussite. Exécution séquentielle,
//! annulable, résultats dans `bench_results`.
//!
//! Un vrai run consomme le quota des CLI : il ne démarre que sur demande
//! explicite. Les tests et l'E2E utilisent la CLI factice (`fake`, debug).

mod fake;
mod parse;
mod process;
pub mod stats;
mod store;
mod tasks;
mod variants;

use crate::projects::Db;
use crate::usage::{self, ingest, paths};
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

pub struct Cfg {
    pub root: PathBuf,
    pub run_id: i64,
    pub cli_paths: BTreeMap<String, PathBuf>,
    pub db_path: PathBuf,
    pub home: Option<PathBuf>,
    pub fake_delay: Duration,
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
    /// `running`, `done`, `cancelled` ou `error`.
    pub status: &'static str,
    pub current: Option<CurrentJob>,
    pub result: Option<BenchResult>,
    pub error: Option<String>,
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
        created_at: ingest::now_ms(),
    };
    let plan = tasks::generate(task, &dir)
        .and_then(|()| variants::plan(&job.variant, &job.cli, task))
        .and_then(|p| tasks::write_files(&dir, &p.files).map(|()| p));
    let plan = match plan {
        Ok(p) => p,
        Err(e) => {
            res.error = e;
            return res;
        }
    };
    let started = Instant::now();
    let start_ms = ingest::now_ms();
    let outcome: Result<(String, String), String> = if job.cli == fake::FAKE_ID {
        if fake::enabled() {
            fake::run(task, &job.variant, job.rep, &dir, cancel, cfg.fake_delay)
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
    };
    for (i, job) in jobs.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            emit(progress(i, "cancelled"));
            return "cancelled";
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

/// Prix moyen grossier en $ par million de tokens (cache compris).
fn blended_price(cli: &str) -> f64 {
    match cli {
        "claude" => 2.0,
        "codex" => 1.5,
        "gemini" => 1.0,
        "grok" => 2.0,
        _ => 0.0,
    }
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
}

pub fn estimate(tasks: &[&Task], clis: &[String], variants: usize, reps: u32) -> Estimate {
    let per_task: u64 = tasks.iter().map(|t| t.est_tokens).sum();
    let runs_per_cli = tasks.len() * variants * reps as usize;
    let per_cli: Vec<CliEstimate> = clis
        .iter()
        .map(|c| {
            let tokens = per_task * variants as u64 * u64::from(reps);
            CliEstimate {
                cli_id: c.clone(),
                runs: runs_per_cli,
                tokens,
                usd: tokens as f64 / 1_000_000.0 * blended_price(c),
            }
        })
        .collect();
    Estimate {
        runs: per_cli.iter().map(|c| c.runs).sum(),
        tokens: per_cli.iter().map(|c| c.tokens).sum(),
        usd: per_cli.iter().map(|c| c.usd).sum(),
        per_cli,
    }
}

// ---- Commandes ----

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskInfo {
    id: String,
    title: tasks::Title,
    kind: String,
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

#[tauri::command]
pub fn bench_estimate(
    clis: Vec<String>,
    variants: Vec<String>,
    reps: u32,
    task_ids: Option<Vec<String>>,
) -> Result<Estimate, String> {
    check_inputs(&clis, &variants, reps)?;
    let tasks = select_tasks(tasks::load_all()?, &task_ids)?;
    let refs: Vec<&Task> = tasks.iter().collect();
    Ok(estimate(&refs, &clis, variants.len(), reps))
}

#[tauri::command]
pub async fn bench_start(
    app: tauri::AppHandle,
    clis: Vec<String>,
    variants: Vec<String>,
    reps: u32,
    task_ids: Option<Vec<String>>,
) -> Result<i64, String> {
    crate::blocking(move || start(&app, clis, variants, reps, task_ids)).await
}

fn start(
    app: &tauri::AppHandle,
    clis: Vec<String>,
    variants: Vec<String>,
    reps: u32,
    task_ids: Option<Vec<String>>,
) -> Result<i64, String> {
    check_inputs(&clis, &variants, reps)?;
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
    let run_id = ingest::now_ms();
    let cfg = Cfg {
        root: data.join("bench").join(run_id.to_string()),
        run_id,
        cli_paths,
        db_path: data.join("psas.db"),
        home: app.path().home_dir().ok(),
        fake_delay: fake::default_delay(),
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
}

fn load_run(conn: &Connection, run_id: Option<i64>) -> Result<RunResults, String> {
    let runs = store::run_ids(conn)?;
    let run_id = run_id.or_else(|| runs.first().copied());
    let rows = match run_id {
        Some(id) => store::load(conn, id)?,
        None => Vec::new(),
    };
    Ok(RunResults {
        run_id,
        runs,
        running: None,
        aggregate: stats::aggregate(&rows),
        rows,
    })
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
        assert!(agg.summary.tokens_savings_pct.unwrap() > 30.0);
        assert_eq!(agg.summary.success_baseline, Some(0.5));
        assert_eq!(agg.summary.success_optimized, Some(1.0));
        // Dossiers de travail : un par ligne, carte du projet seulement en optimized.
        assert!(!root.join("fix-bug-fake-baseline-1/AGENTS.md").exists());
        assert!(root.join("fix-bug-fake-optimized-1/AGENTS.md").is_file());
        let ev = events.lock().unwrap();
        assert_eq!(ev.last().unwrap().status, "done");
        assert_eq!(ev.iter().filter(|e| e.result.is_some()).count(), 4);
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
    fn estimation_grossiere() {
        let all = tasks::load_all().unwrap();
        let refs: Vec<&Task> = all.iter().collect();
        let e = estimate(&refs, &names(&["claude", "fake"]), 2, 3);
        assert_eq!(e.runs, all.len() * 2 * 3 * 2);
        let per_task: u64 = all.iter().map(|t| t.est_tokens).sum();
        assert_eq!(e.tokens, per_task * 2 * 3 * 2);
        assert!(e.usd > 0.0);
        assert_eq!(e.per_cli[1].usd, 0.0);
    }

    #[test]
    fn entrees_invalides_refusees() {
        assert!(check_inputs(&[], &names(&["baseline"]), 1).is_err());
        assert!(check_inputs(&names(&["claude"]), &names(&["x"]), 1).is_err());
        assert!(check_inputs(&names(&["claude"]), &names(&["baseline"]), 0).is_err());
        assert!(check_inputs(&names(&["claude"]), &names(&["baseline"]), 11).is_err());
        assert!(check_inputs(&names(&["claude"]), &names(&["baseline"]), 3).is_ok());
    }
}
