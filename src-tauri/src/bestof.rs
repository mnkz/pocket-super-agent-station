//! M8.1 : Best-of-N multi-CLI. La même tâche part sur plusieurs CLI en
//! parallèle (un agent et un worktree chacune) ; on compare les résultats puis
//! on garde la meilleure branche (fusion dans la base) et on supprime les
//! autres. Toute la logique est ici, l'interface n'affiche que le résultat.

use crate::agents::{self, Agent};
use crate::git;
use crate::projects::{self, Db};
use crate::terminal::{SessionInfo, Status, Terminals};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{Emitter, Manager};

/// Nombre de candidats : au moins 2 pour comparer, au plus le maximum d'agents.
const MIN_CANDIDATES: usize = 2;
const MAX_TASK: usize = 20_000;
/// Délai donné à la commande de test d'un candidat.
const TEST_TIMEOUT: Duration = Duration::from_secs(300);
/// Taille de la fin de sortie gardée d'un test.
const OUTPUT_TAIL: usize = 4_000;
/// Un groupe sans agent n'est nettoyé qu'après ce délai (création en cours).
const EMPTY_GROUP_GRACE_SECS: i64 = 120;

pub const TEST_RUNNING: &str = "running";
pub const TEST_PASS: &str = "pass";
pub const TEST_FAIL: &str = "fail";
pub const TEST_TIMEOUT_STATUS: &str = "timeout";

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Base de données

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: i64,
    pub project_id: i64,
    pub task: String,
    pub test_command: Option<String>,
    pub created_at: i64,
    /// Agent gardé ; `None` tant que rien n'a été choisi.
    pub picked_agent_id: Option<i64>,
}

/// Groupe et nombre de candidats restants (liste du projet).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupSummary {
    #[serde(flatten)]
    pub group: Group,
    pub candidates: usize,
}

const GROUP_COLS: &str = "id, project_id, task, test_command, created_at, picked_agent_id";

fn group_row(r: &rusqlite::Row) -> rusqlite::Result<Group> {
    Ok(Group {
        id: r.get(0)?,
        project_id: r.get(1)?,
        task: r.get(2)?,
        test_command: r.get(3)?,
        created_at: r.get(4)?,
        picked_agent_id: r.get(5)?,
    })
}

/// À appeler après `agents::init` et `projects::init`.
pub fn init(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS bestof_groups (
            id INTEGER PRIMARY KEY,
            project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            task TEXT NOT NULL,
            test_command TEXT,
            created_at INTEGER NOT NULL,
            picked_agent_id INTEGER
        )",
        [],
    )
    .map_err(db_err)?;
    // Résultat des tests d'un candidat, gardé tant que le candidat existe.
    conn.execute(
        "CREATE TABLE IF NOT EXISTS bestof_tests (
            agent_id INTEGER PRIMARY KEY REFERENCES agents(id) ON DELETE CASCADE,
            group_id INTEGER NOT NULL REFERENCES bestof_groups(id) ON DELETE CASCADE,
            status TEXT NOT NULL,
            exit_code INTEGER,
            duration_ms INTEGER NOT NULL,
            output TEXT NOT NULL,
            ran_at INTEGER NOT NULL
        )",
        [],
    )
    .map_err(db_err)?;
    // Migration : appartenance d'un agent à un groupe Best-of-N.
    let has_col = conn
        .prepare("SELECT 1 FROM pragma_table_info('agents') WHERE name = 'bestof_group'")
        .and_then(|mut s| s.exists([]))
        .map_err(db_err)?;
    if !has_col {
        conn.execute("ALTER TABLE agents ADD COLUMN bestof_group INTEGER", [])
            .map_err(db_err)?;
    }
    Ok(())
}

/// Groupe sans lancement : les agents y sont rattachés par l'appelant (comparaison
/// « avec / sans skill »).
pub fn new_group(conn: &Connection, project_id: i64, task: &str) -> Result<Group, String> {
    conn.execute(
        "INSERT INTO bestof_groups (project_id, task, test_command, created_at) VALUES (?1, ?2, NULL, ?3)",
        params![project_id, task, now_secs()],
    )
    .map_err(db_err)?;
    get_group(conn, conn.last_insert_rowid())
}

pub fn get_group(conn: &Connection, id: i64) -> Result<Group, String> {
    conn.query_row(
        &format!("SELECT {GROUP_COLS} FROM bestof_groups WHERE id = ?1"),
        params![id],
        group_row,
    )
    .optional()
    .map_err(db_err)?
    .ok_or_else(|| "Groupe Best-of-N introuvable".to_string())
}

/// Candidats (agents) d'un groupe, du plus ancien au plus récent.
pub fn group_agents(conn: &Connection, group_id: i64) -> Result<Vec<Agent>, String> {
    let ids = conn
        .prepare("SELECT id FROM agents WHERE bestof_group = ?1 ORDER BY id")
        .map_err(db_err)?
        .query_map(params![group_id], |r| r.get::<_, i64>(0))
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?;
    ids.into_iter().map(|id| agents::get(conn, id)).collect()
}

/// Groupes d'un projet (le plus récent d'abord) ; les groupes sans aucun
/// candidat restant sont effacés au passage.
pub fn list_groups(conn: &Connection, project_id: i64) -> Result<Vec<GroupSummary>, String> {
    conn.execute(
        "DELETE FROM bestof_groups WHERE project_id = ?1 AND created_at < ?2
         AND NOT EXISTS (SELECT 1 FROM agents WHERE agents.bestof_group = bestof_groups.id)",
        params![project_id, now_secs() - EMPTY_GROUP_GRACE_SECS],
    )
    .map_err(db_err)?;
    let groups = conn
        .prepare(&format!(
            "SELECT {GROUP_COLS} FROM bestof_groups WHERE project_id = ?1 ORDER BY id DESC"
        ))
        .map_err(db_err)?
        .query_map(params![project_id], group_row)
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?;
    groups
        .into_iter()
        .map(|group| {
            let candidates = conn
                .query_row(
                    "SELECT COUNT(*) FROM agents WHERE bestof_group = ?1",
                    params![group.id],
                    |r| r.get::<_, i64>(0),
                )
                .map_err(db_err)? as usize;
            Ok(GroupSummary { group, candidates })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Création

/// Profil `dev` à utiliser pour une CLI : un profil dev de cette CLI (celui
/// d'origine de préférence), sinon un profil dev en `auto` (le routage choisit
/// alors le modèle de la CLI).
fn dev_profile(conn: &Connection, cli: &str) -> Result<Option<crate::profiles::Profile>, String> {
    let mut dev: Vec<_> = crate::profiles::list(conn)?
        .into_iter()
        .filter(|p| p.role == crate::profiles::Role::Dev)
        .filter(|p| p.cli_id == cli || crate::routing::is_auto(p.model.as_deref()))
        .collect();
    dev.sort_by_key(|p| (p.cli_id != cli, !p.builtin, p.id));
    Ok(dev.into_iter().next())
}

/// Crée le groupe et un agent par CLI (sans les lancer). Refuse au-delà de
/// `maxAgents` ; en cas d'échec, tout ce qui a été créé est retiré.
pub fn create_group(
    db: &Mutex<Connection>,
    worktrees_root: &Path,
    project_id: i64,
    task: &str,
    clis: &[String],
    tier: Option<&str>,
    test_command: Option<&str>,
) -> Result<(Group, Vec<Agent>), String> {
    let task = task.trim();
    if task.is_empty() {
        return Err("La tâche est vide".into());
    }
    if task.chars().count() > MAX_TASK {
        return Err(format!("Tâche trop longue (max {MAX_TASK} caractères)"));
    }
    if clis.len() < MIN_CANDIDATES {
        return Err(format!(
            "Choisissez au moins {MIN_CANDIDATES} CLI pour comparer"
        ));
    }
    let mut seen = HashSet::new();
    if let Some(dup) = clis.iter().find(|c| !seen.insert(c.as_str())) {
        return Err(format!("CLI en double : {dup}"));
    }
    let explicit = match tier.map(str::trim).filter(|t| !t.is_empty()) {
        None => None,
        Some(t) => Some(
            crate::routing::Tier::parse(t)
                .ok_or_else(|| format!("Niveau invalide : {t} (light, standard ou heavy)"))?,
        ),
    };
    let test_command = test_command.map(str::trim).filter(|c| !c.is_empty());
    let (profiles, group) = {
        let conn = db.lock().map_err(|e| e.to_string())?;
        let max = crate::station::load(&conn, project_id)?.max_agents as usize;
        let present = crate::resume::running_count(&conn, project_id)? as usize;
        if present + clis.len() > max {
            return Err(format!(
                "Limite atteinte : {} candidats demandés mais ce projet autorise {max} agent(s) dont {present} déjà présent(s) (réglage « Agents max » de la station)",
                clis.len()
            ));
        }
        let profiles = clis
            .iter()
            .map(|c| dev_profile(&conn, c))
            .collect::<Result<Vec<_>, _>>()?;
        conn.execute(
            "INSERT INTO bestof_groups (project_id, task, test_command, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![project_id, task, test_command, now_secs()],
        )
        .map_err(db_err)?;
        let group = get_group(&conn, conn.last_insert_rowid())?;
        (profiles, group)
    };
    let mut created: Vec<Agent> = Vec::new();
    let result = (|| -> Result<(), String> {
        for (cli, profile) in clis.iter().zip(&profiles) {
            let name = format!("best-of {cli}");
            let mut agent = agents::create(
                db,
                worktrees_root,
                project_id,
                &name,
                Some(cli),
                profile.as_ref().map(|p| p.id),
            )?;
            created.push(agent.clone());
            let conn = db.lock().map_err(|e| e.to_string())?;
            conn.execute(
                "UPDATE agents SET bestof_group = ?1 WHERE id = ?2",
                params![group.id, agent.id],
            )
            .map_err(db_err)?;
            // Profil en `auto` : niveau demandé, sinon classé d'après la tâche.
            if profile
                .as_ref()
                .is_some_and(|p| crate::routing::is_auto(p.model.as_deref()))
            {
                let tier = crate::routing::pick_tier(explicit, task);
                let tier = profile.as_ref().map_or(tier, |p| {
                    crate::visual_quality::tier_for(&conn, project_id, p.role, tier, task)
                });
                agents::set_tier(&conn, &mut agent, tier)?;
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        for a in &created {
            let _ = agents::remove(db, a.id, true);
        }
        if let Ok(conn) = db.lock() {
            let _ = conn.execute("DELETE FROM bestof_groups WHERE id = ?1", params![group.id]);
        }
        return Err(e);
    }
    let conn = db.lock().map_err(|e| e.to_string())?;
    let agents = group_agents(&conn, group.id)?;
    Ok((group, agents))
}

// ---------------------------------------------------------------------------
// Tests d'un candidat

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TestResult {
    /// `running`, `pass`, `fail` ou `timeout`.
    pub status: String,
    pub exit_code: Option<i32>,
    pub duration_ms: i64,
    /// Fin de la sortie (stdout et stderr mêlés).
    pub output: String,
}

fn shell_command(command: &str) -> std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new("cmd");
        c.args(["/D", "/S", "/C"])
            .raw_arg(format!("\"{command}\""))
            .creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        c
    }
    #[cfg(not(windows))]
    {
        let mut c = std::process::Command::new("sh");
        c.args(["-c", command]);
        c
    }
}

/// Arrête le processus et ses descendants.
fn kill_tree(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000)
            .output();
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn tail(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut cut = text.len() - max;
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    format!("…{}", &text[cut..])
}

static LOG_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Lance `command` dans `dir` (shell du système) avec un délai maximal.
pub fn run_command(command: &str, dir: &Path, timeout: Duration) -> TestResult {
    use std::process::Stdio;
    let start = Instant::now();
    let fail = |msg: String| TestResult {
        status: TEST_FAIL.into(),
        exit_code: None,
        duration_ms: start.elapsed().as_millis() as i64,
        output: msg,
    };
    if !dir.is_dir() {
        return fail(format!("Dossier introuvable : {}", dir.display()));
    }
    let seq = LOG_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let log = std::env::temp_dir().join(format!("psas-bestof-{}-{seq}.log", std::process::id()));
    let files = std::fs::File::create(&log).and_then(|f| f.try_clone().map(|g| (f, g)));
    let (out, err) = match files {
        Ok(p) => p,
        Err(e) => return fail(format!("Fichier de sortie impossible : {e}")),
    };
    let mut child = match shell_command(command)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(&log);
            return fail(format!("Lancement impossible : {e}"));
        }
    };
    let (status, exit_code) = loop {
        match child.try_wait() {
            Ok(Some(s)) => {
                break (if s.success() { TEST_PASS } else { TEST_FAIL }, s.code());
            }
            Ok(None) if start.elapsed() >= timeout => {
                kill_tree(&mut child);
                break (TEST_TIMEOUT_STATUS, None);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                let _ = std::fs::remove_file(&log);
                return fail(format!("Attente impossible : {e}"));
            }
        }
    };
    let output = std::fs::read(&log)
        .map(|b| tail(String::from_utf8_lossy(&b).trim(), OUTPUT_TAIL))
        .unwrap_or_default();
    let _ = std::fs::remove_file(&log);
    TestResult {
        status: status.into(),
        exit_code,
        duration_ms: start.elapsed().as_millis() as i64,
        output,
    }
}

fn load_test(conn: &Connection, agent_id: i64) -> Result<Option<TestResult>, String> {
    conn.query_row(
        "SELECT status, exit_code, duration_ms, output FROM bestof_tests WHERE agent_id = ?1",
        params![agent_id],
        |r| {
            Ok(TestResult {
                status: r.get(0)?,
                exit_code: r.get(1)?,
                duration_ms: r.get(2)?,
                output: r.get(3)?,
            })
        },
    )
    .optional()
    .map_err(db_err)
}

fn save_test(
    conn: &Connection,
    group_id: i64,
    agent_id: i64,
    t: &TestResult,
) -> Result<(), String> {
    conn.execute(
        "INSERT OR REPLACE INTO bestof_tests (agent_id, group_id, status, exit_code, duration_ms, output, ran_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            agent_id,
            group_id,
            t.status,
            t.exit_code,
            t.duration_ms,
            t.output,
            now_secs()
        ],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Candidats dont les tests tournent en ce moment.
static RUNNING: Mutex<Vec<i64>> = Mutex::new(Vec::new());

fn is_running(agent_id: i64) -> bool {
    RUNNING.lock().is_ok_and(|v| v.contains(&agent_id))
}

/// Réserve le lancement des tests d'un candidat ; faux s'ils tournent déjà.
fn claim(agent_id: i64) -> bool {
    match RUNNING.lock() {
        Ok(mut v) if !v.contains(&agent_id) => {
            v.push(agent_id);
            true
        }
        _ => false,
    }
}

fn release(agent_id: i64) {
    if let Ok(mut v) = RUNNING.lock() {
        v.retain(|a| *a != agent_id);
    }
}

/// Lance les tests du candidat puis mémorise le résultat. Bloquant.
pub fn run_and_store(
    db: &Mutex<Connection>,
    group_id: i64,
    agent: &Agent,
    command: &str,
    timeout: Duration,
) -> Result<TestResult, String> {
    let result = run_command(command, Path::new(&agent.worktree_path), timeout);
    let conn = db.lock().map_err(|e| e.to_string())?;
    // Le candidat a pu être supprimé entre-temps : rien à mémoriser.
    if agents::get(&conn, agent.id).is_ok() {
        save_test(&conn, group_id, agent.id, &result)?;
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// Comparaison

/// État d'un candidat.
pub const STATE_RUNNING: &str = "running";
pub const STATE_DONE: &str = "done";
pub const STATE_FAILED: &str = "failed";
/// Aucune session (app relancée) : le travail reste sur disque.
pub const STATE_IDLE: &str = "idle";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub agent_id: i64,
    pub name: String,
    pub cli_id: Option<String>,
    pub branch: String,
    /// Modèle (réel si connu, sinon prévu) ; voir `model_planned`.
    pub model: Option<String>,
    pub model_planned: bool,
    pub state: String,
    pub duration_secs: Option<u64>,
    pub files_changed: usize,
    pub insertions: usize,
    pub deletions: usize,
    /// `None` : aucune consommation connue pour ce candidat.
    pub tokens: Option<i64>,
    pub cost_usd: Option<f64>,
    pub cost_partial: bool,
    pub tests: Option<TestResult>,
    pub picked: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub group: Group,
    pub candidates: Vec<Candidate>,
    /// Meilleur candidat, connu une fois tous les candidats terminés (tests compris).
    pub best_agent_id: Option<i64>,
}

/// Un candidat terminé sans aucun changement n'est ni « OK » ni gardable.
pub const STATE_NOCHANGE: &str = "nochange";

fn refine_state(state: &'static str, diff: Option<&git::DiffStats>) -> &'static str {
    match diff {
        Some(d) if (state == STATE_DONE || state == STATE_IDLE) && d.files_changed == 0 => {
            STATE_NOCHANGE
        }
        _ => state,
    }
}

fn state_of(session: Option<&SessionInfo>) -> (&'static str, Option<u64>) {
    let Some(s) = session else {
        return (STATE_IDLE, None);
    };
    let now = crate::usage::ingest::now_ms().max(0) as u64 / 1000;
    match s.status {
        Status::Running => (STATE_RUNNING, Some(now.saturating_sub(s.started_at))),
        Status::Exited => {
            let dur = s.ended_at.map(|e| e.saturating_sub(s.started_at));
            if s.exit_code == Some(0) && !s.stopped {
                (STATE_DONE, dur)
            } else {
                (STATE_FAILED, dur)
            }
        }
    }
}

/// Un candidat peut être comparé et testé : il a fini (ou n'a plus de session).
fn finished(c: &Candidate) -> bool {
    c.state == STATE_DONE || c.state == STATE_IDLE
}

fn tests_running(c: &Candidate) -> bool {
    c.tests.as_ref().is_some_and(|t| t.status == TEST_RUNNING)
}

/// Meilleur candidat : parmi ceux qui ont fini sans échec de test, les tests OK
/// d'abord, puis le moins de tokens (inconnu en dernier), puis le plus ancien.
/// `None` tant qu'un candidat tourne ou que des tests sont en cours.
pub fn best_candidate(cands: &[Candidate], has_tests: bool) -> Option<i64> {
    if cands
        .iter()
        .any(|c| c.state == STATE_RUNNING || tests_running(c))
    {
        return None;
    }
    let passed = |c: &Candidate| c.tests.as_ref().is_some_and(|t| t.status == TEST_PASS);
    let failed = |c: &Candidate| {
        c.tests
            .as_ref()
            .is_some_and(|t| t.status == TEST_FAIL || t.status == TEST_TIMEOUT_STATUS)
    };
    cands
        .iter()
        .filter(|c| finished(c) && !failed(c) && (!has_tests || passed(c)))
        .min_by_key(|c| (c.tokens.unwrap_or(i64::MAX), c.agent_id))
        .map(|c| c.agent_id)
}

/// Lance en arrière-plan les tests des candidats terminés qui n'en ont pas
/// encore ; `Candidate::tests` passe à `running` pour ceux-là.
fn spawn_missing_tests(app: &tauri::AppHandle, group: &Group, cands: &mut [Candidate]) {
    let Some(command) = group.test_command.clone() else {
        return;
    };
    for c in cands.iter_mut() {
        if !finished(c) || c.tests.is_some() {
            continue;
        }
        if is_running(c.agent_id) || !claim(c.agent_id) {
            c.tests = Some(running_result());
            continue;
        }
        c.tests = Some(running_result());
        let (app, command, group_id, agent_id) =
            (app.clone(), command.clone(), group.id, c.agent_id);
        std::thread::spawn(move || {
            let db = app.state::<Db>();
            let agent =
                db.0.lock()
                    .ok()
                    .and_then(|c| agents::get(&c, agent_id).ok());
            if let Some(agent) = agent {
                let _ = run_and_store(&db.0, group_id, &agent, &command, TEST_TIMEOUT);
            }
            release(agent_id);
            let _ = app.emit("bestof-changed", group_id);
        });
    }
}

fn running_result() -> TestResult {
    TestResult {
        status: TEST_RUNNING.into(),
        exit_code: None,
        duration_ms: 0,
        output: String::new(),
    }
}

fn compare(app: &tauri::AppHandle, group_id: i64) -> Result<Comparison, String> {
    let db = app.state::<Db>();
    let (group, members, tests, usage) = {
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let group = get_group(&conn, group_id)?;
        let members = group_agents(&conn, group_id)?;
        let mut tests = HashMap::new();
        for a in &members {
            if let Some(t) = load_test(&conn, a.id)? {
                tests.insert(a.id, t);
            }
        }
        let names: Vec<(i64, String)> = members.iter().map(|a| (a.id, a.name.clone())).collect();
        let groups = crate::usage::query::load_groups(&conn, None).unwrap_or_default();
        let resolver = crate::usage::paths::Resolver::load(&conn)?;
        let usage = crate::usage::query::by_agent(&groups, &resolver, group.project_id, &names);
        (group, members, tests, usage)
    };
    let terminals = app.state::<Terminals>();
    let mut cands: Vec<Candidate> = members
        .into_iter()
        .map(|a| {
            let (state, duration_secs) = state_of(terminals.session_for_agent(a.id).as_ref());
            let diff_res = git::diff_stats(Path::new(&a.worktree_path), &a.base_branch);
            let state = refine_state(state, diff_res.as_ref().ok());
            let diff = diff_res.unwrap_or_default();
            let u = usage.iter().find(|u| u.agent_id == Some(a.id));
            let tokens = u
                .map(|u| {
                    u.totals.input + u.totals.output + u.totals.cache_read + u.totals.cache_write
                })
                .filter(|t| *t > 0);
            Candidate {
                agent_id: a.id,
                name: a.name.clone(),
                cli_id: a.cli_id.clone(),
                branch: a.branch.clone(),
                model: None,
                model_planned: false,
                state: state.into(),
                duration_secs,
                files_changed: diff.files_changed,
                insertions: diff.insertions,
                deletions: diff.deletions,
                tokens,
                cost_usd: tokens.and(u.map(|u| u.totals.cost_usd)),
                cost_partial: u.is_some_and(|u| u.totals.cost_partial),
                tests: tests.get(&a.id).cloned(),
                picked: group.picked_agent_id == Some(a.id),
            }
        })
        .collect();
    if group.picked_agent_id.is_none() {
        spawn_missing_tests(app, &group, &mut cands);
    }
    let best = if group.picked_agent_id.is_none() {
        best_candidate(&cands, group.test_command.is_some())
    } else {
        None
    };
    Ok(Comparison {
        group,
        candidates: cands,
        best_agent_id: best,
    })
}

// ---------------------------------------------------------------------------
// Garder un candidat

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PickOutcome {
    /// Branche fusionnée dans la base.
    pub merged_branch: String,
    pub base_branch: String,
    /// Candidats supprimés (worktree et branche).
    pub removed: Vec<i64>,
    /// Suppressions qui ont échoué (la fusion, elle, est faite).
    pub failures: Vec<String>,
}

fn first_line(text: &str, max: usize) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    if line.chars().count() <= max {
        line.to_string()
    } else {
        format!("{}…", line.chars().take(max).collect::<String>())
    }
}

/// Fusionne la branche du gagnant dans la base du dépôt principal puis supprime
/// les autres candidats. `close` ferme le terminal d'un agent avant sa
/// suppression. Refuse si le dépôt principal est sale, n'est pas sur la base
/// du groupe, ou si la fusion donnerait un conflit.
#[cfg_attr(not(test), allow(dead_code))]
pub fn pick(
    db: &Mutex<Connection>,
    group_id: i64,
    agent_id: i64,
    close: &dyn Fn(i64),
) -> Result<PickOutcome, String> {
    pick_with(db, group_id, agent_id, close, false)
}

/// Comme `pick`. Si le diff du candidat contient un secret (M10.1), la fusion est
/// refusée avec une erreur préfixée `SECRETS:` sauf si `allow_secrets`.
pub fn pick_with(
    db: &Mutex<Connection>,
    group_id: i64,
    agent_id: i64,
    close: &dyn Fn(i64),
    allow_secrets: bool,
) -> Result<PickOutcome, String> {
    let (group, members, project_path) = {
        let conn = db.lock().map_err(|e| e.to_string())?;
        let group = get_group(&conn, group_id)?;
        let members = group_agents(&conn, group_id)?;
        let path = projects::list(&conn)?
            .into_iter()
            .find(|p| p.id == group.project_id)
            .ok_or("Projet introuvable")?
            .path;
        (group, members, path)
    };
    if group.picked_agent_id.is_some() {
        return Err("Un candidat a déjà été gardé pour ce groupe".into());
    }
    let winner = members
        .iter()
        .find(|a| a.id == agent_id)
        .ok_or("Ce candidat n'appartient pas à ce groupe")?;
    let repo = Path::new(&project_path);
    if !git::is_repo(repo) {
        return Err(format!("Le projet n'est pas un dépôt git : {project_path}"));
    }
    if !git::is_clean(repo)? {
        return Err(
            "Le dépôt principal a des changements non commités : commitez-les ou mettez-les de côté avant de garder un candidat"
                .into(),
        );
    }
    let current = git::current_branch(repo)?;
    if current != winner.base_branch {
        return Err(format!(
            "Le dépôt principal est sur « {current} » mais le groupe part de « {} » : revenez sur cette branche",
            winner.base_branch
        ));
    }
    let worktree = Path::new(&winner.worktree_path);
    if !worktree.is_dir() {
        return Err(format!("Worktree introuvable : {}", winner.worktree_path));
    }
    if git::diff_stats(worktree, &winner.base_branch).is_ok_and(|d| d.files_changed == 0) {
        return Err("Aucun changement : ce candidat n'a rien à garder".into());
    }
    // Le travail du candidat est souvent non commité : on le commite sur sa branche.
    let label = winner.cli_id.as_deref().unwrap_or(&winner.name);
    git::commit_all(
        worktree,
        &format!(
            "Best-of-N : travail de {label} — {}",
            first_line(&group.task, 60)
        ),
    )?;
    if !allow_secrets {
        let found =
            crate::secretscan::scan_worktree(db, group.project_id, worktree, &winner.base_branch)?;
        if !found.is_empty() {
            return Err(format!(
                "{}Secrets détectés dans le diff, rien n'a été fusionné :\n{}",
                crate::secretscan::BLOCK_PREFIX,
                crate::secretscan::summary(&found)
            ));
        }
    }
    if let git::MergeCheck::Conflicts(files) = git::merge_check(repo, "HEAD", &winner.branch) {
        return Err(format!(
            "Conflit prévu avec la base sur : {}. Rien n'a été fusionné",
            files.join(", ")
        ));
    }
    git::merge_branch(
        repo,
        &winner.branch,
        &format!(
            "Fusion du meilleur candidat Best-of-N ({label}) : {}",
            first_line(&group.task, 72)
        ),
    )?;
    {
        let conn = db.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE bestof_groups SET picked_agent_id = ?1 WHERE id = ?2",
            params![winner.id, group_id],
        )
        .map_err(db_err)?;
    }
    let mut removed = Vec::new();
    let mut failures = Vec::new();
    for loser in members.iter().filter(|a| a.id != winner.id) {
        close(loser.id);
        match agents::remove(db, loser.id, true) {
            Ok(()) => removed.push(loser.id),
            Err(e) => failures.push(format!("{} : {e}", loser.name)),
        }
    }
    Ok(PickOutcome {
        merged_branch: winner.branch.clone(),
        base_branch: winner.base_branch.clone(),
        removed,
        failures,
    })
}

// ---------------------------------------------------------------------------
// Commandes Tauri

#[tauri::command]
pub async fn bestof_start(
    app: tauri::AppHandle,
    project_id: i64,
    task: String,
    clis: Vec<String>,
    tier: Option<String>,
    test_command: Option<String>,
) -> Result<Group, String> {
    let root = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("worktrees");
    crate::blocking(move || {
        let db = app.state::<Db>();
        let (group, members) = create_group(
            &db.0,
            &root,
            project_id,
            &task,
            &clis,
            tier.as_deref(),
            test_command.as_deref(),
        )?;
        // Même chemin de lancement que `spawn_agent` (MCP) : `terminal::launch`.
        for a in &members {
            app.state::<crate::terminal::Terminals>().mark_auto(a.id);
            if let Err(e) = crate::terminal::launch(
                &app,
                project_id,
                a.cli_id.clone(),
                Some(a.id),
                120,
                32,
                Some(&group.task),
            ) {
                for m in &members {
                    forget_agent(&app, m.id);
                    let _ = agents::remove(&db.0, m.id, true);
                }
                if let Ok(conn) = db.0.lock() {
                    let _ =
                        conn.execute("DELETE FROM bestof_groups WHERE id = ?1", params![group.id]);
                }
                return Err(format!("Démarrage de {} impossible : {e}", a.name));
            }
        }
        Ok(group)
    })
    .await
}

fn forget_agent(app: &tauri::AppHandle, id: i64) {
    app.state::<Terminals>().close_agent(id, app);
    app.state::<crate::mcp::McpState>().revoke_agent(id);
    app.state::<crate::otel::OtelState>().forget_agent(id);
}

#[tauri::command]
pub async fn bestof_list(
    app: tauri::AppHandle,
    project_id: i64,
) -> Result<Vec<GroupSummary>, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        list_groups(&conn, project_id)
    })
    .await
}

#[tauri::command]
pub async fn bestof_compare(app: tauri::AppHandle, group_id: i64) -> Result<Comparison, String> {
    let handle = app.clone();
    let mut cmp = crate::blocking(move || compare(&handle, group_id)).await?;
    // Modèle réel (direct, journaux) ou prévu : même source que les cartes.
    let models = crate::agent_models::agent_models(app, cmp.group.project_id)
        .await
        .unwrap_or_default();
    for c in &mut cmp.candidates {
        if let Some(m) = models.iter().find(|m| m.agent_id == c.agent_id) {
            c.model = m.label.clone();
            c.model_planned = m.planned;
        }
    }
    Ok(cmp)
}

#[tauri::command]
pub async fn bestof_pick(
    app: tauri::AppHandle,
    group_id: i64,
    agent_id: i64,
    allow_secrets: Option<bool>,
) -> Result<PickOutcome, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let outcome = pick_with(
            &db.0,
            group_id,
            agent_id,
            &|id| forget_agent(&app, id),
            allow_secrets.unwrap_or(false),
        )?;
        let _ = app.emit("bestof-changed", group_id);
        Ok(outcome)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::test_util::temp_repo;
    use std::path::PathBuf;

    fn setup(name: &str) -> (Mutex<Connection>, PathBuf, i64, PathBuf) {
        let repo = temp_repo(&format!("bo-{name}"));
        // Identité locale : le commit de fusion en a besoin.
        git::run(&repo, &["config", "user.name", "t"]).unwrap();
        git::run(&repo, &["config", "user.email", "t@t"]).unwrap();
        git::run(&repo, &["config", "commit.gpgsign", "false"]).unwrap();
        let c = Connection::open_in_memory().unwrap();
        projects::init(&c).unwrap();
        agents::init(&c).unwrap();
        crate::station::init(&c).unwrap();
        crate::secrets::init(&c).unwrap();
        crate::profiles::init(&c, "claude").unwrap();
        init(&c).unwrap();
        let p = projects::add(&c, &repo.to_string_lossy()).unwrap();
        let root = std::env::temp_dir().join(format!("psas-wt-bo-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        (Mutex::new(c), repo, p.id, root)
    }

    fn clis(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn branch_exists(repo: &Path, b: &str) -> bool {
        git::run(
            repo,
            &["rev-parse", "--verify", "-q", &format!("refs/heads/{b}")],
        )
        .is_ok()
    }

    #[test]
    fn candidat_sans_changement_n_est_pas_ok() {
        let none = git::DiffStats::default();
        let some = git::DiffStats {
            files_changed: 1,
            ..Default::default()
        };
        assert_eq!(refine_state(STATE_DONE, Some(&none)), STATE_NOCHANGE);
        assert_eq!(refine_state(STATE_DONE, Some(&some)), STATE_DONE);
        assert_eq!(refine_state(STATE_IDLE, Some(&none)), STATE_NOCHANGE);
        assert_eq!(refine_state(STATE_DONE, None), STATE_DONE);
        assert_eq!(refine_state(STATE_RUNNING, Some(&none)), STATE_RUNNING);
        // Jamais « meilleur » ni testé : il n'est pas terminé au sens de la comparaison.
        let cands = [
            cand(1, STATE_NOCHANGE, Some(10), None),
            cand(2, STATE_DONE, Some(50), None),
        ];
        assert_eq!(best_candidate(&cands, false), Some(2));
    }

    fn cand(id: i64, state: &str, tokens: Option<i64>, test: Option<&str>) -> Candidate {
        Candidate {
            agent_id: id,
            name: format!("c{id}"),
            cli_id: None,
            branch: String::new(),
            model: None,
            model_planned: false,
            state: state.into(),
            duration_secs: None,
            files_changed: 0,
            insertions: 0,
            deletions: 0,
            tokens,
            cost_usd: None,
            cost_partial: false,
            tests: test.map(|s| TestResult {
                status: s.into(),
                exit_code: None,
                duration_ms: 0,
                output: String::new(),
            }),
            picked: false,
        }
    }

    #[test]
    fn groupe_persistant_avec_agents_et_migration() {
        let (c, _repo, pid, root) = setup("g");
        let (g, members) = create_group(
            &c,
            &root,
            pid,
            "  Ajouter un bouton  ",
            &clis(&["claude", "codex", "grok"]),
            Some("heavy"),
            Some(" cargo test "),
        )
        .unwrap();
        assert_eq!(g.task, "Ajouter un bouton");
        assert_eq!(g.test_command.as_deref(), Some("cargo test"));
        assert_eq!(members.len(), 3);
        assert_eq!(members[1].cli_id.as_deref(), Some("codex"));
        // Les profils `dev` d'origine sont en `auto` : niveau demandé appliqué.
        {
            let conn = c.lock().unwrap();
            let reloaded = group_agents(&conn, g.id).unwrap();
            assert_eq!(reloaded.len(), 3);
            assert!(
                reloaded
                    .iter()
                    .all(|a| a.tier.as_deref() == Some("heavy") && a.profile_id.is_some())
            );
            // Relecture complète depuis la base : init est idempotent.
            init(&conn).unwrap();
            assert_eq!(get_group(&conn, g.id).unwrap(), g);
            let list = list_groups(&conn, pid).unwrap();
            assert_eq!((list.len(), list[0].candidates), (1, 3));
        }
        // Un groupe sans candidat est nettoyé une fois le délai passé.
        {
            let conn = c.lock().unwrap();
            conn.execute(
                "INSERT INTO bestof_groups (project_id, task, created_at) VALUES (?1, 'vieux', 1)",
                params![pid],
            )
            .unwrap();
            assert_eq!(list_groups(&conn, pid).unwrap().len(), 1);
        }
    }

    #[test]
    fn migration_ajoute_la_colonne_et_garde_les_agents() {
        let c = Connection::open_in_memory().unwrap();
        projects::init(&c).unwrap();
        agents::init(&c).unwrap();
        projects::add(&c, &std::env::temp_dir().to_string_lossy()).unwrap();
        c.execute(
            "INSERT INTO agents (project_id, name, branch, base_branch, worktree_path, created_at)
             VALUES (1, 'vieux', 'b', 'main', 'w', 5)",
            [],
        )
        .unwrap();
        init(&c).unwrap();
        init(&c).unwrap();
        assert!(group_agents(&c, 1).unwrap().is_empty());
        assert_eq!(agents::get(&c, 1).unwrap().name, "vieux");
    }

    #[test]
    fn refuse_au_dela_de_max_agents_et_les_entrees_invalides() {
        let (c, _repo, pid, root) = setup("max");
        crate::station::update(
            &c.lock().unwrap(),
            pid,
            &crate::station::SettingsPatch {
                max_agents: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
        let three = clis(&["claude", "codex", "grok"]);
        let err = create_group(&c, &root, pid, "x", &three, None, None).unwrap_err();
        assert!(err.contains("Limite atteinte"), "{err}");
        assert!(create_group(&c, &root, pid, " ", &three, None, None).is_err());
        assert!(create_group(&c, &root, pid, "x", &clis(&["claude"]), None, None).is_err());
        assert!(
            create_group(
                &c,
                &root,
                pid,
                "x",
                &clis(&["claude", "claude"]),
                None,
                None
            )
            .is_err()
        );
        assert!(
            create_group(
                &c,
                &root,
                pid,
                "x",
                &clis(&["claude", "codex"]),
                Some("énorme"),
                None
            )
            .is_err()
        );
        // Rien n'a été créé par les refus.
        let conn = c.lock().unwrap();
        assert!(agents::list(&conn, pid).unwrap().is_empty());
        assert!(list_groups(&conn, pid).unwrap().is_empty());
    }

    /// Trois candidats ; le gagnant a du travail non commité.
    fn trio(name: &str) -> (Mutex<Connection>, PathBuf, Group, Vec<Agent>) {
        let (c, repo, pid, root) = setup(name);
        let (g, members) = create_group(
            &c,
            &root,
            pid,
            "Ajouter b.txt",
            &clis(&["claude", "codex", "grok"]),
            None,
            None,
        )
        .unwrap();
        std::fs::write(
            Path::new(&members[1].worktree_path).join("b.txt"),
            "du travail\n",
        )
        .unwrap();
        (c, repo, g, members)
    }

    #[test]
    fn garder_refuse_un_diff_avec_secret_sauf_confirmation() {
        let (c, repo, g, members) = trio("pick-secret");
        // Fausse clé construite ici, jamais un vrai secret.
        let fake = format!("AKIA{}", "Q7ZX3MPL9TR2WB5N");
        std::fs::write(
            Path::new(&members[1].worktree_path).join("conf.txt"),
            format!("key = {fake}\n"),
        )
        .unwrap();
        let err = pick(&c, g.id, members[1].id, &|_| {}).unwrap_err();
        assert!(err.starts_with(crate::secretscan::BLOCK_PREFIX), "{err}");
        assert!(err.contains("conf.txt:1 (aws_key)"), "{err}");
        assert!(!err.contains("Q7ZX3MPL9TR2WB5N"), "{err}");
        // Rien fusionné, aucun candidat retiré.
        assert!(!repo.join("conf.txt").exists());
        assert!(
            list_groups(&c.lock().unwrap(), g.project_id).unwrap()[0]
                .group
                .picked_agent_id
                .is_none()
        );
        // Confirmation explicite : la fusion a lieu.
        let out = pick_with(&c, g.id, members[1].id, &|_| {}, true).unwrap();
        assert_eq!(out.removed.len(), 2);
        assert!(repo.join("conf.txt").exists());
    }

    #[test]
    fn garder_fusionne_le_gagnant_et_nettoie_les_perdants() {
        let (c, repo, g, members) = trio("pick");
        let closed = Mutex::new(Vec::new());
        let out = pick(&c, g.id, members[1].id, &|id| {
            closed.lock().unwrap().push(id);
        })
        .unwrap();
        assert_eq!(out.removed, vec![members[0].id, members[2].id]);
        assert!(out.failures.is_empty(), "{:?}", out.failures);
        assert_eq!(*closed.lock().unwrap(), out.removed);
        // Le travail est dans la base, avec un commit de fusion en français.
        assert_eq!(
            std::fs::read_to_string(repo.join("b.txt"))
                .unwrap()
                .replace("\r\n", "\n"),
            "du travail\n"
        );
        let msg = git::run(&repo, &["log", "-1", "--format=%s%n%P"]).unwrap();
        assert!(
            msg.starts_with("Fusion du meilleur candidat Best-of-N"),
            "{msg}"
        );
        assert_eq!(msg.lines().nth(1).unwrap().split(' ').count(), 2, "{msg}");
        // Perdants : worktree et branche supprimés ; gagnant gardé.
        for l in [&members[0], &members[2]] {
            assert!(!Path::new(&l.worktree_path).exists());
            assert!(!branch_exists(&repo, &l.branch));
            assert!(agents::get(&c.lock().unwrap(), l.id).is_err());
        }
        assert!(Path::new(&members[1].worktree_path).is_dir());
        assert!(branch_exists(&repo, &members[1].branch));
        assert_eq!(
            get_group(&c.lock().unwrap(), g.id).unwrap().picked_agent_id,
            Some(members[1].id)
        );
        // Une seule fois par groupe ; le gagnant reste supprimable normalement.
        assert!(pick(&c, g.id, members[1].id, &|_| {}).is_err());
        agents::remove(&c, members[1].id, true).unwrap();
        assert!(!branch_exists(&repo, &members[1].branch));
    }

    #[test]
    fn refuse_si_le_depot_principal_est_sale() {
        let (c, repo, g, members) = trio("sale");
        std::fs::write(repo.join("a.txt"), "modifié\n").unwrap();
        let err = pick(&c, g.id, members[1].id, &|_| panic!("rien à fermer")).unwrap_err();
        assert!(err.contains("changements non commités"), "{err}");
        // Rien n'a bougé.
        assert!(!repo.join("b.txt").exists());
        assert_eq!(group_agents(&c.lock().unwrap(), g.id).unwrap().len(), 3);
        assert_eq!(
            get_group(&c.lock().unwrap(), g.id).unwrap().picked_agent_id,
            None
        );
    }

    #[test]
    fn refuse_si_la_fusion_donne_un_conflit() {
        let (c, repo, pid, root) = setup("conflit");
        let (g, members) = create_group(
            &c,
            &root,
            pid,
            "Changer a.txt",
            &clis(&["claude", "codex"]),
            None,
            None,
        )
        .unwrap();
        std::fs::write(
            Path::new(&members[0].worktree_path).join("a.txt"),
            "version agent\n",
        )
        .unwrap();
        // La base change le même fichier après le départ des candidats.
        std::fs::write(repo.join("a.txt"), "version base\n").unwrap();
        git::run(&repo, &["commit", "-q", "-am", "base"]).unwrap();
        let err = pick(&c, g.id, members[0].id, &|_| panic!("rien à fermer")).unwrap_err();
        assert!(err.contains("Conflit prévu"), "{err}");
        assert!(err.contains("a.txt"), "{err}");
        assert_eq!(
            std::fs::read_to_string(repo.join("a.txt")).unwrap(),
            "version base\n"
        );
        assert!(git::is_clean(&repo).unwrap());
        assert_eq!(group_agents(&c.lock().unwrap(), g.id).unwrap().len(), 2);
        // Un agent hors du groupe est refusé.
        assert!(pick(&c, g.id, 9999, &|_| {}).is_err());
    }

    #[test]
    fn commit_all_ignore_les_consignes_generees() {
        let (_c, repo, _g, members) = trio("consignes");
        let wt = Path::new(&members[1].worktree_path);
        std::fs::write(
            wt.join("AGENTS.md"),
            format!("{}\nconsignes", crate::profiles::MARKER),
        )
        .unwrap();
        assert!(git::commit_all(wt, "travail").unwrap());
        let files = git::run(wt, &["show", "--name-only", "--format=", "HEAD"]).unwrap();
        assert_eq!(files.trim(), "b.txt");
        assert!(!git::commit_all(wt, "rien").unwrap());
        drop(repo);
    }

    #[test]
    fn tests_memorises_une_seule_fois() {
        let (c, _repo, g, members) = trio("tests");
        let a = &members[0];
        let ok = run_and_store(&c, g.id, a, "exit 0", Duration::from_secs(20)).unwrap();
        assert_eq!((ok.status.as_str(), ok.exit_code), (TEST_PASS, Some(0)));
        let ko = run_and_store(&c, g.id, &members[1], "exit 3", Duration::from_secs(20)).unwrap();
        assert_eq!((ko.status.as_str(), ko.exit_code), (TEST_FAIL, Some(3)));
        let conn = c.lock().unwrap();
        assert_eq!(load_test(&conn, a.id).unwrap().unwrap().status, TEST_PASS);
        assert_eq!(
            load_test(&conn, members[1].id).unwrap().unwrap().exit_code,
            Some(3)
        );
        assert!(load_test(&conn, members[2].id).unwrap().is_none());
        // Supprimer le candidat efface son résultat.
        drop(conn);
        agents::remove(&c, a.id, true).unwrap();
        assert!(load_test(&c.lock().unwrap(), a.id).unwrap().is_none());
    }

    #[test]
    fn commande_de_test_sortie_et_delai() {
        let dir = std::env::temp_dir();
        let r = run_command("echo bonjour", &dir, Duration::from_secs(20));
        assert_eq!(r.status, TEST_PASS);
        assert!(r.output.contains("bonjour"), "{}", r.output);
        let slow = if cfg!(windows) {
            "ping -n 20 127.0.0.1 >nul"
        } else {
            "sleep 20"
        };
        let t = Instant::now();
        let r = run_command(slow, &dir, Duration::from_millis(500));
        assert_eq!(r.status, TEST_TIMEOUT_STATUS);
        assert!(t.elapsed() < Duration::from_secs(10));
        assert_eq!(
            run_command(
                "exit 0",
                Path::new("/introuvable-psas"),
                Duration::from_secs(1)
            )
            .status,
            TEST_FAIL
        );
    }

    #[test]
    fn meilleur_candidat_tests_puis_tokens() {
        let pass = Some(TEST_PASS);
        let fail = Some(TEST_FAIL);
        // Sans commande de test : le moins de tokens parmi ceux qui ont fini.
        let c = [
            cand(1, STATE_DONE, Some(900), None),
            cand(2, STATE_DONE, Some(300), None),
            cand(3, STATE_FAILED, Some(10), None),
            cand(4, STATE_DONE, None, None),
        ];
        assert_eq!(best_candidate(&c, false), Some(2));
        // Avec tests : seuls les tests OK comptent, même s'ils coûtent plus.
        let c = [
            cand(1, STATE_DONE, Some(900), pass),
            cand(2, STATE_DONE, Some(300), fail),
            cand(3, STATE_DONE, Some(500), Some(TEST_TIMEOUT_STATUS)),
        ];
        assert_eq!(best_candidate(&c, true), Some(1));
        // Aucun test OK : pas de meilleur.
        let c = [cand(1, STATE_DONE, Some(1), fail)];
        assert_eq!(best_candidate(&c, true), None);
        // Un candidat qui tourne, ou des tests en cours : on attend.
        let c = [
            cand(1, STATE_DONE, Some(1), pass),
            cand(2, STATE_RUNNING, None, None),
        ];
        assert_eq!(best_candidate(&c, true), None);
        let c = [cand(1, STATE_DONE, Some(1), Some(TEST_RUNNING))];
        assert_eq!(best_candidate(&c, true), None);
        // Tokens inconnus en dernier, égalité au plus ancien.
        let c = [
            cand(7, STATE_IDLE, None, None),
            cand(5, STATE_DONE, Some(10), None),
        ];
        assert_eq!(best_candidate(&c, false), Some(5));
        let c = [
            cand(7, STATE_DONE, None, None),
            cand(6, STATE_DONE, None, None),
        ];
        assert_eq!(best_candidate(&c, false), Some(6));
    }

    #[test]
    fn etat_d_apres_la_session() {
        assert_eq!(state_of(None), (STATE_IDLE, None));
        let mut s = SessionInfo {
            session_id: 1,
            project_id: 1,
            agent_id: Some(1),
            cli_id: None,
            status: Status::Exited,
            exit_code: Some(0),
            started_at: 100,
            ended_at: Some(160),
            stopped: false,
            stop_reason: None,
            trust_pending: false,
        };
        assert_eq!(state_of(Some(&s)), (STATE_DONE, Some(60)));
        s.exit_code = Some(1);
        assert_eq!(state_of(Some(&s)).0, STATE_FAILED);
        s.exit_code = Some(0);
        s.stopped = true;
        assert_eq!(state_of(Some(&s)).0, STATE_FAILED);
        s.status = Status::Running;
        assert_eq!(state_of(Some(&s)).0, STATE_RUNNING);
    }
}
