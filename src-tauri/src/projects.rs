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

/// Ajoute le projet et crée sa station « Par défaut » (chemins de l'application).
pub fn add_with_default(conn: &Connection, path: &str) -> Result<Project, String> {
    let p = add(conn, path)?;
    crate::stations::ensure_default(conn, p.id)?;
    Ok(p)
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
        add_with_default(&conn, &path)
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

// ---- Nouveau projet (étape 7) : création, clonage, git disponible ----

/// Dossier parent par défaut des nouveaux projets : `~/PSAS/projets`.
pub fn default_parent() -> String {
    crate::clis::home_dir()
        .unwrap_or_default()
        .join("PSAS")
        .join("projets")
        .to_string_lossy()
        .into_owned()
}

/// Nom de dossier sûr : non vide, sans séparateur ni caractère interdit.
pub fn check_name(name: &str) -> Result<&str, String> {
    let n = name.trim();
    if n.is_empty() || n == "." || n == ".." || n.ends_with('.') {
        return Err("Nom de projet invalide.".into());
    }
    if n.chars()
        .any(|c| "/\\:*?\"<>|".contains(c) || c.is_control())
    {
        return Err("Le nom ne peut contenir ni séparateur ni caractère interdit.".into());
    }
    Ok(n)
}

pub fn git_is_available() -> bool {
    let mut cmd = std::process::Command::new("git");
    cmd.arg("--version");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.output().is_ok_and(|o| o.status.success())
}

/// Chemin de destination : `parent/name`, qui ne doit pas déjà exister.
fn target(parent: &str, name: &str) -> Result<std::path::PathBuf, String> {
    let name = check_name(name)?;
    if parent.trim().is_empty() {
        return Err("Dossier parent manquant.".into());
    }
    let dest = Path::new(parent.trim()).join(name);
    if dest.exists() {
        return Err(format!("Ce dossier existe déjà : {}", dest.display()));
    }
    Ok(dest)
}

/// Crée `parent/name` (parent créé au besoin), `git init` si demandé, puis l'ajoute.
pub fn create(
    conn: &Connection,
    parent: &str,
    name: &str,
    init_git: bool,
) -> Result<Project, String> {
    let dest = target(parent, name)?;
    std::fs::create_dir_all(&dest).map_err(|e| format!("Création du dossier : {e}"))?;
    if init_git {
        crate::git::run(&dest, &["init"])?;
    }
    add_with_default(conn, &dest.to_string_lossy())
}

/// Nom de dossier déduit d'une URL de dépôt (`.../repo.git` → `repo`).
pub fn name_from_url(url: &str) -> String {
    let u = url.trim().trim_end_matches(['/', '\\']);
    let last = u.rsplit(['/', ':', '\\']).next().unwrap_or("");
    last.strip_suffix(".git").unwrap_or(last).to_string()
}

/// Pourcentage d'une ligne de progression de `git clone --progress`.
pub fn parse_percent(line: &str) -> Option<u8> {
    let i = line.find('%')?;
    let digits: String = line[..i]
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse::<u8>().ok().filter(|p| *p <= 100)
}

/// Clone bloquant ; `on_line` reçoit chaque ligne de progression de git.
pub fn clone_blocking(url: &str, dest: &Path, mut on_line: impl FnMut(&str)) -> Result<(), String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut cmd = Command::new("git");
    cmd.args(["clone", "--progress", "--", url])
        .arg(dest)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Impossible de lancer git : {e}"))?;
    let mut err = child.stderr.take().ok_or("stderr indisponible")?;
    let (mut buf, mut cur, mut last) = ([0u8; 1024], String::new(), String::new());
    loop {
        let n = err.read(&mut buf).unwrap_or(0);
        if n == 0 {
            break;
        }
        for c in String::from_utf8_lossy(&buf[..n]).chars() {
            if c == '\r' || c == '\n' {
                if !cur.trim().is_empty() {
                    on_line(cur.trim());
                    last = cur.trim().to_string();
                }
                cur.clear();
            } else {
                cur.push(c);
            }
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        // Un clone raté ne laisse pas de dossier à moitié rempli.
        let _ = std::fs::remove_dir_all(dest);
        Err(if last.is_empty() {
            format!("git a échoué ({status})")
        } else {
            format!("git : {last}")
        })
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloneEvent {
    pub op: u64,
    pub line: String,
    pub percent: Option<u8>,
    pub done: bool,
    pub project: Option<Project>,
    pub error: Option<String>,
}

#[tauri::command]
pub fn git_available() -> bool {
    git_is_available()
}

#[tauri::command]
pub fn project_default_parent() -> String {
    default_parent()
}

#[tauri::command]
pub async fn project_create(
    app: tauri::AppHandle,
    parent: String,
    name: String,
    init_git: bool,
) -> Result<Project, String> {
    crate::blocking(move || {
        if init_git && !git_is_available() {
            return Err("git n'est pas installé.".into());
        }
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        create(&conn, &parent, &name, init_git)
    })
    .await
}

/// Lance le clone en arrière-plan et rend l'identifiant d'opération ; la progression
/// et la fin arrivent par l'événement `project-clone` (`CloneEvent`).
#[tauri::command]
pub fn project_clone(
    app: tauri::AppHandle,
    url: String,
    parent: String,
    name: Option<String>,
) -> Result<u64, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    use tauri::Emitter;
    static NEXT: AtomicU64 = AtomicU64::new(1);
    if !git_is_available() {
        return Err("git n'est pas installé.".into());
    }
    let url = url.trim().to_string();
    if url.is_empty() {
        return Err("Adresse du dépôt manquante.".into());
    }
    let name = name
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| name_from_url(&url));
    let dest = target(&parent, &name)?;
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p).map_err(|e| format!("Création du dossier parent : {e}"))?;
    }
    let op = NEXT.fetch_add(1, Ordering::Relaxed);
    let ev = move |line: &str, percent, done, project, error| CloneEvent {
        op,
        line: line.to_string(),
        percent,
        done,
        project,
        error,
    };
    std::thread::spawn(move || {
        let res = clone_blocking(&url, &dest, |l| {
            let _ = app.emit("project-clone", ev(l, parse_percent(l), false, None, None));
        })
        .and_then(|()| {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            add_with_default(&conn, &dest.to_string_lossy())
        });
        let done = match res {
            Ok(p) => ev("", Some(100), true, Some(p), None),
            Err(e) => ev("", None, true, None, Some(e)),
        };
        let _ = app.emit("project-clone", done);
    });
    Ok(op)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        crate::agents::init(&c).unwrap();
        crate::bestof::init(&c).unwrap();
        crate::stations::init(&c).unwrap();
        c
    }

    fn defaults(c: &Connection, id: i64) -> usize {
        crate::stations::list_rows(c, id)
            .unwrap()
            .iter()
            .filter(|s| s.station.name.as_deref() == Some(crate::stations::DEFAULT_NAME))
            .count()
    }

    #[test]
    fn add_cree_la_station_par_defaut_une_fois() {
        let c = mem();
        let p = add_with_default(&c, &dir()).unwrap();
        assert_eq!(defaults(&c, p.id), 1);
        crate::stations::ensure_default(&c, p.id).unwrap();
        assert_eq!(defaults(&c, p.id), 1);
    }

    #[test]
    fn create_cree_la_station_par_defaut() {
        let c = mem();
        let base = std::env::temp_dir().join(format!("psas-sd-{}", std::process::id()));
        let p = create(&c, &base.to_string_lossy(), "demo", false).unwrap();
        assert_eq!(defaults(&c, p.id), 1);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn clone_cree_la_station_par_defaut() {
        if !git_is_available() {
            return;
        }
        let c = mem();
        let base = std::env::temp_dir().join(format!("psas-sc-{}", std::process::id()));
        let src = base.join("src");
        let dest = base.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(&src)
                .output()
                .unwrap()
        };
        git(&["init", "-q"]);
        git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "--allow-empty",
            "-qm",
            "i",
        ]);
        clone_blocking(&src.to_string_lossy(), &dest, |_| {}).unwrap();
        // Même chemin que la fin de `project_clone`.
        let p = add_with_default(&c, &dest.to_string_lossy()).unwrap();
        assert_eq!(defaults(&c, p.id), 1);
        let _ = std::fs::remove_dir_all(&base);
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

    #[test]
    fn nom_valide_ou_refuse() {
        assert_eq!(check_name("  mon-app ").unwrap(), "mon-app");
        for bad in ["", "  ", "..", "a/b", "a\\b", "x:y", "fin."] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn cree_avec_git_et_refuse_existant() {
        let c = mem();
        let base = std::env::temp_dir().join(format!("psas-np-{}", std::process::id()));
        let parent = base.to_string_lossy().into_owned();
        let p = create(&c, &parent, "demo", git_is_available()).unwrap();
        assert!(Path::new(&p.path).is_dir());
        if git_is_available() {
            assert!(Path::new(&p.path).join(".git").exists());
        }
        assert!(
            create(&c, &parent, "demo", false)
                .unwrap_err()
                .contains("existe")
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn nom_depuis_url() {
        assert_eq!(name_from_url("https://github.com/a/repo.git"), "repo");
        assert_eq!(name_from_url("git@github.com:a/repo/"), "repo");
        assert_eq!(name_from_url("C:\\x\\depot"), "depot");
    }

    #[test]
    fn pourcentage_de_progression() {
        assert_eq!(parse_percent("Receiving objects:  42% (4/10)"), Some(42));
        assert_eq!(parse_percent("Cloning into 'x'..."), None);
        assert_eq!(
            parse_percent("Resolving deltas: 100% (3/3), done."),
            Some(100)
        );
    }

    #[test]
    fn clone_local_et_echec_nettoye() {
        if !git_is_available() {
            return;
        }
        let base = std::env::temp_dir().join(format!("psas-cl-{}", std::process::id()));
        let src = base.join("src");
        std::fs::create_dir_all(&src).unwrap();
        crate::git::run(&src, &["init"]).unwrap();
        crate::git::run(
            &src,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "--allow-empty",
                "-m",
                "x",
            ],
        )
        .unwrap();
        let dest = base.join("copie");
        clone_blocking(&src.to_string_lossy(), &dest, |_| {}).unwrap();
        assert!(dest.join(".git").exists());
        let bad = base.join("rate");
        let e = clone_blocking(&base.join("absent").to_string_lossy(), &bad, |_| {}).unwrap_err();
        assert!(e.starts_with("git"));
        assert!(!bad.exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
