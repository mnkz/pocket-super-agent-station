//! Leçons apprises (M6.4) : un agent propose une règle utile avec l'outil MCP
//! `propose_lesson` ; l'utilisateur l'accepte (elle rejoint `rules.md`), la
//! modifie puis l'accepte, ou la rejette.

use crate::chat;
use crate::projects::Db;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::json;
use std::path::Path;
use tauri::{Emitter, Manager};

const MAX_LESSON: usize = 500;
const MAX_REASON: usize = 500;

pub const PENDING: &str = "pending";
pub const ACCEPTED: &str = "accepted";
pub const REJECTED: &str = "rejected";

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Lesson {
    pub id: i64,
    pub project_id: i64,
    pub agent_id: Option<i64>,
    pub agent_name: Option<String>,
    pub text: String,
    pub reason: Option<String>,
    /// `pending`, `accepted` ou `rejected`.
    pub status: String,
    /// Millisecondes depuis l'epoch.
    pub created_at: i64,
}

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

/// À appeler après `projects::init`.
pub fn init(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS lessons (
            id INTEGER PRIMARY KEY,
            project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            agent_id INTEGER,
            text TEXT NOT NULL,
            reason TEXT,
            status TEXT NOT NULL DEFAULT 'pending',
            created_at INTEGER NOT NULL
        )",
        [],
    )
    .map_err(db_err)?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS lessons_project ON lessons(project_id, status)",
        [],
    )
    .map(|_| ())
    .map_err(db_err)
}

const SELECT: &str =
    "SELECT l.id, l.project_id, l.agent_id, a.name, l.text, l.reason, l.status, l.created_at
     FROM lessons l LEFT JOIN agents a ON a.id = l.agent_id";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Lesson> {
    Ok(Lesson {
        id: r.get(0)?,
        project_id: r.get(1)?,
        agent_id: r.get(2)?,
        agent_name: r.get(3)?,
        text: r.get(4)?,
        reason: r.get(5)?,
        status: r.get(6)?,
        created_at: r.get(7)?,
    })
}

fn one_line(text: &str, max: usize, what: &str) -> Result<String, String> {
    let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        return Err(format!("{what} vide"));
    }
    if t.chars().count() > max {
        return Err(format!("{what} trop long (max {max} caractères)"));
    }
    Ok(t)
}

pub fn get(conn: &Connection, id: i64) -> Result<Lesson, String> {
    conn.query_row(&format!("{SELECT} WHERE l.id = ?1"), [id], row)
        .optional()
        .map_err(db_err)?
        .ok_or_else(|| "Leçon introuvable".to_string())
}

/// Leçons d'un projet : en attente d'abord, puis les plus récentes.
pub fn list(conn: &Connection, project_id: i64) -> Result<Vec<Lesson>, String> {
    let mut stmt = conn
        .prepare(&format!(
            "{SELECT} WHERE l.project_id = ?1
             ORDER BY (l.status = 'pending') DESC, l.id DESC LIMIT 200"
        ))
        .map_err(db_err)?;
    let rows = stmt.query_map([project_id], row).map_err(db_err)?;
    rows.collect::<Result<_, _>>().map_err(db_err)
}

/// Une leçon proposée par un agent du projet. Une proposition identique à une
/// leçon déjà en attente du projet n'est pas dupliquée (la leçon existante est renvoyée).
/// Ajoute un événement dans le chat du projet.
pub fn propose(
    conn: &Connection,
    project_id: i64,
    agent_id: Option<i64>,
    text: &str,
    reason: Option<&str>,
) -> Result<Lesson, String> {
    let text = one_line(text, MAX_LESSON, "Texte de la leçon")?;
    let reason = match reason.map(str::trim).filter(|r| !r.is_empty()) {
        Some(r) => Some(one_line(r, MAX_REASON, "Motif")?),
        None => None,
    };
    let dup: Option<i64> = conn
        .query_row(
            "SELECT id FROM lessons WHERE project_id = ?1 AND status = 'pending' AND text = ?2",
            params![project_id, text],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_err)?;
    if let Some(id) = dup {
        return get(conn, id);
    }
    conn.execute(
        "INSERT INTO lessons (project_id, agent_id, text, reason, status, created_at)
         VALUES (?1, ?2, ?3, ?4, 'pending', ?5)",
        params![
            project_id,
            agent_id,
            text,
            reason,
            crate::usage::ingest::now_ms()
        ],
    )
    .map_err(db_err)?;
    let lesson = get(conn, conn.last_insert_rowid())?;
    let meta = json!({
        "lessonId": lesson.id,
        "name": lesson.agent_name,
        "text": lesson.text,
    });
    chat::add(
        conn,
        project_id,
        chat::ROLE_EVENT,
        &lesson.text,
        agent_id,
        chat::KIND_LESSON,
        Some(&meta),
    )?;
    Ok(lesson)
}

/// Accepte une leçon en attente : elle est ajoutée à `rules.md` (avec `text`
/// si l'utilisateur l'a modifiée) puis marquée acceptée.
pub fn accept(
    conn: &Connection,
    root: &Path,
    id: i64,
    edited: Option<&str>,
) -> Result<Lesson, String> {
    let l = get(conn, id)?;
    if l.status != PENDING {
        return Err("Cette leçon a déjà été traitée".into());
    }
    let text = match edited {
        Some(t) => one_line(t, MAX_LESSON, "Texte de la leçon")?,
        None => l.text.clone(),
    };
    crate::rules::append_rule(root, l.project_id, &text)?;
    conn.execute(
        "UPDATE lessons SET status = ?3, text = ?1 WHERE id = ?2",
        params![text, id, ACCEPTED],
    )
    .map_err(db_err)?;
    get(conn, id)
}

pub fn reject(conn: &Connection, id: i64) -> Result<Lesson, String> {
    let l = get(conn, id)?;
    if l.status != PENDING {
        return Err("Cette leçon a déjà été traitée".into());
    }
    conn.execute(
        "UPDATE lessons SET status = ?2 WHERE id = ?1",
        params![id, REJECTED],
    )
    .map_err(db_err)?;
    get(conn, id)
}

fn changed(app: &tauri::AppHandle, project_id: i64) {
    let _ = app.emit("chat-changed", project_id);
}

#[tauri::command]
pub async fn list_lessons(app: tauri::AppHandle, project_id: i64) -> Result<Vec<Lesson>, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        list(&conn, project_id)
    })
    .await
}

#[tauri::command]
pub async fn accept_lesson(
    app: tauri::AppHandle,
    id: i64,
    text: Option<String>,
) -> Result<Lesson, String> {
    crate::blocking(move || {
        let root = app.path().app_data_dir().map_err(|e| e.to_string())?;
        let l = {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            accept(&conn, &root, id, text.as_deref())?
        };
        changed(&app, l.project_id);
        Ok(l)
    })
    .await
}

#[tauri::command]
pub async fn reject_lesson(app: tauri::AppHandle, id: i64) -> Result<Lesson, String> {
    crate::blocking(move || {
        let l = {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            reject(&conn, id)?
        };
        changed(&app, l.project_id);
        Ok(l)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{projects, rules};

    fn db() -> (Connection, i64) {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys = ON").unwrap();
        projects::init(&c).unwrap();
        crate::agents::init(&c).unwrap();
        chat::init(&c).unwrap();
        init(&c).unwrap();
        let dir = std::env::temp_dir().join(format!("psas-lessons-p-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = projects::add(&c, &dir.to_string_lossy()).unwrap();
        (c, p.id)
    }

    #[test]
    fn proposition_puis_acceptation_ajoute_aux_regles() {
        let (c, pid) = db();
        let root = std::env::temp_dir().join(format!("psas-lessons-r-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let l = propose(
            &c,
            pid,
            None,
            "  Lance `pnpm lint`\navant de finir ",
            Some("oublié deux fois"),
        )
        .unwrap();
        assert_eq!(l.status, PENDING);
        assert_eq!(l.text, "Lance `pnpm lint` avant de finir");
        assert_eq!(l.reason.as_deref(), Some("oublié deux fois"));
        // Une proposition identique n'est pas dupliquée.
        assert_eq!(
            propose(&c, pid, None, "Lance `pnpm lint` avant de finir", None)
                .unwrap()
                .id,
            l.id
        );
        assert_eq!(list(&c, pid).unwrap().len(), 1);
        // Événement dans le chat.
        let msgs = chat::list(&c, pid).unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(
            (msgs[0].kind.as_str(), msgs[0].role.as_str()),
            ("lesson", "event")
        );
        // Acceptation modifiée : la règle part dans rules.md.
        let a = accept(&c, &root, l.id, Some("Lance pnpm lint avant chaque commit")).unwrap();
        assert_eq!(a.status, ACCEPTED);
        assert_eq!(
            rules::read(&root, pid),
            "- Lance pnpm lint avant chaque commit\n"
        );
        assert!(accept(&c, &root, l.id, None).is_err());
        assert!(reject(&c, l.id).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rejet_et_validation() {
        let (c, pid) = db();
        let l = propose(&c, pid, None, "Une règle", None).unwrap();
        assert_eq!(reject(&c, l.id).unwrap().status, REJECTED);
        assert!(propose(&c, pid, None, "   ", None).is_err());
        assert!(propose(&c, pid, None, &"x".repeat(MAX_LESSON + 1), None).is_err());
        // Rejetée : une nouvelle proposition identique est créée.
        let l2 = propose(&c, pid, None, "Une règle", None).unwrap();
        assert_ne!(l2.id, l.id);
        assert_eq!(list(&c, pid).unwrap()[0].id, l2.id);
        assert!(get(&c, 9999).is_err());
    }
}
