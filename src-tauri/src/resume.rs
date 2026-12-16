//! Reprise après crash (M8.3) : état de session par agent, détection des
//! agents interrompus au démarrage, reprise native de la CLI dans leur worktree.
//!
//! États de `agents.session_state` : `running` (session en cours dans
//! l'instance `session_owner`), `exited` (session terminée), `interrupted`
//! (l'app ou la machine s'est arrêtée pendant la session). `NULL` : jamais
//! lancé. Règle `maxAgents` : seuls les agents `running` comptent.

use crate::projects::Db;
use crate::terminal::{SessionInfo, Status, Terminals};
use rusqlite::{Connection, params};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{Emitter, Manager};

pub const RUNNING: &str = "running";
pub const EXITED: &str = "exited";
pub const INTERRUPTED: &str = "interrupted";

/// Vrai pendant la fermeture de l'app : les sessions tuées à ce moment-là
/// restent `running` en base pour être signalées « interrompues » au prochain
/// démarrage (et ne font pas échouer les tâches du graphe).
static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);

pub fn begin_shutdown() {
    SHUTTING_DOWN.store(true, Ordering::SeqCst);
}

pub fn shutting_down() -> bool {
    SHUTTING_DOWN.load(Ordering::SeqCst)
}

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

// ---------------------------------------------------------------------------
// Arguments de reprise (pur)

/// Où placer les arguments de reprise par rapport aux arguments du profil.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Sous-commande : `codex resume --last <options du profil>`.
    Before,
    /// Drapeau : `<options du profil> --continue`.
    After,
}

/// Reprise native de la CLI : reprend la dernière conversation du dossier
/// courant (le worktree). `None` : pas de drapeau fiable (relance avec brief).
/// Drapeaux vérifiés avec `<cli> --help` : claude `--continue`, codex
/// `resume --last`, agy `--continue`, grok `--continue` ; autres : aucun
/// drapeau vérifiable, donc relance simple.
pub fn native_args(cli_id: Option<&str>) -> Option<(Place, Vec<&'static str>)> {
    let r = crate::adapters::get(cli_id?)?.resume.as_ref()?;
    let place = match r.position {
        crate::adapters::ResumePos::Before => Place::Before,
        crate::adapters::ResumePos::After => Place::After,
    };
    Some((place, r.args.iter().map(String::as_str).collect()))
}

/// Brief court de la relance simple (CLI sans reprise native).
pub fn fallback_prompt(task: &str) -> String {
    format!(
        "Reprends la tâche : {} ; l'état est dans la worktree.",
        task.trim()
    )
}

/// Arguments complets d'une reprise. Renvoie aussi `true` si la reprise est
/// native (sinon relance avec le brief court).
pub fn compose(
    cli_id: Option<&str>,
    base: Vec<String>,
    mcp: Vec<String>,
    task: &str,
) -> (Vec<String>, bool) {
    match native_args(cli_id) {
        Some((place, flags)) => {
            let flags = flags.into_iter().map(str::to_string);
            let mut out = Vec::new();
            match place {
                Place::Before => {
                    out.extend(flags);
                    out.extend(base);
                    out.extend(mcp);
                }
                Place::After => {
                    out.extend(base);
                    out.extend(mcp);
                    out.extend(flags);
                }
            }
            (out, true)
        }
        None => (
            crate::mcp::compose_args(cli_id, base, mcp, Some(&fallback_prompt(task))),
            false,
        ),
    }
}

// ---------------------------------------------------------------------------
// État en base

#[cfg(test)]
pub fn set_state(conn: &Connection, agent_id: i64, state: &str, owner: u32) -> Result<(), String> {
    conn.execute(
        "UPDATE agents SET session_state = ?1, session_owner = ?2 WHERE id = ?3",
        params![state, owner, agent_id],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Agents du projet dont une session est en cours (base de la limite `maxAgents`).
pub fn running_count(conn: &Connection, project_id: i64) -> Result<u32, String> {
    conn.query_row(
        "SELECT COUNT(*) FROM agents WHERE project_id = ?1 AND session_state = 'running'",
        params![project_id],
        |r| r.get(0),
    )
    .map_err(db_err)
}

/// Reporte l'état des sessions de cette instance dans la base : la dernière
/// session de chaque agent donne `running` ou `exited`.
pub fn apply_sessions(conn: &Connection, sessions: &[SessionInfo], pid: u32) -> Result<(), String> {
    let mut latest: std::collections::HashMap<i64, &SessionInfo> = Default::default();
    for s in sessions {
        if let Some(aid) = s.agent_id
            && latest.get(&aid).is_none_or(|p| p.session_id < s.session_id)
        {
            latest.insert(aid, s);
        }
    }
    for (aid, s) in latest {
        let state = if s.status == Status::Running {
            RUNNING
        } else {
            EXITED
        };
        // Code de sortie conservé en base : l'issue (fini / échec) survit à la
        // fermeture de l'onglet et au redémarrage.
        let exit = if s.status == Status::Running {
            None
        } else {
            s.exit_code.map(i64::from)
        };
        conn.execute(
            "UPDATE agents SET session_state = ?1, session_owner = ?2, session_exit = ?4
             WHERE id = ?3 AND (session_state IS NOT ?1 OR session_owner IS NOT ?2 OR session_exit IS NOT ?4)",
            params![state, pid, aid, exit],
        )
        .map_err(db_err)?;
    }
    Ok(())
}

/// Appelé à chaque changement de sessions (création, fin).
pub fn sync(app: &tauri::AppHandle) {
    if shutting_down() {
        return;
    }
    let Some(db) = app.try_state::<Db>() else {
        return;
    };
    let list = app.state::<Terminals>().list();
    if let Ok(conn) = db.0.lock() {
        let _ = apply_sessions(&conn, &list, std::process::id());
    }
}

/// Au démarrage : `running` → `interrupted` pour les agents dont l'instance
/// propriétaire n'existe plus. Une autre instance vivante qui partage la base
/// garde ses agents. Renvoie le nombre d'agents interrompus.
pub fn mark_interrupted(
    conn: &Connection,
    own_pid: u32,
    alive: &dyn Fn(u32) -> bool,
) -> Result<usize, String> {
    let mut stmt = conn
        .prepare("SELECT id, session_owner FROM agents WHERE session_state = 'running'")
        .map_err(db_err)?;
    let rows: Vec<(i64, Option<u32>)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    let mut n = 0;
    for (id, owner) in rows {
        let live = owner.is_some_and(|p| p != own_pid && alive(p));
        if !live {
            conn.execute(
                "UPDATE agents SET session_state = 'interrupted' WHERE id = ?1",
                params![id],
            )
            .map_err(db_err)?;
            n += 1;
        }
    }
    Ok(n)
}

/// Le processus `pid` existe-t-il encore ?
pub fn pid_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .creation_flags(0x0800_0000)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
}

// ---------------------------------------------------------------------------
// Reprise

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumeOutcome {
    pub agent_id: i64,
    /// Reprise native de la CLI ; sinon relance avec un brief court.
    pub native: bool,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumeReport {
    pub resumed: Vec<ResumeOutcome>,
    pub errors: Vec<String>,
}

/// Texte de la tâche d'un agent : celle du graphe, sinon son nom.
fn task_text(conn: &Connection, agent: &crate::agents::Agent) -> String {
    conn.query_row(
        "SELECT title, detail FROM task_items WHERE agent_id = ?1",
        params![agent.id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
    )
    .map(|(t, d)| {
        if d.trim().is_empty() {
            t
        } else {
            format!("{t} — {d}")
        }
    })
    .unwrap_or_else(|_| agent.name.clone())
}

/// Relance un agent interrompu dans son worktree (même chemin de lancement que
/// le lancement initial : profil, modèle, MCP, env de station).
pub fn resume_agent(app: &tauri::AppHandle, agent_id: i64) -> Result<ResumeOutcome, String> {
    let (agent, task) = {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let agent = crate::agents::get(&conn, agent_id)?;
        if agent.session_state.as_deref() != Some(INTERRUPTED) {
            return Err("Cet agent n'est pas interrompu".into());
        }
        if agent.review_state.is_some() {
            return Err("Relecture en attente ou annulée : rien à reprendre".into());
        }
        if !std::path::Path::new(&agent.worktree_path).is_dir() {
            return Err(format!("Worktree introuvable : {}", agent.worktree_path));
        }
        crate::station::check_agent_limit(&conn, agent.project_id)?;
        let task = task_text(&conn, &agent);
        (agent, task)
    };
    let native = native_args(agent.cli_id.as_deref()).is_some();
    crate::terminal::launch_resume(
        app,
        agent.project_id,
        agent.cli_id.clone(),
        agent.id,
        120,
        32,
        &task,
    )?;
    sync(app);
    // Tâche du graphe : repasse `running` pour que la chaîne auto continue.
    if let Ok(conn) = app.state::<Db>().0.lock()
        && let Ok(Some(project)) = crate::taskgraph::on_agent_resumed(&conn, agent.id)
    {
        let _ = app.emit("taskgraph-changed", project);
    }
    let _ = app.emit("sessions-changed", ());
    Ok(ResumeOutcome {
        agent_id: agent.id,
        native,
    })
}

/// Agents interrompus à reprendre : un ancien orchestrateur (pas le plus récent
/// de son projet) n'est jamais relancé.
pub(crate) const RESUMABLE_SQL: &str = "SELECT a.id FROM agents a
     WHERE a.session_state = 'interrupted' AND (?1 IS NULL OR a.project_id = ?1)
     AND NOT (
       EXISTS (SELECT 1 FROM profiles p WHERE p.id = a.profile_id AND p.role = 'orchestrator')
       AND a.id < (SELECT MAX(o.id) FROM agents o JOIN profiles q ON q.id = o.profile_id
                   WHERE q.role = 'orchestrator' AND o.project_id = a.project_id))
     ORDER BY a.id";

/// Reprend tous les agents interrompus (d'un projet, ou de tous).
pub fn resume_all(app: &tauri::AppHandle, project_id: Option<i64>) -> Result<ResumeReport, String> {
    let ids: Vec<i64> = {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn.prepare(RESUMABLE_SQL).map_err(db_err)?;
        stmt.query_map(params![project_id], |r| r.get(0))
            .map_err(db_err)?
            .collect::<Result<_, _>>()
            .map_err(db_err)?
    };
    let mut report = ResumeReport::default();
    for id in ids {
        match resume_agent(app, id) {
            Ok(o) => report.resumed.push(o),
            Err(e) => report.errors.push(format!("#{id} : {e}")),
        }
    }
    Ok(report)
}

/// Au démarrage, si le réglage est actif : reprend tout, hors du thread
/// principal.
pub fn auto_resume_on_start(app: &tauri::AppHandle) {
    let on = app
        .state::<Db>()
        .0
        .lock()
        .ok()
        .and_then(|c| crate::settings::load(&c).ok())
        .is_some_and(|s| s.auto_resume);
    if !on {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let _ = resume_all(&app, None);
    });
}

#[tauri::command]
pub async fn resume_agent_cmd(
    app: tauri::AppHandle,
    agent_id: i64,
) -> Result<ResumeOutcome, String> {
    crate::blocking(move || resume_agent(&app, agent_id)).await
}

#[tauri::command]
pub async fn resume_all_cmd(
    app: tauri::AppHandle,
    project_id: Option<i64>,
) -> Result<ResumeReport, String> {
    crate::blocking(move || resume_all(&app, project_id)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_reprise_ignore_les_anciens_orchestrateurs() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE profiles (id INTEGER PRIMARY KEY, role TEXT);
             CREATE TABLE agents (id INTEGER PRIMARY KEY, project_id INTEGER,
               profile_id INTEGER, session_state TEXT);
             INSERT INTO profiles VALUES (1,'orchestrator'),(2,'dev');
             INSERT INTO agents VALUES (1,3,1,'interrupted'),(2,3,2,'interrupted'),
               (20,3,1,'interrupted'),(21,4,1,'interrupted');",
        )
        .unwrap();
        let mut st = c.prepare(RESUMABLE_SQL).unwrap();
        let ids: Vec<i64> = st
            .query_map(params![None::<i64>], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(ids, vec![2, 20, 21]);
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn args_de_reprise_par_cli() {
        let (a, native) = compose(
            Some("claude"),
            s(&["--model", "x"]),
            s(&["--mcp-config", "m"]),
            "t",
        );
        assert!(native);
        assert_eq!(a, s(&["--model", "x", "--mcp-config", "m", "--continue"]));
        let (a, native) = compose(Some("codex"), s(&["-m", "x"]), vec![], "t");
        assert!(native);
        assert_eq!(a, s(&["resume", "--last", "-m", "x"]));
        for cli in ["agy", "grok"] {
            let (a, native) = compose(Some(cli), vec![], vec![], "t");
            assert!(native, "{cli}");
            assert_eq!(a, s(&["--continue"]));
        }
    }

    #[test]
    fn relance_simple_sans_drapeau_de_reprise() {
        let (a, native) = compose(Some("inconnu"), s(&["-m", "x"]), vec![], "écrire le README");
        assert!(!native);
        assert_eq!(a[..2], s(&["-m", "x"])[..]);
        assert!(native_args(None).is_none() && native_args(Some("inconnu")).is_none());
    }

    fn mem() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::projects::init(&c).unwrap();
        crate::agents::init(&c).unwrap();
        c.execute(
            "INSERT INTO projects (id, name, path, added_at) VALUES (1, 'p', 'p', 0)",
            [],
        )
        .ok();
        c
    }

    fn add(c: &Connection, id: i64, state: Option<&str>, owner: Option<u32>) {
        c.execute(
            "INSERT INTO agents (id, project_id, name, branch, base_branch, worktree_path, created_at, session_state, session_owner)
             VALUES (?1, 1, 'a', 'b', 'm', 'w', 0, ?2, ?3)",
            params![id, state, owner],
        )
        .unwrap();
    }

    fn state(c: &Connection, id: i64) -> Option<String> {
        c.query_row(
            "SELECT session_state FROM agents WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn running_devient_interrupted_au_demarrage() {
        let c = mem();
        add(&c, 1, Some(RUNNING), Some(111)); // instance morte
        add(&c, 2, Some(RUNNING), Some(222)); // autre instance vivante
        add(&c, 3, Some(RUNNING), None); // propriétaire inconnu
        add(&c, 4, Some(EXITED), Some(111));
        add(&c, 5, None, None);
        let n = mark_interrupted(&c, 999, &|p| p == 222).unwrap();
        assert_eq!(n, 2);
        assert_eq!(state(&c, 1).as_deref(), Some(INTERRUPTED));
        assert_eq!(state(&c, 2).as_deref(), Some(RUNNING));
        assert_eq!(state(&c, 3).as_deref(), Some(INTERRUPTED));
        assert_eq!(state(&c, 4).as_deref(), Some(EXITED));
        assert_eq!(state(&c, 5), None);
    }

    fn sess(id: u32, agent: i64, status: Status) -> SessionInfo {
        SessionInfo {
            session_id: id,
            project_id: 1,
            agent_id: Some(agent),
            cli_id: None,
            status,
            exit_code: None,
            started_at: 0,
            ended_at: None,
            stopped: false,
            stop_reason: None,
            trust_pending: false,
        }
    }

    #[test]
    fn la_derniere_session_donne_l_etat() {
        let c = mem();
        add(&c, 1, Some(INTERRUPTED), Some(1));
        add(&c, 2, None, None);
        apply_sessions(
            &c,
            &[
                sess(1, 1, Status::Exited),
                sess(2, 1, Status::Running),
                sess(3, 2, Status::Exited),
            ],
            42,
        )
        .unwrap();
        assert_eq!(state(&c, 1).as_deref(), Some(RUNNING));
        assert_eq!(state(&c, 2).as_deref(), Some(EXITED));
        assert_eq!(running_count(&c, 1).unwrap(), 1);
    }

    #[test]
    fn le_code_de_sortie_survit_a_la_fermeture_de_l_onglet() {
        let c = mem();
        add(&c, 1, Some(RUNNING), Some(1));
        let mut done = sess(1, 1, Status::Exited);
        done.exit_code = Some(3);
        apply_sessions(&c, &[done], 42).unwrap();
        // Onglet fermé : plus de session, la base garde l'issue.
        apply_sessions(&c, &[], 42).unwrap();
        let (st, code): (String, Option<i64>) = c
            .query_row(
                "SELECT session_state, session_exit FROM agents WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((st.as_str(), code), (EXITED, Some(3)));
    }

    #[test]
    fn seuls_les_agents_running_comptent() {
        let c = mem();
        crate::station::init(&c).unwrap();
        add(&c, 1, Some(RUNNING), Some(1));
        add(&c, 2, Some(EXITED), Some(1));
        add(&c, 3, Some(INTERRUPTED), None);
        add(&c, 4, None, None);
        assert_eq!(running_count(&c, 1).unwrap(), 1);
        let patch = |n| crate::station::SettingsPatch {
            max_agents: Some(n),
            ..Default::default()
        };
        crate::station::update(&c, 1, &patch(2)).unwrap();
        crate::station::check_agent_limit(&c, 1).unwrap();
        crate::station::update(&c, 1, &patch(1)).unwrap();
        let err = crate::station::check_agent_limit(&c, 1).unwrap_err();
        assert!(err.contains("Limite atteinte"), "{err}");
        // Une place se libère : la session de l'agent 1 se termine.
        set_state(&c, 1, EXITED, 1).unwrap();
        crate::station::check_agent_limit(&c, 1).unwrap();
    }
}
