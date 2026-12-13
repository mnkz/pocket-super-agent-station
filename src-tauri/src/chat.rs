//! Chat avec l'orchestrateur (M5.3). Indépendant de toute CLI : les réponses
//! arrivent par les outils MCP `post_message` et `ask_user`, jamais par
//! l'analyse de la sortie du terminal. Les événements d'agents (lancé, fini,
//! en échec) s'ajoutent automatiquement sous forme de messages `event`.

use crate::agents;
use crate::profiles::{self, Role};
use crate::projects::Db;
use crate::terminal::{Status, Terminals};
use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::{Value, json};
use tauri::{Emitter, Manager};

const MAX_TEXT: usize = 20_000;
/// Messages renvoyés au plus par `list_chat` (les plus récents).
const LIST_LIMIT: i64 = 500;

pub const ROLE_USER: &str = "user";
pub const ROLE_ORCHESTRATOR: &str = "orchestrator";
pub const ROLE_EVENT: &str = "event";

/// Sous-type du message : "" (normal), "ask" (question à l'utilisateur),
/// "started", "done", "failed" (événements d'agent).
pub const KIND_ASK: &str = "ask";
pub const KIND_STARTED: &str = "started";
pub const KIND_DONE: &str = "done";
pub const KIND_FAILED: &str = "failed";
pub const KIND_STOPPED: &str = "stopped";
/// Agent arrêté par un budget dur (M6.2).
pub const KIND_BUDGET: &str = "budget";
/// Leçon proposée par un agent (M6.4).
pub const KIND_LESSON: &str = "lesson";
/// Retours de revue envoyés à un agent, ou remarques d'un relecteur reçues.
pub const KIND_REVIEW: &str = "review";
/// Écran de confiance de la CLI accepté (automatiquement ou par l'utilisateur).
pub const KIND_TRUST: &str = "trust";

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: i64,
    pub project_id: i64,
    pub role: String,
    pub text: String,
    pub agent_id: Option<i64>,
    /// Millisecondes depuis l'epoch.
    pub created_at: i64,
    pub kind: String,
    /// Détails d'un événement (nom, profil, code, diff), formatés côté interface.
    pub meta: Option<Value>,
}

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

/// À appeler après `projects::init` (clé étrangère vers `projects`).
pub fn init(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS chat_messages (
            id INTEGER PRIMARY KEY,
            project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            role TEXT NOT NULL,
            text TEXT NOT NULL,
            agent_id INTEGER,
            created_at INTEGER NOT NULL,
            kind TEXT NOT NULL DEFAULT '',
            meta TEXT
        )",
        [],
    )
    .map_err(db_err)?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS chat_messages_project ON chat_messages(project_id, id)",
        [],
    )
    .map_err(db_err)?;
    Ok(())
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<ChatMessage> {
    let meta: Option<String> = r.get(7)?;
    Ok(ChatMessage {
        id: r.get(0)?,
        project_id: r.get(1)?,
        role: r.get(2)?,
        text: r.get(3)?,
        agent_id: r.get(4)?,
        created_at: r.get(5)?,
        kind: r.get(6)?,
        meta: meta.and_then(|m| serde_json::from_str(&m).ok()),
    })
}

const COLS: &str = "id, project_id, role, text, agent_id, created_at, kind, meta";

pub fn add(
    conn: &Connection,
    project_id: i64,
    role: &str,
    text: &str,
    agent_id: Option<i64>,
    kind: &str,
    meta: Option<&Value>,
) -> Result<ChatMessage, String> {
    if !matches!(role, ROLE_USER | ROLE_ORCHESTRATOR | ROLE_EVENT) {
        return Err(format!("Rôle de message inconnu : {role}"));
    }
    let now = crate::usage::ingest::now_ms();
    conn.execute(
        "INSERT INTO chat_messages (project_id, role, text, agent_id, created_at, kind, meta)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            project_id,
            role,
            text,
            agent_id,
            now,
            kind,
            meta.map(Value::to_string)
        ],
    )
    .map_err(db_err)?;
    Ok(ChatMessage {
        id: conn.last_insert_rowid(),
        project_id,
        role: role.to_string(),
        text: text.to_string(),
        agent_id,
        created_at: now,
        kind: kind.to_string(),
        meta: meta.cloned(),
    })
}

/// Un message par son identifiant.
pub fn get(conn: &Connection, id: i64) -> Result<ChatMessage, String> {
    conn.query_row(
        &format!("SELECT {COLS} FROM chat_messages WHERE id = ?1"),
        params![id],
        row,
    )
    .map_err(|_| "Message introuvable".to_string())
}

/// Options d'un message `ask` (outil `ask_user`, paramètre `options`).
pub fn ask_options(msg: &ChatMessage) -> Vec<String> {
    msg.meta
        .as_ref()
        .and_then(|m| m.get("options"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Les `LIST_LIMIT` derniers messages du projet, du plus ancien au plus récent.
pub fn list(conn: &Connection, project_id: i64) -> Result<Vec<ChatMessage>, String> {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {COLS} FROM (SELECT {COLS} FROM chat_messages WHERE project_id = ?1
             ORDER BY id DESC LIMIT ?2) ORDER BY id"
        ))
        .map_err(db_err)?;
    let rows = stmt
        .query_map(params![project_id, LIST_LIMIT], row)
        .map_err(db_err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(db_err)
}

pub fn clear(conn: &Connection, project_id: i64) -> Result<(), String> {
    conn.execute(
        "DELETE FROM chat_messages WHERE project_id = ?1",
        params![project_id],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Texte d'un message de l'utilisateur ou de l'orchestrateur : non vide, borné.
pub fn clean_text(text: &str) -> Result<String, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("Le message est vide".into());
    }
    if t.chars().count() > MAX_TEXT {
        return Err(format!("Message trop long (max {MAX_TEXT} caractères)"));
    }
    Ok(t.to_string())
}

// ---------- Orchestrateur du projet ----------

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorStatus {
    pub agent_id: Option<i64>,
    pub session_id: Option<u32>,
    /// "none", "running" ou "waiting" (silencieux : attend sans doute une réponse).
    pub state: &'static str,
}

/// Orchestrateur en cours du projet : l'agent de rôle orchestrateur le plus
/// récent dont le terminal tourne.
pub fn orchestrator_status(
    conn: &Connection,
    terminals: &Terminals,
    project_id: i64,
    now_ms: i64,
    waiting_ms: i64,
) -> Result<OrchestratorStatus, String> {
    let profs = profiles::list(conn)?;
    let is_orch = |pid: Option<i64>| {
        pid.and_then(|id| profs.iter().find(|p| p.id == id))
            .is_some_and(|p| p.role == Role::Orchestrator)
    };
    let mut list = agents::list(conn, project_id)?;
    list.reverse();
    for a in list.iter().filter(|a| is_orch(a.profile_id)) {
        let Some(s) = terminals
            .session_for_agent(a.id)
            .filter(|s| s.status == Status::Running)
        else {
            continue;
        };
        let waiting = terminals
            .idle_ms(s.session_id, now_ms)
            .is_some_and(|i| i >= waiting_ms);
        return Ok(OrchestratorStatus {
            agent_id: Some(a.id),
            session_id: Some(s.session_id),
            state: if waiting { "waiting" } else { "running" },
        });
    }
    Ok(OrchestratorStatus {
        agent_id: None,
        session_id: None,
        state: "none",
    })
}

pub fn waiting_ms(conn: &Connection) -> i64 {
    crate::settings::load(conn).map_or(30_000, |s| {
        i64::from(s.notifications.waiting_seconds.max(1)) * 1000
    })
}

fn notify(app: &tauri::AppHandle, project_id: i64) {
    let _ = app.emit("chat-changed", project_id);
}

/// Événement automatique : un agent lancé par l'orchestrateur.
pub fn agent_started_meta(name: &str, profile: &str) -> Value {
    json!({"name": name, "profile": profile})
}

/// Événement automatique : fin d'un agent, avec la stat de diff si connue.
pub fn agent_ended_meta(
    name: &str,
    code: Option<u32>,
    diff: Option<&crate::git::DiffStats>,
) -> Value {
    json!({
        "name": name,
        "code": code,
        "diff": diff.map(|d| json!({
            "filesChanged": d.files_changed, "insertions": d.insertions, "deletions": d.deletions
        })),
    })
}

/// Sous-type d'un événement de fin : un arrêt volontaire n'est pas un échec.
pub fn end_kind(code: Option<u32>, stopped: bool) -> &'static str {
    if stopped {
        KIND_STOPPED
    } else if code == Some(0) {
        KIND_DONE
    } else {
        KIND_FAILED
    }
}

/// Une session d'agent vient de se terminer : si l'agent a été lancé par un
/// orchestrateur, un événement est ajouté au chat. La stat de diff passe par
/// git, donc le travail se fait hors du thread appelant.
pub fn on_agent_ended(app: &tauri::AppHandle, agent_id: i64, code: Option<u32>, stopped: bool) {
    let app = app.clone();
    std::thread::spawn(move || {
        let db = app.state::<Db>();
        let agent = match db.0.lock() {
            Ok(c) => agents::get(&c, agent_id),
            Err(_) => return,
        };
        // Seuls les agents créés par un orchestrateur sont suivis dans le chat.
        let Ok(agent) = agent else { return };
        if agent.parent_agent_id.is_none() {
            return;
        }
        let diff = crate::git::diff_stats(
            std::path::Path::new(&agent.worktree_path),
            &agent.base_branch,
        )
        .ok();
        let meta = agent_ended_meta(&agent.name, code, diff.as_ref());
        let kind = end_kind(code, stopped);
        let added = match db.0.lock() {
            Ok(c) => add(
                &c,
                agent.project_id,
                ROLE_EVENT,
                &agent.name,
                Some(agent.id),
                kind,
                Some(&meta),
            ),
            Err(_) => return,
        };
        if added.is_ok() {
            notify(&app, agent.project_id);
        }
    });
}

// ---------- Commandes ----------

#[tauri::command]
pub async fn list_chat(app: tauri::AppHandle, project_id: i64) -> Result<Vec<ChatMessage>, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        list(&conn, project_id)
    })
    .await
}

#[tauri::command]
pub async fn clear_chat(app: tauri::AppHandle, project_id: i64) -> Result<(), String> {
    crate::blocking(move || {
        {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            clear(&conn, project_id)?;
        }
        notify(&app, project_id);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn chat_status(
    app: tauri::AppHandle,
    project_id: i64,
) -> Result<OrchestratorStatus, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        orchestrator_status(
            &conn,
            &app.state::<Terminals>(),
            project_id,
            crate::usage::ingest::now_ms(),
            waiting_ms(&conn),
        )
    })
    .await
}

/// Crée l'orchestrateur du projet avec `text` comme tâche initiale.
pub(crate) fn start_orchestrator(
    app: &tauri::AppHandle,
    project_id: i64,
    text: &str,
) -> Result<(), String> {
    let root = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("worktrees");
    let db = app.state::<Db>();
    let profile = {
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        profiles::list(&conn)?
            .into_iter()
            .find(|p| p.role == Role::Orchestrator)
            .ok_or("Aucun profil orchestrateur")?
    };
    let agent = agents::create(
        &db.0,
        &root,
        project_id,
        &profile.name,
        Some(&profile.cli_id),
        Some(profile.id),
    )?;
    if let Err(e) = crate::terminal::launch(
        app,
        project_id,
        agent.cli_id.clone(),
        Some(agent.id),
        120,
        32,
        Some(text),
    ) {
        let _ = agents::remove(&db.0, agent.id, true);
        return Err(format!("Démarrage de l'orchestrateur impossible : {e}"));
    }
    Ok(())
}

/// Livre un message de l'utilisateur. `to_agent` : un agent précis (réponse à
/// sa demande `ask_user`, depuis l'app ou une notification) ; sinon
/// l'orchestrateur du projet, créé s'il n'y en a pas en cours (le message est
/// sa tâche initiale). Le texte est écrit dans le terminal suivi de Entrée.
/// Chemin unique : l'interface et les boutons de notification passent ici.
/// Erreur renvoyée quand aucun orchestrateur ne tourne et que le lancement n'a
/// pas été accepté : l'interface demande confirmation puis renvoie le message.
pub const NEEDS_ORCHESTRATOR: &str = "needs-orchestrator";

pub fn deliver(
    app: &tauri::AppHandle,
    project_id: i64,
    to_agent: Option<i64>,
    text: &str,
    start_orchestrator_ok: bool,
) -> Result<ChatMessage, String> {
    let text = clean_text(text)?;
    // Mode « Spec d'abord » : consigne ajoutée à la demande envoyée à
    // l'orchestrateur ; le chat garde le texte de l'utilisateur.
    let sent = match to_agent {
        None => {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            match crate::spec::request_note(&conn, project_id, &text) {
                Some(note) => format!("{} {note}", text.replace(['\r', '\n'], " ")),
                None => text.clone(),
            }
        }
        Some(_) => text.clone(),
    };
    let terminals = app.state::<Terminals>();
    let session = match to_agent {
        Some(aid) => Some(
            terminals
                .session_for_agent(aid)
                .filter(|s| s.status == Status::Running)
                .map(|s| s.session_id)
                .ok_or("L'agent ne tourne plus : réponse non envoyée")?,
        ),
        None => {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            orchestrator_status(
                &conn,
                &terminals,
                project_id,
                crate::usage::ingest::now_ms(),
                waiting_ms(&conn),
            )?
            .session_id
        }
    };
    match session {
        Some(sid) => terminals.submit_line(sid, &sent)?,
        None if !start_orchestrator_ok => return Err(NEEDS_ORCHESTRATOR.into()),
        None => start_orchestrator(app, project_id, &sent)?,
    }
    let msg = {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        add(&conn, project_id, ROLE_USER, &text, None, "", None)?
    };
    notify(app, project_id);
    Ok(msg)
}

/// Envoie un message à l'orchestrateur (voir `deliver`).
#[tauri::command]
pub async fn send_chat(
    app: tauri::AppHandle,
    project_id: i64,
    text: String,
    start_orchestrator: Option<bool>,
) -> Result<ChatMessage, String> {
    let ok = start_orchestrator.unwrap_or(false);
    crate::blocking(move || deliver(&app, project_id, None, &text, ok)).await
}

/// Répond à la demande (`ask_user`) d'un agent : même chemin que le chat.
#[tauri::command]
pub async fn answer_ask(
    app: tauri::AppHandle,
    project_id: i64,
    agent_id: i64,
    text: String,
) -> Result<ChatMessage, String> {
    crate::blocking(move || deliver(&app, project_id, Some(agent_id), &text, false)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects;

    fn db(tag: &str) -> (Connection, i64, i64) {
        let c = Connection::open_in_memory().unwrap();
        projects::init(&c).unwrap();
        c.pragma_update(None, "foreign_keys", true).unwrap();
        init(&c).unwrap();
        let r1 = crate::git::test_util::temp_repo(&format!("chat-{tag}-a"));
        let r2 = crate::git::test_util::temp_repo(&format!("chat-{tag}-b"));
        let a = projects::add(&c, &r1.to_string_lossy()).unwrap().id;
        let b = projects::add(&c, &r2.to_string_lossy()).unwrap().id;
        (c, a, b)
    }

    #[test]
    fn persistance_ordre_et_isolation_par_projet() {
        let (c, a, b) = db("persist");
        add(&c, a, ROLE_USER, "salut", None, "", None).unwrap();
        let meta = agent_started_meta("dev-1", "Dev");
        add(
            &c,
            a,
            ROLE_EVENT,
            "dev-1",
            Some(7),
            KIND_STARTED,
            Some(&meta),
        )
        .unwrap();
        add(&c, a, ROLE_ORCHESTRATOR, "ok", Some(3), KIND_ASK, None).unwrap();
        add(&c, b, ROLE_USER, "autre projet", None, "", None).unwrap();
        let la = list(&c, a).unwrap();
        assert_eq!(
            la.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
            ["salut", "dev-1", "ok"]
        );
        assert_eq!(la[1].role, ROLE_EVENT);
        assert_eq!(la[1].agent_id, Some(7));
        assert_eq!(la[1].meta.as_ref().unwrap()["profile"], "Dev");
        assert_eq!(la[2].kind, KIND_ASK);
        assert!(la[0].meta.is_none());
        assert_eq!(list(&c, b).unwrap().len(), 1);
        assert!(add(&c, a, "robot", "x", None, "", None).is_err());
        // Effacer un projet laisse l'autre intact.
        clear(&c, a).unwrap();
        assert!(list(&c, a).unwrap().is_empty());
        assert_eq!(list(&c, b).unwrap().len(), 1);
    }

    #[test]
    fn supprimer_le_projet_efface_son_chat() {
        let (c, a, _) = db("cascade");
        add(&c, a, ROLE_USER, "x", None, "", None).unwrap();
        c.execute("DELETE FROM projects WHERE id = ?1", [a])
            .unwrap();
        assert!(list(&c, a).unwrap().is_empty());
    }

    #[test]
    fn texte_nettoye_et_borne() {
        assert_eq!(clean_text("  salut \n").unwrap(), "salut");
        assert!(clean_text("   ").is_err());
        assert!(clean_text(&"x".repeat(MAX_TEXT + 1)).is_err());
    }

    #[test]
    fn arret_volontaire_distinct_de_l_echec() {
        assert_eq!(end_kind(Some(1), true), KIND_STOPPED);
        assert_eq!(end_kind(Some(1), false), KIND_FAILED);
        assert_eq!(end_kind(Some(0), false), KIND_DONE);
        assert_eq!(end_kind(None, false), KIND_FAILED);
    }

    #[test]
    fn meta_de_fin_avec_diff() {
        let d = crate::git::DiffStats {
            files_changed: 2,
            insertions: 10,
            deletions: 3,
        };
        let m = agent_ended_meta("dev", Some(1), Some(&d));
        assert_eq!(m["code"], 1);
        assert_eq!(m["diff"]["insertions"], 10);
        assert!(agent_ended_meta("dev", None, None)["diff"].is_null());
    }

    #[test]
    fn aucun_orchestrateur_sans_session() {
        let (c, a, _) = db("status");
        crate::agents::init(&c).unwrap();
        crate::station::init(&c).unwrap();
        profiles::init(&c, "claude").unwrap();
        let t = Terminals::default();
        let s = orchestrator_status(&c, &t, a, 0, 30_000).unwrap();
        assert_eq!((s.agent_id, s.session_id, s.state), (None, None, "none"));
    }
}
