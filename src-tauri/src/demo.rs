//! Mode démo (M9.2, idée 54) : essayer l'app en 10 s sans CLI ni compte.
//!
//! Un projet « démo » (dépôt git généré dans `<app_data>/demo/`, la fixture
//! `shop` du banc) reçoit trois agents simulés. Chaque agent est une session
//! de terminal virtuelle (`Terminals::spawn_virtual`, aucun processus) dont un
//! thread joue un scénario : sortie réaliste, fichiers réellement modifiés dans
//! le worktree (donc de vrais diffs), une demande `ask_user` (message du chat,
//! alerte et notification comme pour un vrai agent) et des coûts fictifs.
//! Les scénarios s'appuient sur la CLI factice du banc (`bench::fake` : solution
//! de la tâche, tokens synthétiques, prix de la table). Elle reste réservée au
//! débogage pour le banc ; la démo est son seul usage en release.
//!
//! Isolation : aucune ligne n'est écrite dans `usage_events` ni `bench_results` ;
//! le tableau de bord ignore le projet démo (`real_projects`) ; les coûts
//! vivent en mémoire et n'existent que dans cette interface, étiquetés « démo ».
//! « Quitter la démo » (et le démarrage suivant de l'app) supprime le projet,
//! ses agents, ses worktrees et le dossier `demo/`.

use crate::bench::fake;
use crate::bench::fixture;
use crate::bench::tasks::{self, FileSpec, Task};
use crate::chat;
use crate::projects::{self, Db, Project};
use crate::usage::pricing;
use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};

/// CLI des agents de la démo (la CLI factice du banc).
pub const DEMO_CLI: &str = fake::FAKE_ID;
const DEMO_DIR: &str = "demo";
/// Facteur de durée des scénarios (1.0 = rythme normal).
const PACE_ENV: &str = "PSAS_DEMO_PACE";

// ---------- Base ----------

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

pub fn init(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS demo_state (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            project_id INTEGER NOT NULL,
            dir TEXT NOT NULL,
            started_at INTEGER NOT NULL
        )",
        [],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Projet de la démo en cours, s'il existe.
pub fn project_id(conn: &Connection) -> Option<i64> {
    conn.query_row("SELECT project_id FROM demo_state WHERE id = 1", [], |r| {
        r.get(0)
    })
    .ok()
}

/// Les projets de l'utilisateur : tout sauf le projet démo. Les statistiques
/// (tableau de bord) n'utilisent que cette liste.
pub fn real_projects(conn: &Connection) -> Result<Vec<Project>, String> {
    let demo = project_id(conn);
    Ok(projects::list(conn)?
        .into_iter()
        .filter(|p| Some(p.id) != demo)
        .collect())
}

/// Nombre d'agents du projet démo (à retirer des totaux réels).
pub fn agent_count(conn: &Connection) -> i64 {
    project_id(conn)
        .and_then(|pid| {
            conn.query_row(
                "SELECT COUNT(*) FROM agents WHERE project_id = ?1",
                params![pid],
                |r| r.get(0),
            )
            .ok()
        })
        .unwrap_or(0)
}

// ---------- Scénarios (purs) ----------

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Ligne de sortie ; `{reply}` est remplacé par la dernière réponse reçue.
    Say(String),
    /// Pause en millisecondes (avant mise à l'échelle par `PACE_ENV`).
    Pause(u64),
    /// Écrit un fichier dans le worktree de l'agent.
    Write(FileSpec),
    /// Pose une question et attend la réponse de l'utilisateur.
    Ask {
        question: String,
        options: Vec<String>,
    },
    /// Part du coût fictif total atteinte (0 à 1).
    Cost(f64),
    /// Fin du scénario avec ce code de sortie.
    Exit(u32),
}

#[derive(Debug, Clone)]
pub struct Script {
    pub name: String,
    pub steps: Vec<Step>,
    /// Tokens synthétiques (entrée, sortie, cache lu, cache écrit) et modèle de la CLI factice.
    pub tokens: (i64, i64, i64, i64),
    pub model: String,
}

impl Script {
    pub fn total_tokens(&self) -> i64 {
        self.tokens.0 + self.tokens.1 + self.tokens.2 + self.tokens.3
    }

    pub fn total_cost(&self) -> f64 {
        let (i, o, cr, cw) = self.tokens;
        pricing::cost(&self.model, i, o, cr, cw).unwrap_or(0.0)
    }
}

const DIM: &str = "\x1b[2m";
const BOLD: &str = "\x1b[1m";
const GREEN: &str = "\x1b[32m";
const CYAN: &str = "\x1b[36m";
const RESET: &str = "\x1b[0m";

fn tx(en: bool, fr: &str, en_s: &str) -> String {
    (if en { en_s } else { fr }).to_string()
}

fn banner(en: bool) -> Step {
    Step::Say(format!(
        "{DIM}{}{RESET}",
        tx(
            en,
            "[démo] agent simulé : aucune CLI réelle, aucun compte, coûts fictifs",
            "[demo] simulated agent: no real CLI, no account, fictional costs",
        )
    ))
}

fn tool(line: &str) -> Step {
    Step::Say(format!("{CYAN}●{RESET} {line}"))
}

fn result(line: &str) -> Step {
    Step::Say(format!("{DIM}  ⎿ {line}{RESET}"))
}

/// Une étape « modifier un fichier » par fichier de la solution de la tâche,
/// avec le coût qui avance de `from` à `to`.
fn file_steps(task: &Task, pause_ms: u64, from: f64, to: f64, en: bool) -> Vec<Step> {
    let n = task.fake.solution.len().max(1) as f64;
    let mut out = Vec::new();
    for (i, f) in task.fake.solution.iter().enumerate() {
        out.push(tool(&format!("Update({})", f.path)));
        out.push(Step::Write(f.clone()));
        out.push(Step::Pause(pause_ms));
        out.push(result(&tx(en, "fichier modifié", "file updated")));
        out.push(Step::Cost(from + (to - from) * (i as f64 + 1.0) / n));
    }
    out
}

fn task_by_id(tasks: &[Task], id: &str) -> Task {
    tasks
        .iter()
        .find(|t| t.id == id)
        .cloned()
        .unwrap_or_else(|| panic!("tâche de démo absente : {id}"))
}

fn script(name: &str, task: &Task, steps: Vec<Step>) -> Script {
    Script {
        name: name.to_string(),
        steps,
        tokens: fake::synthetic_tokens(task, "baseline", 0),
        model: fake::DEFAULT_MODEL.to_string(),
    }
}

/// Les trois agents de la démo : un qui finit vite, un qui pose une question,
/// un qui travaille longtemps.
pub fn build_scripts(en: bool) -> Vec<Script> {
    let all = fixture::shop_tasks();
    let rename = task_by_id(&all, "shop-rename");
    let feature = task_by_id(&all, "shop-feature");
    let docs = task_by_id(&all, "shop-docs");

    let mut a = vec![
        banner(en),
        tool(&tx(
            en,
            "Je cherche où `calc_tax_amount` est utilisée.",
            "Looking for every use of `calc_tax_amount`.",
        )),
        Step::Pause(1500),
        result(&tx(
            en,
            "Grep(\"calc_tax_amount\") : 14 occurrences dans 6 fichiers",
            "Grep(\"calc_tax_amount\"): 14 matches in 6 files",
        )),
        Step::Cost(0.1),
        Step::Pause(900),
    ];
    a.extend(file_steps(&rename, 1000, 0.1, 0.8, en));
    a.extend([
        tool("Bash(python -m unittest discover -s tests -t .)"),
        Step::Pause(1800),
        result(&tx(en, "41 tests, OK (simulé)", "41 tests, OK (simulated)")),
        Step::Cost(0.95),
        Step::Say(format!(
            "{GREEN}✓{RESET} {}",
            tx(
                en,
                "`calc_tax_amount` renommée `vat_amount` dans 6 fichiers.",
                "Renamed `calc_tax_amount` to `vat_amount` in 6 files.",
            )
        )),
        Step::Cost(1.0),
        Step::Exit(0),
    ]);

    let mut b = vec![
        banner(en),
        tool(&tx(
            en,
            "Je lis `shopkit/cart.py` et `tests/test_cart.py`.",
            "Reading `shopkit/cart.py` and `tests/test_cart.py`.",
        )),
        Step::Pause(2500),
        result(&tx(
            en,
            "Cart garde ses lignes dans un dictionnaire par référence",
            "Cart keeps its lines in a dictionary keyed by SKU",
        )),
        Step::Cost(0.15),
        Step::Pause(1500),
        Step::Ask {
            question: tx(
                en,
                "Cart.remove_item doit-il lever NotFound quand l'article n'est pas dans le panier, ou l'ignorer ?",
                "Should Cart.remove_item raise NotFound when the item is not in the cart, or ignore it?",
            ),
            options: vec![
                tx(en, "Lever NotFound", "Raise NotFound"),
                tx(en, "Ignorer", "Ignore"),
            ],
        },
        Step::Say(format!(
            "{BOLD}{}{RESET}",
            tx(en, "Réponse reçue : {reply}", "Answer received: {reply}")
        )),
        Step::Cost(0.35),
        Step::Pause(1200),
    ];
    b.extend(file_steps(&feature, 1800, 0.35, 0.85, en));
    b.extend([
        tool("Bash(python -m unittest discover -s tests -t .)"),
        Step::Pause(1800),
        result(&tx(en, "42 tests, OK (simulé)", "42 tests, OK (simulated)")),
        Step::Say(format!(
            "{GREEN}✓{RESET} {}",
            tx(
                en,
                "`Cart.remove_item` ajoutée avec son test.",
                "Added `Cart.remove_item` with its test.",
            )
        )),
        Step::Cost(1.0),
        Step::Exit(0),
    ]);

    let mut c = vec![
        banner(en),
        tool(&tx(
            en,
            "Je compare `docs/shipping.md` au code de `shopkit/shipping.py`.",
            "Comparing `docs/shipping.md` with the code in `shopkit/shipping.py`.",
        )),
        Step::Pause(4000),
        result(&tx(
            en,
            "2 écarts : seuil de livraison gratuite et forfait",
            "2 differences: free-shipping threshold and flat rate",
        )),
        Step::Cost(0.2),
        Step::Pause(6000),
    ];
    c.extend(file_steps(&docs, 18000, 0.2, 0.9, en));
    c.extend([
        Step::Say(format!(
            "{GREEN}✓{RESET} {}",
            tx(
                en,
                "`docs/shipping.md` est à jour (75,00 € offerts, forfait 4,95 €).",
                "`docs/shipping.md` is up to date (75.00 EUR free, 4.95 EUR flat rate).",
            )
        )),
        Step::Cost(1.0),
        Step::Exit(0),
    ]);

    vec![
        script("vat-rename", &rename, a),
        script("cart-remove-item", &feature, b),
        script("shipping-docs", &docs, c),
    ]
}

/// Ce dont un scénario a besoin pour se jouer (réel dans l'app, simulé en test).
pub trait Sink {
    fn say(&mut self, text: &str);
    /// Attend ; faux si la démo est arrêtée.
    fn pause(&mut self, ms: u64) -> bool;
    fn write(&mut self, file: &FileSpec) -> Result<(), String>;
    /// Pose la question ; `None` si la démo est arrêtée avant la réponse.
    fn ask(&mut self, question: &str, options: &[String]) -> Option<String>;
    fn cost(&mut self, fraction: f64);
}

/// Joue un scénario ; renvoie le code de sortie (1 si la démo est arrêtée ou
/// qu'un fichier ne s'écrit pas).
pub fn run_script(steps: &[Step], sink: &mut dyn Sink) -> u32 {
    let mut reply = String::new();
    for step in steps {
        match step {
            Step::Say(t) => sink.say(&t.replace("{reply}", &reply)),
            Step::Pause(ms) => {
                if !sink.pause(*ms) {
                    return 1;
                }
            }
            Step::Write(f) => {
                if sink.write(f).is_err() {
                    return 1;
                }
            }
            Step::Ask { question, options } => match sink.ask(question, options) {
                Some(r) => reply = r,
                None => return 1,
            },
            Step::Cost(f) => sink.cost(*f),
            Step::Exit(code) => return *code,
        }
    }
    0
}

// ---------- État en mémoire ----------

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentCost {
    pub agent_id: i64,
    pub tokens: i64,
    pub cost_usd: f64,
    pub model: String,
}

#[derive(Default)]
pub struct DemoRuntime {
    cancel: Mutex<Option<Arc<AtomicBool>>>,
    costs: Mutex<HashMap<i64, AgentCost>>,
}

impl DemoRuntime {
    /// Tokens et coût simulés d'un agent de la démo (None hors démo).
    pub fn cost_of(&self, agent_id: i64) -> Option<AgentCost> {
        self.costs.lock().ok()?.get(&agent_id).cloned()
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub active: bool,
    pub project_id: Option<i64>,
    pub agents: Vec<AgentCost>,
}

fn status(app: &tauri::AppHandle) -> Result<Status, String> {
    let pid = {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        project_id(&conn)
    };
    let mut agents: Vec<AgentCost> = app
        .state::<DemoRuntime>()
        .costs
        .lock()
        .map(|m| m.values().cloned().collect())
        .unwrap_or_default();
    agents.sort_by_key(|a| a.agent_id);
    Ok(Status {
        active: pid.is_some(),
        project_id: pid,
        agents,
    })
}

// ---------- Dépôt de démonstration ----------

const GIT_ID: [&str; 6] = [
    "-c",
    "user.name=Demo",
    "-c",
    "user.email=demo@psas.local",
    "-c",
    "commit.gpgsign=false",
];

/// Dépôt git de la fixture `shop`, un commit initial sur `main`.
fn create_repo(repo: &Path) -> Result<(), String> {
    std::fs::create_dir_all(repo).map_err(|e| format!("Démo : {e}"))?;
    tasks::write_files(repo, &fixture::shop_files())?;
    crate::git::run(repo, &["init", "-q", "-b", "main"])?;
    crate::git::run(repo, &["add", "-A"])?;
    let mut args: Vec<&str> = GIT_ID.to_vec();
    args.extend(["commit", "-q", "-m", "Initial commit"]);
    crate::git::run(repo, &args)?;
    Ok(())
}

fn pace() -> f64 {
    std::env::var(PACE_ENV)
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|p| *p > 0.0)
        .unwrap_or(1.0)
}

// ---------- Simulation dans l'app ----------

struct LiveSink {
    app: tauri::AppHandle,
    session: crate::terminal::VirtualSession,
    runtime_cancel: Arc<AtomicBool>,
    agent_id: i64,
    project_id: i64,
    worktree: PathBuf,
    total_tokens: i64,
    total_cost: f64,
    model: String,
    pace: f64,
}

impl LiveSink {
    fn cancelled(&self) -> bool {
        self.session.cancel.load(Ordering::SeqCst) || self.runtime_cancel.load(Ordering::SeqCst)
    }

    fn push(&self, text: &str) {
        self.app
            .state::<crate::terminal::Terminals>()
            .virtual_push(self.session.id, text);
    }
}

impl Sink for LiveSink {
    fn say(&mut self, text: &str) {
        self.push(&format!("{text}\r\n"));
    }

    fn pause(&mut self, ms: u64) -> bool {
        let end = Instant::now() + Duration::from_millis((ms as f64 * self.pace) as u64);
        while Instant::now() < end {
            if self.cancelled() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        !self.cancelled()
    }

    fn write(&mut self, file: &FileSpec) -> Result<(), String> {
        tasks::write_files(&self.worktree, std::slice::from_ref(file))?;
        // Le diff du nœud se rafraîchit à chaque changement de sessions.
        (crate::terminal::change_notifier(&self.app))();
        Ok(())
    }

    fn ask(&mut self, question: &str, options: &[String]) -> Option<String> {
        let meta = json!({ "options": options });
        let msg = {
            let db = self.app.state::<Db>();
            let conn = db.0.lock().ok()?;
            chat::add(
                &conn,
                self.project_id,
                chat::ROLE_ORCHESTRATOR,
                question,
                Some(self.agent_id),
                chat::KIND_ASK,
                Some(&meta),
            )
            .ok()?
        };
        let _ = self.app.emit("chat-changed", self.project_id);
        crate::alerts::ask_user(&self.app, &msg);
        // La réponse arrive comme la saisie d'un terminal : texte puis Entrée.
        let mut line = String::new();
        loop {
            if self.cancelled() {
                return None;
            }
            match self.session.input.recv_timeout(Duration::from_millis(100)) {
                Ok(bytes) => {
                    let s = String::from_utf8_lossy(&bytes).into_owned();
                    self.push(&s.replace('\r', "\r\n"));
                    for ch in s.chars() {
                        match ch {
                            '\r' | '\n' if !line.trim().is_empty() => {
                                return Some(line.trim().to_string());
                            }
                            '\r' | '\n' => {}
                            '\u{7f}' | '\u{8}' => {
                                line.pop();
                            }
                            c => line.push(c),
                        }
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    fn cost(&mut self, fraction: f64) {
        let f = fraction.clamp(0.0, 1.0);
        if let Ok(mut m) = self.app.state::<DemoRuntime>().costs.lock() {
            m.insert(
                self.agent_id,
                AgentCost {
                    agent_id: self.agent_id,
                    tokens: (self.total_tokens as f64 * f) as i64,
                    cost_usd: self.total_cost * f,
                    model: self.model.clone(),
                },
            );
        }
        let _ = self.app.emit("demo-changed", ());
    }
}

fn spawn_agent_session(
    app: &tauri::AppHandle,
    runtime_cancel: &Arc<AtomicBool>,
    agent: &crate::agents::Agent,
    script: Script,
) -> Result<(), String> {
    let terminals = app.state::<crate::terminal::Terminals>();
    let notifier = crate::terminal::change_notifier(app);
    let session = terminals.spawn_virtual(
        agent.project_id,
        Some(agent.id),
        Some(DEMO_CLI.to_string()),
        &notifier,
    )?;
    let sid = session.id;
    let mut sink = LiveSink {
        app: app.clone(),
        session,
        runtime_cancel: runtime_cancel.clone(),
        agent_id: agent.id,
        project_id: agent.project_id,
        worktree: PathBuf::from(&agent.worktree_path),
        total_tokens: script.total_tokens(),
        total_cost: script.total_cost(),
        model: script.model.clone(),
        pace: pace(),
    };
    let handle = app.clone();
    std::thread::spawn(move || {
        let code = run_script(&script.steps, &mut sink);
        handle.state::<crate::terminal::Terminals>().virtual_exit(
            sid,
            code,
            &crate::terminal::change_notifier(&handle),
        );
    });
    Ok(())
}

// ---------- Démarrage et nettoyage ----------

/// Supprime tout ce que la démo a créé : agents et worktrees, projet (et ses
/// données en cascade), dossier de station, dossier `demo/`, ligne d'état.
/// Sans effet s'il n'y a pas de démo. Ne touche à aucun autre projet.
pub fn purge(db: &Mutex<Connection>, data_dir: &Path) -> Result<(), String> {
    let pid = {
        let conn = db.lock().map_err(|e| e.to_string())?;
        project_id(&conn)
    };
    if let Some(pid) = pid {
        crate::agents::purge_project(db, &data_dir.join("worktrees"), pid)?;
        let conn = db.lock().map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM agents WHERE project_id = ?1", params![pid])
            .map_err(db_err)?;
        projects::remove(&conn, pid)?;
        let _ = std::fs::remove_dir_all(crate::station::station_dir(data_dir, pid));
    }
    {
        let conn = db.lock().map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM demo_state", []).map_err(db_err)?;
    }
    let dir = data_dir.join(DEMO_DIR);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| format!("Démo : {e}"))?;
    }
    Ok(())
}

/// Au démarrage de l'app : une démo laissée par une session précédente est effacée.
pub fn purge_leftover(app: &tauri::AppHandle) {
    let Ok(dir) = app.path().app_data_dir() else {
        return;
    };
    let db = app.state::<Db>();
    let _ = purge(&db.0, &dir);
}

fn start_blocking(app: &tauri::AppHandle) -> Result<Status, String> {
    if !fake::enabled_for_demo() {
        return Err("Mode démo indisponible".into());
    }
    let data = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let db = app.state::<Db>();
    let (already, en) = {
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        (
            project_id(&conn).is_some(),
            crate::alerts::is_english(crate::settings::load(&conn)?.language),
        )
    };
    if already {
        return status(app);
    }
    let result = (|| -> Result<(), String> {
        let repo = data.join(DEMO_DIR).join("shopkit");
        let _ = std::fs::remove_dir_all(data.join(DEMO_DIR));
        create_repo(&repo)?;
        let (project, profile) = {
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            let project = projects::add(&conn, &repo.to_string_lossy())?;
            let name = tx(en, "shopkit (démo)", "shopkit (demo)");
            conn.execute(
                "UPDATE projects SET name = ?1 WHERE id = ?2",
                params![name, project.id],
            )
            .map_err(db_err)?;
            conn.execute(
                "INSERT INTO demo_state (id, project_id, dir, started_at) VALUES (1, ?1, ?2, ?3)",
                params![
                    project.id,
                    repo.to_string_lossy(),
                    crate::usage::ingest::now_ms()
                ],
            )
            .map_err(db_err)?;
            let profile = crate::profiles::list(&conn)?
                .into_iter()
                .find(|p| p.role == crate::profiles::Role::Dev)
                .map(|p| p.id);
            (project, profile)
        };
        let cancel = Arc::new(AtomicBool::new(false));
        if let Ok(mut c) = app.state::<DemoRuntime>().cancel.lock() {
            *c = Some(cancel.clone());
        }
        let root = data.join("worktrees");
        let mut created = Vec::new();
        for s in build_scripts(en) {
            let agent =
                crate::agents::create(&db.0, &root, project.id, &s.name, Some(DEMO_CLI), profile)?;
            created.push((agent, s));
        }
        for (agent, s) in created {
            spawn_agent_session(app, &cancel, &agent, s)?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        stop_blocking(app);
        return Err(e);
    }
    let _ = app.emit("demo-changed", ());
    status(app)
}

fn stop_blocking(app: &tauri::AppHandle) {
    let rt = app.state::<DemoRuntime>();
    if let Ok(mut c) = rt.cancel.lock()
        && let Some(flag) = c.take()
    {
        flag.store(true, Ordering::SeqCst);
    }
    let db = app.state::<Db>();
    let ids: Vec<i64> =
        db.0.lock()
            .ok()
            .and_then(|conn| project_id(&conn).map(|pid| (conn, pid)))
            .and_then(|(conn, pid)| crate::agents::list(&conn, pid).ok())
            .map(|l| l.into_iter().map(|a| a.id).collect())
            .unwrap_or_default();
    for id in &ids {
        app.state::<crate::terminal::Terminals>()
            .close_agent(*id, app);
    }
    if let Some(alerts) = app.try_state::<crate::alerts::Alerts>() {
        alerts.forget_agents(&ids);
    }
    if let Ok(dir) = app.path().app_data_dir() {
        let _ = purge(&db.0, &dir);
    }
    if let Ok(mut m) = rt.costs.lock() {
        m.clear();
    }
    let _ = app.emit("demo-changed", ());
    let _ = app.emit("alerts-changed", ());
    (crate::terminal::change_notifier(app))();
}

// ---------- Commandes ----------

#[tauri::command]
pub async fn demo_status(app: tauri::AppHandle) -> Result<Status, String> {
    crate::blocking(move || status(&app)).await
}

/// Crée le projet démo et lance ses agents simulés.
#[tauri::command]
pub async fn demo_start(app: tauri::AppHandle) -> Result<Status, String> {
    crate::blocking(move || start_blocking(&app)).await
}

/// Quitte la démo : supprime tout ce qu'elle a créé.
#[tauri::command]
pub async fn demo_stop(app: tauri::AppHandle) -> Result<Status, String> {
    crate::blocking(move || {
        stop_blocking(&app);
        status(&app)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::test_util::temp_repo;

    /// Joue un scénario sans temps ni app, en notant ce qui se passe.
    #[derive(Default)]
    struct Recorder {
        said: Vec<String>,
        written: Vec<String>,
        asked: Vec<(String, Vec<String>)>,
        costs: Vec<f64>,
        reply: Option<String>,
        cancel_after_pauses: Option<usize>,
        pauses: usize,
    }

    impl Sink for Recorder {
        fn say(&mut self, text: &str) {
            self.said.push(text.to_string());
        }
        fn pause(&mut self, _ms: u64) -> bool {
            self.pauses += 1;
            self.cancel_after_pauses.is_none_or(|n| self.pauses <= n)
        }
        fn write(&mut self, file: &FileSpec) -> Result<(), String> {
            self.written.push(file.path.clone());
            Ok(())
        }
        fn ask(&mut self, question: &str, options: &[String]) -> Option<String> {
            self.asked.push((question.to_string(), options.to_vec()));
            self.reply.clone()
        }
        fn cost(&mut self, fraction: f64) {
            self.costs.push(fraction);
        }
    }

    #[test]
    fn scenarios_jouables_avec_diffs_demande_et_couts() {
        for en in [false, true] {
            let scripts = build_scripts(en);
            assert_eq!(scripts.len(), 3);
            for s in &scripts {
                assert!(s.total_tokens() > 0, "{}", s.name);
                assert!(s.total_cost() > 0.0, "{}", s.name);
                let mut r = Recorder {
                    reply: Some("Lever NotFound".into()),
                    ..Recorder::default()
                };
                assert_eq!(run_script(&s.steps, &mut r), 0, "{}", s.name);
                assert!(!r.written.is_empty(), "{} écrit des fichiers", s.name);
                // Coût croissant, terminé à 100 %.
                assert!(r.costs.windows(2).all(|w| w[0] <= w[1]), "{}", s.name);
                assert_eq!(r.costs.last(), Some(&1.0));
                assert!(r.said[0].contains("démo") || r.said[0].contains("demo"));
            }
        }
    }

    #[test]
    fn une_seule_demande_avec_options_et_la_reponse_est_reprise() {
        let scripts = build_scripts(false);
        let asking: Vec<&Script> = scripts
            .iter()
            .filter(|s| s.steps.iter().any(|x| matches!(x, Step::Ask { .. })))
            .collect();
        assert_eq!(asking.len(), 1);
        let mut r = Recorder {
            reply: Some("Ignorer".into()),
            ..Recorder::default()
        };
        run_script(&asking[0].steps, &mut r);
        assert_eq!(r.asked.len(), 1);
        assert!((1..=3).contains(&r.asked[0].1.len()));
        assert!(r.said.iter().any(|l| l.contains("Réponse reçue : Ignorer")));
    }

    #[test]
    fn arret_pendant_une_pause_ou_une_demande() {
        let scripts = build_scripts(false);
        let mut r = Recorder {
            cancel_after_pauses: Some(1),
            ..Recorder::default()
        };
        assert_eq!(run_script(&scripts[0].steps, &mut r), 1);
        // Sans réponse (démo quittée pendant la question) : arrêt sans écrire.
        let mut r2 = Recorder::default();
        assert_eq!(run_script(&scripts[1].steps, &mut r2), 1);
        assert!(r2.written.is_empty());
    }

    #[test]
    fn solutions_applicables_au_depot_de_demo() {
        let d = std::env::temp_dir().join(format!("psas-demo-repo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        create_repo(&d).unwrap();
        assert!(crate::git::is_repo(&d));
        let base = crate::git::current_branch(&d).unwrap();
        assert_eq!(base, "main");
        for s in build_scripts(false) {
            let mut files = Vec::new();
            for st in &s.steps {
                if let Step::Write(f) = st {
                    files.push(f.clone());
                }
            }
            tasks::write_files(&d, &files).unwrap();
            let stats = crate::git::diff_stats(&d, &base).unwrap();
            assert!(stats.files_changed >= 1, "{}", s.name);
            crate::git::run(&d, &["checkout", "-q", "--", "."]).unwrap();
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    fn conn() -> Mutex<Connection> {
        let c = Connection::open_in_memory().unwrap();
        projects::init(&c).unwrap();
        c.pragma_update(None, "foreign_keys", true).unwrap();
        crate::agents::init(&c).unwrap();
        crate::usage::store::init(&c).unwrap();
        crate::bench::init(&c).unwrap();
        init(&c).unwrap();
        Mutex::new(c)
    }

    fn setup_demo(
        db: &Mutex<Connection>,
        data: &Path,
        real: &Path,
    ) -> (i64, i64, PathBuf, PathBuf) {
        let c = db.lock().unwrap();
        let real_p = projects::add(&c, &real.to_string_lossy()).unwrap();
        let repo = data.join(DEMO_DIR).join("shopkit");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join("a.txt"), "x").unwrap();
        let demo_p = projects::add(&c, &repo.to_string_lossy()).unwrap();
        c.execute(
            "INSERT INTO demo_state (id, project_id, dir, started_at) VALUES (1, ?1, ?2, 0)",
            params![demo_p.id, repo.to_string_lossy()],
        )
        .unwrap();
        for (p, n) in [(demo_p.id, "demo-a"), (real_p.id, "vrai")] {
            c.execute(
                "INSERT INTO agents (project_id, name, cli_id, branch, base_branch, worktree_path, created_at)
                 VALUES (?1, ?2, 'fake', 'b', 'main', ?3, 0)",
                params![p, n, data.join("worktrees").join("zz-absent").to_string_lossy()],
            )
            .unwrap();
        }
        let stations = crate::station::station_dir(data, demo_p.id);
        std::fs::create_dir_all(&stations).unwrap();
        (real_p.id, demo_p.id, repo, stations)
    }

    #[test]
    fn nettoyage_supprime_la_demo_et_rien_d_autre() {
        let root = std::env::temp_dir().join(format!("psas-demo-purge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("data");
        let real = temp_repo("demo-purge-real");
        std::fs::create_dir_all(&data).unwrap();
        let db = conn();
        let (real_id, demo_id, repo, stations) = setup_demo(&db, &data, &real);
        assert!(repo.exists());

        purge(&db, &data).unwrap();

        assert!(!data.join(DEMO_DIR).exists());
        assert!(!stations.exists());
        let c = db.lock().unwrap();
        assert_eq!(project_id(&c), None);
        let left = projects::list(&c).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, real_id);
        assert_ne!(left[0].id, demo_id);
        let agents: i64 = c
            .query_row("SELECT COUNT(*) FROM agents", [], |r| r.get(0))
            .unwrap();
        assert_eq!(agents, 1, "l'agent du vrai projet reste");
        // Le projet réel et son dossier n'ont pas bougé.
        assert!(real.join("a.txt").exists());
        drop(c);
        // Idempotent : une seconde fois ne fait rien et ne casse rien.
        purge(&db, &data).unwrap();
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&real);
    }

    #[test]
    fn la_demo_n_entre_pas_dans_les_statistiques() {
        let root = std::env::temp_dir().join(format!("psas-demo-stats-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let real = temp_repo("demo-stats-real");
        let db = conn();
        let (real_id, _demo_id, _repo, _st) = setup_demo(&db, &data, &real);
        let c = db.lock().unwrap();
        // Le tableau de bord ne voit que les projets de l'utilisateur.
        let seen = real_projects(&c).unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].id, real_id);
        assert_eq!(agent_count(&c), 1);
        // Jouer tous les scénarios n'écrit ni consommation ni résultat de banc.
        for s in build_scripts(false) {
            let mut r = Recorder {
                reply: Some("x".into()),
                ..Recorder::default()
            };
            run_script(&s.steps, &mut r);
        }
        for table in ["usage_events", "bench_results"] {
            let n: i64 = c
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 0, "{table}");
        }
        drop(c);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&real);
    }

    #[test]
    fn la_cli_factice_du_banc_reste_debug_pour_le_banc() {
        // La démo réutilise la CLI factice ; le banc, lui, ne l'expose qu'en debug.
        assert_eq!(DEMO_CLI, fake::FAKE_ID);
        assert_eq!(fake::enabled(), cfg!(debug_assertions));
        assert!(fake::enabled_for_demo());
    }
}
