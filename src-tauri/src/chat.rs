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
use std::collections::HashMap;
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
/// Question fermée tranchée d'avance par une règle « toujours » du projet.
pub const KIND_AUTO: &str = "auto";
/// Séparateur « Nouvelle demande » : l'orchestrateur repart de zéro.
pub const KIND_SEPARATOR: &str = "separator";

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
    let merged = with_author(conn, role, agent_id, meta);
    let meta = merged.as_ref();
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

/// Nom et rôle de l'agent qui parle. Sans profil, un agent sans parent est
/// l'orchestrateur et un agent enfant un développeur.
fn author_of(conn: &Connection, agent_id: i64) -> Option<(String, Role)> {
    let a = agents::get(conn, agent_id).ok()?;
    let role = a
        .profile_id
        .and_then(|p| profiles::get(conn, p).ok().flatten())
        .map(|p| p.role)
        .unwrap_or(if a.parent_agent_id.is_none() {
            Role::Orchestrator
        } else {
            Role::Dev
        });
    Some((a.name, role))
}

/// Les messages posés par un agent qui n'est pas l'orchestrateur gardent leur
/// rôle `orchestrator` en base (compatibilité) mais portent `from` et
/// `fromRole` : le chat affiche le vrai nom de l'agent.
fn with_author(
    conn: &Connection,
    role: &str,
    agent_id: Option<i64>,
    meta: Option<&Value>,
) -> Option<Value> {
    let already = meta.is_some_and(|m| m.get("from").is_some());
    let author = match agent_id {
        Some(id) if role == ROLE_ORCHESTRATOR && !already => author_of(conn, id),
        _ => None,
    };
    match author {
        Some((name, r)) if r != Role::Orchestrator => {
            let mut m = meta.cloned().unwrap_or_else(|| json!({}));
            if let Some(o) = m.as_object_mut() {
                o.insert("from".into(), json!(name));
                o.insert("fromRole".into(), json!(r.as_str()));
            }
            Some(m)
        }
        _ => meta.cloned(),
    }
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
    let mut msgs = rows.collect::<Result<Vec<_>, _>>().map_err(db_err)?;
    // Anciens messages d'un agent enfant : l'auteur est retrouvé à l'affichage.
    for m in &mut msgs {
        if m.role == ROLE_ORCHESTRATOR {
            m.meta = with_author(conn, &m.role, m.agent_id, m.meta.as_ref());
        }
    }
    Ok(msgs)
}

// ---------- Fils par orchestrateur ----------

/// Orchestrateur d'un projet vu par le filtrage : vie de sa session en ms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Orch {
    pub id: i64,
    pub started_at: i64,
    /// `None` : session en cours (ou inconnue).
    pub ended_at: Option<i64>,
}

/// Orchestrateur racine d'un agent (lui-même ou son ancêtre), `None` si la
/// chaîne de parents ne mène à aucun orchestrateur connu.
fn root_orch(agent_id: i64, orchs: &[Orch], parents: &HashMap<i64, Option<i64>>) -> Option<i64> {
    let mut cur = agent_id;
    for _ in 0..32 {
        if orchs.iter().any(|o| o.id == cur) {
            return Some(cur);
        }
        cur = (*parents.get(&cur)?)?;
    }
    None
}

/// Fil auquel appartient un message : celui de son agent, sinon (ancien message
/// sans agent) l'orchestrateur actif à sa date, à défaut le plus récent.
fn thread_of(m: &ChatMessage, orchs: &[Orch], parents: &HashMap<i64, Option<i64>>) -> Option<i64> {
    if let Some(r) = m.agent_id.and_then(|a| root_orch(a, orchs, parents)) {
        return Some(r);
    }
    orchs
        .iter()
        .filter(|o| o.started_at <= m.created_at && o.ended_at.is_none_or(|e| m.created_at <= e))
        .max_by_key(|o| (o.started_at, o.id))
        .or_else(|| orchs.iter().max_by_key(|o| (o.started_at, o.id)))
        .map(|o| o.id)
}

/// Messages du fil de l'orchestrateur `orch_id`, ordre conservé.
pub fn filter_thread(
    msgs: Vec<ChatMessage>,
    orchs: &[Orch],
    parents: &HashMap<i64, Option<i64>>,
    orch_id: i64,
) -> Vec<ChatMessage> {
    msgs.into_iter()
        .filter(|m| thread_of(m, orchs, parents) == Some(orch_id))
        .collect()
}

/// Orchestrateur affiché : celui de l'agent demandé, sinon celui en cours,
/// sinon le plus récent.
pub fn pick_orch(
    focus: Option<i64>,
    running: Option<i64>,
    orchs: &[Orch],
    parents: &HashMap<i64, Option<i64>>,
) -> Option<i64> {
    focus
        .and_then(|a| root_orch(a, orchs, parents))
        .or(running.filter(|r| orchs.iter().any(|o| o.id == *r)))
        .or_else(|| {
            orchs
                .iter()
                .max_by_key(|o| (o.started_at, o.id))
                .map(|o| o.id)
        })
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ThreadOrch {
    pub id: i64,
    pub name: String,
    /// "running", "waiting" ou "ended".
    pub state: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatThread {
    pub orchestrator: Option<ThreadOrch>,
    pub messages: Vec<ChatMessage>,
}

/// Orchestrateurs du projet, parents de tous ses agents, et les agents.
type OrchInfo = (Vec<Orch>, HashMap<i64, Option<i64>>, Vec<agents::Agent>);

fn project_orchs(
    conn: &Connection,
    terminals: &Terminals,
    project_id: i64,
) -> Result<OrchInfo, String> {
    let profs = profiles::list(conn)?;
    let all = agents::list(conn, project_id)?;
    let parents = all.iter().map(|a| (a.id, a.parent_agent_id)).collect();
    let orchs = all
        .iter()
        .filter(|a| {
            a.profile_id
                .and_then(|id| profs.iter().find(|p| p.id == id))
                .is_some_and(|p| p.role == Role::Orchestrator)
        })
        .map(|a| {
            let s = terminals.session_for_agent(a.id);
            Orch {
                id: a.id,
                started_at: s
                    .as_ref()
                    .map_or(a.created_at * 1000, |s| s.started_at as i64 * 1000),
                ended_at: s.and_then(|s| s.ended_at).map(|t| t as i64 * 1000),
            }
        })
        .collect();
    Ok((orchs, parents, all))
}

/// Fil de chat d'un projet pour l'orchestrateur lié à `focus` (un agent du
/// graphe ou un terminal), à défaut l'orchestrateur en cours ou le plus récent.
pub fn thread(
    conn: &Connection,
    terminals: &Terminals,
    project_id: i64,
    focus: Option<i64>,
) -> Result<ChatThread, String> {
    let (orchs, parents, all) = project_orchs(conn, terminals, project_id)?;
    let status = orchestrator_status(
        conn,
        terminals,
        project_id,
        crate::usage::ingest::now_ms(),
        waiting_ms(conn),
    )?;
    let Some(id) = pick_orch(focus, status.agent_id, &orchs, &parents) else {
        // Aucun orchestrateur : les messages restent visibles.
        return Ok(ChatThread {
            orchestrator: None,
            messages: list(conn, project_id)?,
        });
    };
    let name = all
        .iter()
        .find(|a| a.id == id)
        .map(|a| a.name.clone())
        .unwrap_or_default();
    let state = if status.agent_id == Some(id) {
        status.state
    } else {
        "ended"
    };
    Ok(ChatThread {
        orchestrator: Some(ThreadOrch { id, name, state }),
        messages: filter_thread(list(conn, project_id)?, &orchs, &parents, id),
    })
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
    /// Agents du projet (hors orchestrateur) dont la session est ouverte.
    pub workers_running: usize,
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
    let workers_running = list
        .iter()
        .filter(|a| !is_orch(a.profile_id))
        .filter(|a| {
            terminals
                .session_for_agent(a.id)
                .is_some_and(|s| s.status == Status::Running)
        })
        .count();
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
            workers_running,
        });
    }
    Ok(OrchestratorStatus {
        agent_id: None,
        session_id: None,
        state: "none",
        workers_running,
    })
}

pub fn waiting_ms(conn: &Connection) -> i64 {
    crate::settings::load(conn).map_or(30_000, |s| {
        i64::from(s.notifications.waiting_seconds.max(1)) * 1000
    })
}

pub(crate) fn notify(app: &tauri::AppHandle, project_id: i64) {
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
        let kind = end_kind(code, stopped);
        // L'orchestrateur est prévenu dans sa session, sans attendre la stat de diff.
        let review = db.0.lock().ok().and_then(|c| review_info(&c, &agent));
        // Pendant une recette, l'orchestrateur dort : le bilan arrive à la fin.
        let in_recipe =
            db.0.lock()
                .is_ok_and(|c| crate::recipes::is_recipe_agent(&c, agent.id));
        if !in_recipe {
            notify_parent(&app.state::<Terminals>(), &agent, kind, code, review);
        }
        let diff = crate::git::diff_stats(
            std::path::Path::new(&agent.worktree_path),
            agent.diff_base(),
        )
        .ok();
        let meta = agent_ended_meta(&agent.name, code, diff.as_ref());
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
        // Ménage des agents terminés, propres et fusionnés (un agent qui a du travail
        // non commité n'est jamais touché).
        let _ = crate::cleanup::run(&app, agent.project_id);
    });
}

/// « 30 min », « 2 h 05 min », « 40 s ».
pub fn fmt_duration(secs: u64) -> String {
    if secs < 60 {
        format!("{secs} s")
    } else if secs < 3600 {
        format!("{} min", secs / 60)
    } else {
        format!("{} h {:02} min", secs / 3600, secs % 3600 / 60)
    }
}

/// Message court écrit dans la session de l'orchestrateur quand un de ses
/// agents finit : nom, issue, durée réelle, et où lire le résultat.
///
/// `review` : pour un relecteur, (agent relu, remarques non envoyées) ; le
/// message nomme alors `read_review` / `send_review`.
pub fn end_notice(
    name: &str,
    agent_id: i64,
    kind: &str,
    code: Option<u32>,
    secs: u64,
    review: Option<(i64, usize)>,
) -> String {
    let status = match (kind, code) {
        (KIND_DONE, _) => "terminé".to_string(),
        (KIND_STOPPED, _) => "arrêté".to_string(),
        (_, Some(c)) => format!("en échec (code {c})"),
        _ => "en échec".to_string(),
    };
    let tail = match review {
        Some((author, n)) if n > 0 => format!(
            " Il y a {n} remarque(s) sur l'agent {author} : lis-les avec read_review(agentId={author}), puis envoie-les à son auteur avec send_review(agentId={author}) (pas de nouveau dev)."
        ),
        Some((author, _)) => format!(" Aucune remarque sur l'agent {author} : prêt à fusionner."),
        None => format!(" Lis read_result(agentId={agent_id})."),
    };
    format!(
        "[station] L'agent « {name} » (agentId {agent_id}) est {status} après {}.{tail}",
        fmt_duration(secs)
    )
}

/// Pour un relecteur : (agent relu, nombre de remarques non envoyées).
pub fn review_info(conn: &Connection, agent: &agents::Agent) -> Option<(i64, usize)> {
    let author = agent.review_of?;
    let n = crate::diff_comments::list(conn, author)
        .map(|l| {
            l.iter()
                .filter(|c| c.status == crate::diff_comments::STATUS_OPEN)
                .count()
        })
        .unwrap_or(0);
    Some((author, n))
}

/// Annonce la fin de `agent` à son orchestrateur, dans sa session, une seule
/// fois par session. Faux si l'agent n'a pas de parent ou si celui-ci ne
/// tourne plus.
pub fn notify_parent(
    terminals: &Terminals,
    agent: &agents::Agent,
    kind: &str,
    code: Option<u32>,
    review: Option<(i64, usize)>,
) -> bool {
    let Some(parent) = agent.parent_agent_id else {
        return false;
    };
    let Some(child) = terminals.session_for_agent(agent.id) else {
        return false;
    };
    if !terminals.first_announce(child.session_id) {
        return false;
    }
    let Some(target) = terminals
        .session_for_agent(parent)
        .filter(|s| s.status == Status::Running)
    else {
        return false;
    };
    let now_s = crate::usage::ingest::now_ms().max(0) as u64 / 1000;
    let secs = child
        .ended_at
        .unwrap_or(now_s)
        .saturating_sub(child.started_at);
    let text = end_notice(&agent.name, agent.id, kind, code, secs, review);
    terminals.submit_line(target.session_id, &text).is_ok()
}

/// Extensions qu'un bouton « Ouvrir » peut lancer : des documents et médias,
/// jamais un programme ou un script.
const OPEN_EXTS: [&str; 16] = [
    "html", "htm", "svg", "png", "jpg", "jpeg", "gif", "webp", "pdf", "md", "txt", "csv", "json",
    "mp4", "webm", "mp3",
];

fn plain_path(p: &std::path::Path) -> std::path::PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => std::path::PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

/// Fichier permis : il existe, c'est un document ouvrable, et il est dans le
/// dossier du projet ou dans le worktree d'un de ses agents.
fn check_open(
    conn: &Connection,
    project_id: i64,
    path: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    let canon = path
        .canonicalize()
        .map_err(|_| "Fichier introuvable".to_string())?;
    if !canon.is_file() {
        return Err("Ce n'est pas un fichier".into());
    }
    let ext_ok = canon
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| OPEN_EXTS.contains(&e.to_ascii_lowercase().as_str()));
    if !ext_ok {
        return Err("Type de fichier non ouvrable depuis le chat".into());
    }
    let mut roots: Vec<String> = crate::projects::list(conn)?
        .into_iter()
        .filter(|p| p.id == project_id)
        .map(|p| p.path)
        .collect();
    roots.extend(
        agents::list(conn, project_id)?
            .into_iter()
            .map(|a| a.worktree_path),
    );
    let inside = roots
        .iter()
        .filter_map(|r| std::path::Path::new(r).canonicalize().ok())
        .any(|r| canon.starts_with(r));
    if !inside {
        return Err("Fichier hors du projet et de ses worktrees".into());
    }
    Ok(plain_path(&canon))
}

/// Champ `open` de `post_message` : chemin absolu, ou relatif au worktree de
/// l'agent qui parle. Renvoie le chemin validé, à stocker.
pub fn resolve_open(
    conn: &Connection,
    project_id: i64,
    agent_id: i64,
    raw: &str,
) -> Result<String, String> {
    let p = std::path::PathBuf::from(raw.trim());
    let full = if p.is_absolute() {
        p
    } else {
        let base = agents::get(conn, agent_id)
            .map(|a| a.worktree_path)
            .map_err(|_| "Agent introuvable".to_string())?;
        std::path::Path::new(&base).join(p)
    };
    check_open(conn, project_id, &full).map(|c| c.to_string_lossy().into_owned())
}

/// Clé d'une décision récurrente (`git.push`) : courte, minuscules, chiffres, `.`, `_`, `-`.
pub fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 40
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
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

/// Fil de l'orchestrateur lié à `focus_agent_id` (voir `thread`).
#[tauri::command]
pub async fn chat_thread(
    app: tauri::AppHandle,
    project_id: i64,
    focus_agent_id: Option<i64>,
) -> Result<ChatThread, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        thread(&conn, &app.state::<Terminals>(), project_id, focus_agent_id)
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
) -> Result<i64, String> {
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
    Ok(agent.id)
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
    deliver_with(app, project_id, to_agent, text, start_orchestrator_ok, &[])
}

/// Comme `deliver`, avec des images jointes déjà enregistrées : leurs chemins
/// suivent le texte dans le message envoyé à la session.
pub fn deliver_with(
    app: &tauri::AppHandle,
    project_id: i64,
    to_agent: Option<i64>,
    text: &str,
    start_orchestrator_ok: bool,
    images: &[std::path::PathBuf],
) -> Result<ChatMessage, String> {
    deliver_to(
        app,
        project_id,
        to_agent,
        None,
        text,
        start_orchestrator_ok,
        images,
    )
}

/// Comme `deliver_with`; `orch` : orchestrateur affiché dans le chat, visé en
/// priorité s'il tourne (sinon l'orchestrateur en cours, ou un nouveau).
/// Le message est enregistré avec l'agent qui le reçoit.
pub fn deliver_to(
    app: &tauri::AppHandle,
    project_id: i64,
    to_agent: Option<i64>,
    orch: Option<i64>,
    text: &str,
    start_orchestrator_ok: bool,
    images: &[std::path::PathBuf],
) -> Result<ChatMessage, String> {
    // Des images sans texte sont permises.
    let text = if images.is_empty() || !text.trim().is_empty() {
        clean_text(text)?
    } else {
        String::new()
    };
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
    let sent = crate::attachments::compose_if(&sent, images);
    let terminals = app.state::<Terminals>();
    let shown = orch.and_then(|o| {
        terminals
            .session_for_agent(o)
            .filter(|s| s.status == Status::Running)
            .map(|s| (s.session_id, o))
    });
    let (session, mut target) = match (to_agent, shown) {
        (Some(aid), _) => (
            Some(
                terminals
                    .session_for_agent(aid)
                    .filter(|s| s.status == Status::Running)
                    .map(|s| s.session_id)
                    .ok_or("L'agent ne tourne plus : réponse non envoyée")?,
            ),
            Some(aid),
        ),
        (None, Some((sid, o))) => (Some(sid), Some(o)),
        (None, None) => {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            let st = orchestrator_status(
                &conn,
                &terminals,
                project_id,
                crate::usage::ingest::now_ms(),
                waiting_ms(&conn),
            )?;
            (st.session_id, st.agent_id)
        }
    };
    match session {
        Some(sid) => terminals.submit_line(sid, &sent)?,
        None if !start_orchestrator_ok => return Err(NEEDS_ORCHESTRATOR.into()),
        None => target = Some(start_orchestrator(app, project_id, &sent)?),
    }
    let (msg, was_final) = {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        // Message de l'utilisateur après le bilan final : l'orchestrateur a sans doute
        // fusionné entre-temps, le ménage peut repasser.
        let was_final = to_agent.is_none() && after_final(&list(&conn, project_id)?);
        let meta = (!images.is_empty()).then(|| json!({ "images": images }));
        (
            add(
                &conn,
                project_id,
                ROLE_USER,
                &text,
                target,
                "",
                meta.as_ref(),
            )?,
            was_final,
        )
    };
    notify(app, project_id);
    if was_final {
        crate::cleanup::run_in_background(app, project_id);
    }
    Ok(msg)
}

/// Erreur renvoyée par `new_request` quand des agents tournent encore et que
/// leur arrêt n'a pas été confirmé.
pub const AGENTS_RUNNING: &str = "agents-running";

/// Sessions en cours des agents du projet qui ne sont pas l'orchestrateur.
fn running_workers(
    conn: &Connection,
    terminals: &Terminals,
    project_id: i64,
) -> Result<Vec<u32>, String> {
    let profs = profiles::list(conn)?;
    let is_orch = |pid: Option<i64>| {
        pid.and_then(|id| profs.iter().find(|p| p.id == id))
            .is_some_and(|p| p.role == Role::Orchestrator)
    };
    Ok(agents::list(conn, project_id)?
        .iter()
        .filter(|a| !is_orch(a.profile_id))
        .filter_map(|a| {
            terminals
                .session_for_agent(a.id)
                .filter(|s| s.status == Status::Running)
                .map(|s| s.session_id)
        })
        .collect())
}

/// Refuse tant que des agents tournent sans accord pour les arrêter.
fn check_new_request(running: usize, stop_agents: bool) -> Result<(), String> {
    if running > 0 && !stop_agents {
        return Err(AGENTS_RUNNING.into());
    }
    Ok(())
}

/// « Fermer les agents » : arrête les sessions ouvertes des agents du projet,
/// sans toucher à l'orchestrateur ni rien supprimer (worktrees et branches restent).
#[tauri::command]
pub async fn close_agents(app: tauri::AppHandle, project_id: i64) -> Result<usize, String> {
    crate::blocking(move || close_workers(&app, project_id)).await
}

/// Arrête les sessions des agents du projet (hors orchestrateur).
pub fn close_workers(app: &tauri::AppHandle, project_id: i64) -> Result<usize, String> {
    let terminals = app.state::<Terminals>();
    let db = app.state::<Db>();
    let workers = {
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        running_workers(&conn, &terminals, project_id)?
    };
    let n = workers.len();
    for sid in workers {
        terminals.kill_with_reason(sid, Some("Agents fermés par l'utilisateur"))?;
    }
    notify(app, project_id);
    Ok(n)
}

/// « Nouvelle demande » : arrête l'orchestrateur (et les agents si demandé) et
/// pose un séparateur. Le prochain message démarre un orchestrateur neuf
/// (`start_orchestrator` crée un nouvel agent, sans reprise native).
#[tauri::command]
pub async fn new_request(
    app: tauri::AppHandle,
    project_id: i64,
    stop_agents: bool,
) -> Result<(), String> {
    crate::blocking(move || {
        let terminals = app.state::<Terminals>();
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let workers = running_workers(&conn, &terminals, project_id)?;
        check_new_request(workers.len(), stop_agents)?;
        let reason = "Nouvelle demande : arrêt demandé par l'utilisateur";
        for sid in workers {
            terminals.kill_with_reason(sid, Some(reason))?;
        }
        let orch = orchestrator_status(
            &conn,
            &terminals,
            project_id,
            crate::usage::ingest::now_ms(),
            waiting_ms(&conn),
        )?;
        if let Some(sid) = orch.session_id {
            terminals.kill_with_reason(sid, Some(reason))?;
        }
        add(
            &conn,
            project_id,
            ROLE_EVENT,
            "",
            None,
            KIND_SEPARATOR,
            None,
        )?;
        drop(conn);
        notify(&app, project_id);
        // Nouvelle demande : le travail de la précédente est fusionné ou abandonné.
        crate::cleanup::run_in_background(&app, project_id);
        Ok(())
    })
    .await
}

/// Vrai si le dernier échange (hors événements) est le bilan `final` de
/// l'orchestrateur : un message de l'utilisateur arrive alors après la fusion.
pub fn after_final(msgs: &[ChatMessage]) -> bool {
    let last = msgs
        .iter()
        .rev()
        .take_while(|m| m.kind != KIND_SEPARATOR)
        .find(|m| m.role == ROLE_USER || m.role == ROLE_ORCHESTRATOR);
    last.is_some_and(|m| {
        m.role == ROLE_ORCHESTRATOR
            && m.meta.as_ref().is_some_and(|x| {
                x.get("final") == Some(&Value::Bool(true)) && x.get("from").is_none()
            })
    })
}

/// Envoie un message à l'orchestrateur (voir `deliver`).
#[tauri::command]
pub async fn send_chat(
    app: tauri::AppHandle,
    project_id: i64,
    text: String,
    start_orchestrator: Option<bool>,
    images: Option<Vec<String>>,
    orchestrator_id: Option<i64>,
) -> Result<ChatMessage, String> {
    let ok = start_orchestrator.unwrap_or(false);
    crate::blocking(move || {
        let images = images.unwrap_or_default();
        let paths = if images.is_empty() {
            Vec::new()
        } else {
            let bytes = images
                .iter()
                .map(|b| crate::attachments::decode_base64(b))
                .collect::<Result<Vec<_>, _>>()?;
            let data = app.path().app_data_dir().map_err(|e| e.to_string())?;
            crate::attachments::save_all(&data, project_id, &bytes)?
        };
        deliver_to(&app, project_id, None, orchestrator_id, &text, ok, &paths)
    })
    .await
}

/// Répond à la demande (`ask_user`) d'un agent : même chemin que le chat.
#[tauri::command]
pub async fn answer_ask(
    app: tauri::AppHandle,
    project_id: i64,
    agent_id: i64,
    text: String,
    message_id: Option<i64>,
    always: Option<bool>,
) -> Result<ChatMessage, String> {
    crate::blocking(move || {
        // « Oui, toujours » : la clé vient du message en base, jamais de l'interface.
        if always == Some(true)
            && let Some(mid) = message_id
        {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            let msg = get(&conn, mid)?;
            if msg.project_id != project_id {
                return Err("Message introuvable".into());
            }
            let key = msg
                .meta
                .as_ref()
                .and_then(|m| m.get("key"))
                .and_then(Value::as_str)
                .filter(|k| valid_key(k))
                .ok_or("Cette question n'a pas de règle possible")?
                .to_string();
            crate::vault::set_always(&conn, project_id, &key, true)?;
        }
        deliver(&app, project_id, Some(agent_id), &text, false)
    })
    .await
}

/// Ajoute ou retire une décision « toujours » du projet (lien « annuler » du chat).
#[tauri::command]
pub async fn chat_always_set(
    app: tauri::AppHandle,
    project_id: i64,
    key: String,
    on: bool,
) -> Result<(), String> {
    crate::blocking(move || {
        if !valid_key(&key) {
            return Err("Clé invalide".into());
        }
        {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            crate::vault::set_always(&conn, project_id, &key, on)?;
        }
        notify(&app, project_id);
        Ok(())
    })
    .await
}

/// Bouton « Ouvrir » d'un message : le chemin est relu en base et revalidé.
#[tauri::command]
pub async fn open_chat_file(
    app: tauri::AppHandle,
    project_id: i64,
    message_id: i64,
) -> Result<(), String> {
    crate::blocking(move || {
        let path = {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            let msg = get(&conn, message_id)?;
            if msg.project_id != project_id {
                return Err("Message introuvable".to_string());
            }
            let raw = msg
                .meta
                .as_ref()
                .and_then(|m| m.get("open"))
                .and_then(Value::as_str)
                .ok_or("Ce message n'a rien à ouvrir")?
                .to_string();
            check_open(&conn, project_id, std::path::Path::new(&raw))?
        };
        let opener = if cfg!(windows) {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        // `explorer` renvoie un code de sortie non nul même en cas de succès.
        std::process::Command::new(opener)
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
    .await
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
    fn nouvelle_demande_refusee_si_agents_en_cours() {
        assert_eq!(check_new_request(2, false), Err(AGENTS_RUNNING.to_string()));
        assert!(check_new_request(2, true).is_ok());
        assert!(check_new_request(0, false).is_ok());
    }

    #[test]
    fn separateur_ajoute_au_fil() {
        let (c, a, _) = db("sep");
        add(&c, a, ROLE_USER, "x", None, "", None).unwrap();
        add(&c, a, ROLE_EVENT, "", None, KIND_SEPARATOR, None).unwrap();
        let l = list(&c, a).unwrap();
        assert_eq!(l[1].kind, KIND_SEPARATOR);
    }

    #[test]
    fn aucun_agent_en_cours_sans_session() {
        let (c, a, _) = db("workers");
        crate::agents::init(&c).unwrap();
        crate::station::init(&c).unwrap();
        profiles::init(&c, "claude").unwrap();
        assert!(
            running_workers(&c, &Terminals::default(), a)
                .unwrap()
                .is_empty()
        );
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

    #[test]
    fn apres_le_bilan_final() {
        let m = |id: i64, role: &str, kind: &str, meta: Option<Value>| ChatMessage {
            id,
            project_id: 1,
            role: role.into(),
            text: String::new(),
            agent_id: None,
            created_at: 0,
            kind: kind.into(),
            meta,
        };
        let fin = || m(2, ROLE_ORCHESTRATOR, "", Some(json!({"final": true})));
        assert!(!after_final(&[]));
        assert!(!after_final(&[m(1, ROLE_USER, "", None)]));
        // Le bilan, suivi seulement d'événements : on est après le bilan.
        assert!(after_final(&[
            m(1, ROLE_USER, "", None),
            fin(),
            m(3, ROLE_EVENT, KIND_DONE, None)
        ]));
        // Bilan d'avant un nouveau message de l'utilisateur ou un séparateur : non.
        assert!(!after_final(&[fin(), m(3, ROLE_USER, "", None)]));
        assert!(!after_final(&[
            fin(),
            m(3, ROLE_EVENT, KIND_SEPARATOR, None)
        ]));
        // `final` d'un agent enfant (meta.from) : ignoré.
        let child = m(
            2,
            ROLE_ORCHESTRATOR,
            "",
            Some(json!({"final": true, "from": "dev"})),
        );
        assert!(!after_final(&[child]));
    }

    fn msg_at(id: i64, agent: Option<i64>, at: i64) -> ChatMessage {
        ChatMessage {
            id,
            project_id: 1,
            role: ROLE_USER.into(),
            text: String::new(),
            agent_id: agent,
            created_at: at,
            kind: String::new(),
            meta: None,
        }
    }

    #[test]
    fn fil_par_orchestrateur_et_rattachement_des_anciens_messages() {
        // Orchestrateurs 1 (0..=100, fini) et 2 (200.., en cours) ; 11 enfant de 1.
        let orchs = [
            Orch {
                id: 1,
                started_at: 0,
                ended_at: Some(100),
            },
            Orch {
                id: 2,
                started_at: 200,
                ended_at: None,
            },
        ];
        let parents: HashMap<i64, Option<i64>> =
            [(1, None), (2, None), (11, Some(1)), (21, Some(2))].into();
        let msgs = vec![
            msg_at(1, Some(1), 10),   // propre à 1
            msg_at(2, Some(11), 20),  // avis d'un enfant de 1
            msg_at(3, Some(2), 210),  // propre à 2
            msg_at(4, Some(21), 220), // enfant de 2
            msg_at(5, None, 50),      // ancien, dans la vie de 1
            msg_at(6, None, 300),     // ancien, dans la vie de 2
            msg_at(7, None, 150),     // ancien, entre les deux : au plus récent (2)
            msg_at(8, Some(99), 60),  // agent supprimé : par date → 1
        ];
        let ids = |o| {
            filter_thread(msgs.clone(), &orchs, &parents, o)
                .iter()
                .map(|m| m.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(1), [1, 2, 5, 8]);
        assert_eq!(ids(2), [3, 4, 6, 7]);
        // Choix du fil : agent demandé (enfant → racine), sinon en cours, sinon récent.
        assert_eq!(pick_orch(Some(11), Some(2), &orchs, &parents), Some(1));
        assert_eq!(pick_orch(None, Some(1), &orchs, &parents), Some(1));
        assert_eq!(pick_orch(Some(99), None, &orchs, &parents), Some(2));
        assert_eq!(pick_orch(None, None, &[], &parents), None);
    }
}
