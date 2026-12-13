use rusqlite::{Connection, params};
use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::Manager;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: i64,
    pub name: String,
    pub path: String,
    pub added_at: i64,
}

pub struct Db(pub Mutex<Connection>);

pub fn init(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS projects (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            path TEXT NOT NULL UNIQUE,
            added_at INTEGER NOT NULL
        )",
        [],
    )
    .map(|_| ())
    .map_err(|e| format!("Base de données : {e}"))
}

pub fn add(conn: &Connection, path: &str) -> Result<Project, String> {
    let p = Path::new(path);
    if !p.is_dir() {
        return Err(format!("Le dossier n'existe pas : {path}"));
    }
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string());
    let added_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    match conn.execute(
        "INSERT INTO projects (name, path, added_at) VALUES (?1, ?2, ?3)",
        params![name, path, added_at],
    ) {
        Ok(_) => Ok(Project {
            id: conn.last_insert_rowid(),
            name,
            path: path.to_string(),
            added_at,
        }),
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            Err(format!("Ce projet est déjà dans la liste : {path}"))
        }
        Err(e) => Err(format!("Base de données : {e}")),
    }
}

pub fn list(conn: &Connection) -> Result<Vec<Project>, String> {
    let err = |e: rusqlite::Error| format!("Base de données : {e}");
    let mut stmt = conn
        .prepare("SELECT id, name, path, added_at FROM projects ORDER BY added_at, id")
        .map_err(err)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(Project {
                id: r.get(0)?,
                name: r.get(1)?,
                path: r.get(2)?,
                added_at: r.get(3)?,
            })
        })
        .map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

pub fn remove(conn: &Connection, id: i64) -> Result<(), String> {
    // Type de projet mémorisé (M11.2) : table absente dans certains tests.
    let _ = conn.execute(
        "DELETE FROM project_types WHERE project_id = ?1",
        params![id],
    );
    conn.execute("DELETE FROM projects WHERE id = ?1", params![id])
        .map(|_| ())
        .map_err(|e| format!("Base de données : {e}"))
}

#[tauri::command]
pub async fn list_projects(app: tauri::AppHandle) -> Result<Vec<Project>, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        list(&conn)
    })
    .await
}

#[tauri::command]
pub async fn add_project(app: tauri::AppHandle, path: String) -> Result<Project, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        add(&conn, &path)
    })
    .await
}

#[tauri::command]
pub async fn remove_project(app: tauri::AppHandle, id: i64) -> Result<(), String> {
    let worktrees = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("worktrees");
    crate::blocking(move || {
        let db = app.state::<Db>();
        // Ferme les terminaux du projet, puis efface les worktrees des agents.
        let sessions = app.state::<crate::terminal::Terminals>();
        let agent_ids: Vec<i64> = {
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            crate::agents::list(&conn, id)?
                .into_iter()
                .map(|a| a.id)
                .collect()
        };
        for aid in agent_ids {
            sessions.close_agent(aid, &app);
        }
        crate::agents::purge_project(&db.0, &worktrees, id)?;
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        // Les secrets du projet partent du coffre avec lui.
        crate::secrets::purge_project(&conn, &crate::secrets::default_store(), id)?;
        crate::vault::purge_project(&conn, id)?;
        remove(&conn, id)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        c
    }

    fn dir() -> String {
        std::env::temp_dir().to_string_lossy().into_owned()
    }

    #[test]
    fn ajoute_et_liste() {
        let c = mem();
        let p = add(&c, &dir()).unwrap();
        assert!(!p.name.is_empty());
        assert_eq!(list(&c).unwrap(), vec![p]);
    }

    #[test]
    fn refuse_doublon() {
        let c = mem();
        add(&c, &dir()).unwrap();
        assert!(add(&c, &dir()).unwrap_err().contains("déjà"));
    }

    #[test]
    fn refuse_dossier_inexistant() {
        let c = mem();
        assert!(add(&c, "/n/existe/pas/psas").is_err());
        assert!(list(&c).unwrap().is_empty());
    }

    #[test]
    fn supprime() {
        let c = mem();
        let p = add(&c, &dir()).unwrap();
        remove(&c, p.id).unwrap();
        assert!(list(&c).unwrap().is_empty());
    }
}
