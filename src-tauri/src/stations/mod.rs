//! Stations : une demande = une station, lancée avec un preset.
//! Table `stations`, rattachement des agents (`agents.station_id`) et migration
//! des agents existants.
pub mod preset;

use crate::projects::Db;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use tauri::Manager;

fn db_err(e: rusqlite::Error) -> String {
    format!("base de données : {e}")
}

#[allow(dead_code)] // utilisé par les étapes suivantes
fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Preset caché vide : les réglages du projet s'appliquent, rien ne change.
pub const LEGACY_ID: &str = "legacy";
const LEGACY_TOML: &str = "id = \"legacy\"\nname = \"legacy\"\nhidden = true\n";

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Station {
    pub id: i64,
    pub project_id: i64,
    pub preset_id: String,
    pub preset_toml: String,
    pub request: String,
    pub bestof_group: Option<i64>,
    pub created_at: i64,
    pub ended_at: Option<i64>,
    /// Station rangée hors de la vue ; restaurable avec `restore`.
    pub archived_at: Option<i64>,
    /// Nom choisi à la création (unique dans le projet), `None` pour les stations automatiques.
    pub name: Option<String>,
    /// Budget en dollars de la station, `None` : celui du projet.
    pub budget_usd: Option<f64>,
}

const COLS: &str = "id, project_id, preset_id, preset_toml, request, bestof_group, created_at, ended_at, archived_at, name, budget_usd";

fn from_row(r: &rusqlite::Row) -> rusqlite::Result<Station> {
    Ok(Station {
        id: r.get(0)?,
        project_id: r.get(1)?,
        preset_id: r.get(2)?,
        preset_toml: r.get(3)?,
        request: r.get(4)?,
        bestof_group: r.get(5)?,
        created_at: r.get(6)?,
        ended_at: r.get(7)?,
        archived_at: r.get(8)?,
        name: r.get(9)?,
        budget_usd: r.get(10)?,
    })
}

/// À appeler après `agents::init`, `bestof::init` et `projects::init`.
/// Crée la table puis migre les agents sans station ; idempotent.
pub fn init(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS stations (
            id INTEGER PRIMARY KEY,
            project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            preset_id TEXT NOT NULL,
            preset_toml TEXT NOT NULL,
            request TEXT NOT NULL,
            bestof_group INTEGER REFERENCES bestof_groups(id),
            created_at INTEGER NOT NULL,
            ended_at INTEGER,
            archived_at INTEGER
        )",
        [],
    )
    .map_err(db_err)?;
    for (col, ty) in [("name", "TEXT"), ("budget_usd", "REAL")] {
        let has = conn
            .prepare("SELECT 1 FROM pragma_table_info('stations') WHERE name = ?1")
            .and_then(|mut q| q.exists([col]))
            .map_err(db_err)?;
        if !has {
            conn.execute(&format!("ALTER TABLE stations ADD COLUMN {col} {ty}"), [])
                .map_err(db_err)?;
        }
    }
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_agents_station ON agents(station_id)",
        [],
    )
    .map_err(db_err)?;
    // Transaction : une erreur ne laisse pas de migration à moitié faite.
    conn.execute_batch("BEGIN").map_err(db_err)?;
    let mut created = Vec::new();
    match migrate(conn, &mut created) {
        Ok(()) => conn.execute_batch("COMMIT").map_err(db_err),
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

#[allow(dead_code)] // utilisé par les étapes suivantes
pub fn create(
    conn: &Connection,
    project_id: i64,
    preset_id: &str,
    preset_toml: &str,
    request: &str,
    bestof_group: Option<i64>,
) -> Result<Station, String> {
    conn.execute(
        "INSERT INTO stations (project_id, preset_id, preset_toml, request, bestof_group, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![project_id, preset_id, preset_toml, request, bestof_group, now_secs()],
    )
    .map_err(db_err)?;
    get(conn, conn.last_insert_rowid())
}

pub fn get(conn: &Connection, id: i64) -> Result<Station, String> {
    conn.query_row(
        &format!("SELECT {COLS} FROM stations WHERE id = ?1"),
        [id],
        from_row,
    )
    .optional()
    .map_err(db_err)?
    .ok_or_else(|| format!("station {id} introuvable"))
}

/// Preset d'une station, modifiable : il vaut pour les prochains agents lancés
/// (les agents déjà lancés gardent leurs arguments). Copie figée du catalogue.
pub fn set_preset(conn: &Connection, id: i64, preset_id: &str) -> Result<Station, String> {
    let p = preset::get(preset_id).ok_or_else(|| format!("preset inconnu : {preset_id}"))?;
    let toml = toml::to_string(p).map_err(|e| e.to_string())?;
    let n = conn
        .execute(
            "UPDATE stations SET preset_id = ?1, preset_toml = ?2 WHERE id = ?3",
            params![preset_id, toml, id],
        )
        .map_err(db_err)?;
    if n == 0 {
        return Err(format!("station {id} introuvable"));
    }
    get(conn, id)
}

pub fn archive(conn: &Connection, id: i64) -> Result<Station, String> {
    conn.execute(
        "UPDATE stations SET archived_at = COALESCE(archived_at, ?1) WHERE id = ?2",
        params![now_secs(), id],
    )
    .map_err(db_err)?;
    get(conn, id)
}

/// Une station archivée redevient visible ; sans effet sur une station active.
pub fn restore(conn: &Connection, id: i64) -> Result<Station, String> {
    conn.execute("UPDATE stations SET archived_at = NULL WHERE id = ?1", [id])
        .map_err(db_err)?;
    get(conn, id)
}

/// Pose `ended_at` quand tous les agents de la station sont clôturés.
#[allow(dead_code)] // utilisé par les étapes suivantes
pub fn end_if_done(conn: &Connection, station_id: i64, ended_at: i64) -> Result<(), String> {
    conn.execute(
        "UPDATE stations SET ended_at = ?2 WHERE id = ?1 AND ended_at IS NULL",
        params![station_id, ended_at],
    )
    .map_err(db_err)?;
    Ok(())
}

/// Chaque agent sans station et sans parent valide devient sa propre station
/// `legacy` (les candidats d'un groupe best-of gardent leur groupe) ; les
/// descendants héritent ensuite de la station de leur parent.
fn migrate(conn: &Connection, created: &mut Vec<i64>) -> Result<(), String> {
    let roots: Vec<(i64, i64, String, i64, Option<i64>)> = {
        let mut st = conn
            .prepare(
                "SELECT id, project_id, name, created_at, bestof_group FROM agents
                 WHERE station_id IS NULL
                   AND (parent_agent_id IS NULL
                        OR parent_agent_id NOT IN (SELECT id FROM agents))
                 ORDER BY id",
            )
            .map_err(db_err)?;
        st.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?
    };
    for (agent_id, project_id, name, created_at, group) in roots {
        // Groupe supprimé : la clé étrangère refuserait la référence.
        let group = match group {
            Some(g) => conn
                .query_row("SELECT 1 FROM bestof_groups WHERE id = ?1", [g], |_| Ok(g))
                .optional()
                .map_err(db_err)?,
            None => None,
        };
        conn.execute(
            "INSERT INTO stations (project_id, preset_id, preset_toml, request, bestof_group, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![project_id, LEGACY_ID, LEGACY_TOML, name, group, created_at],
        )
        .map_err(db_err)?;
        let sid = conn.last_insert_rowid();
        created.push(sid);
        conn.execute(
            "UPDATE agents SET station_id = ?1 WHERE id = ?2",
            params![sid, agent_id],
        )
        .map_err(db_err)?;
    }
    // Descendants : un niveau par passage, jusqu'à stabilité.
    loop {
        let n = conn
            .execute(
                "UPDATE agents SET station_id =
                   (SELECT p.station_id FROM agents p WHERE p.id = agents.parent_agent_id)
                 WHERE station_id IS NULL
                   AND (SELECT p.station_id FROM agents p WHERE p.id = agents.parent_agent_id) IS NOT NULL",
                [],
            )
            .map_err(db_err)?;
        if n == 0 {
            break;
        }
    }
    // Reste (cycle de parents) : on coupe le lien parent d'un seul agent (le
    // plus petit id) puis on relance ; il devient racine, les autres suivent.
    let first: Option<i64> = conn
        .query_row(
            "SELECT MIN(id) FROM agents WHERE station_id IS NULL",
            [],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    if let Some(id) = first {
        conn.execute(
            "UPDATE agents SET parent_agent_id = NULL WHERE id = ?1",
            [id],
        )
        .map_err(db_err)?;
        return migrate(conn, created);
    }
    // Clôturée = tous ses agents ont fini leur session (aucune date connue :
    // on prend l'instant de la migration).
    for &sid in created.iter() {
        conn.execute(
            "UPDATE stations SET ended_at = ?2 WHERE id = ?1
               AND NOT EXISTS (SELECT 1 FROM agents WHERE station_id = ?1
                               AND COALESCE(session_state, '') != ?3)",
            params![sid, now_secs(), crate::resume::EXITED],
        )
        .map_err(db_err)?;
    }
    Ok(())
}

/// Station du projet avec ses agents et son coût, pour la sidebar.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StationRow {
    #[serde(flatten)]
    pub station: Station,
    pub agent_ids: Vec<i64>,
    pub cost_usd: f64,
}

pub(crate) fn list_rows(conn: &Connection, project_id: i64) -> Result<Vec<StationRow>, String> {
    let stations: Vec<Station> = {
        let mut st = conn
            .prepare(&format!(
                "SELECT {COLS} FROM stations WHERE project_id = ?1 ORDER BY created_at, id"
            ))
            .map_err(db_err)?;
        st.query_map([project_id], from_row)
            .map_err(db_err)?
            .collect::<Result<_, _>>()
            .map_err(db_err)?
    };
    let agents = crate::agents::list(conn, project_id)?;
    let mut ids: std::collections::HashMap<i64, Vec<i64>> = Default::default();
    {
        let mut st = conn
            .prepare("SELECT id, station_id FROM agents WHERE project_id = ?1 AND station_id IS NOT NULL")
            .map_err(db_err)?;
        let rows = st
            .query_map([project_id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            })
            .map_err(db_err)?;
        for row in rows {
            let (a, s) = row.map_err(db_err)?;
            ids.entry(s).or_default().push(a);
        }
    }
    Ok(stations
        .into_iter()
        .map(|station| {
            let agent_ids = ids.remove(&station.id).unwrap_or_default();
            let cost_usd = agents
                .iter()
                .filter(|a| agent_ids.contains(&a.id))
                .map(|a| crate::history::agent_cost(conn, a))
                .sum();
            StationRow {
                station,
                agent_ids,
                cost_usd,
            }
        })
        .collect())
}

#[tauri::command]
pub async fn stations_list(
    app: tauri::AppHandle,
    project_id: i64,
) -> Result<Vec<StationRow>, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        list_rows(&conn, project_id)
    })
    .await
}

#[tauri::command]
pub async fn station_archive(app: tauri::AppHandle, id: i64) -> Result<Station, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        archive(&conn, id)
    })
    .await
}

#[tauri::command]
pub async fn station_restore(app: tauri::AppHandle, id: i64) -> Result<Station, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        restore(&conn, id)
    })
    .await
}

/// Change le preset d'une station : vaut pour ses prochains agents.
#[tauri::command]
pub async fn station_set_preset(
    app: tauri::AppHandle,
    id: i64,
    preset_id: String,
) -> Result<Station, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        set_preset(&conn, id, &preset_id)
    })
    .await
}

/// Réglages saisis dans la modale « Nouvelle station ».
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StationInput {
    pub name: String,
    pub preset_id: String,
    pub cli: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    pub skills: Vec<String>,
    pub budget_usd: Option<f64>,
}

/// Code d'erreur stable : l'interface le traduit.
pub const ERR_NAME_TAKEN: &str = "station_name_taken";
pub const ERR_NAME_EMPTY: &str = "station_name_empty";

/// Preset de base du catalogue avec les réglages de la modale par-dessus (copie figée).
fn build_toml(i: &StationInput) -> Result<String, String> {
    let mut p = preset::get(&i.preset_id)
        .ok_or_else(|| format!("preset inconnu : {}", i.preset_id))?
        .clone();
    if let Some(c) = i.cli.as_deref().filter(|c| !c.is_empty()) {
        p.cli = Some(c.to_string());
    }
    if let Some(m) = i.model.as_deref().filter(|m| !m.is_empty()) {
        p.model = Some(m.to_string());
    }
    p.skills = i.skills.clone();
    toml::to_string(&p).map_err(|e| e.to_string())
}

fn check_name(
    conn: &Connection,
    project_id: i64,
    name: &str,
    except: Option<i64>,
) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ERR_NAME_EMPTY.into());
    }
    let taken: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM stations WHERE project_id = ?1 AND archived_at IS NULL
               AND lower(name) = lower(?2) AND id != ?3)",
            params![project_id, name, except.unwrap_or(-1)],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    if taken {
        return Err(ERR_NAME_TAKEN.into());
    }
    Ok(name.to_string())
}

/// Crée une station nommée (sans demande : elle arrive à l'envoi).
pub fn create_named(
    conn: &Connection,
    project_id: i64,
    i: &StationInput,
) -> Result<Station, String> {
    let name = check_name(conn, project_id, &i.name, None)?;
    let toml = build_toml(i)?;
    conn.execute(
        "INSERT INTO stations (project_id, preset_id, preset_toml, request, created_at, name, budget_usd)
         VALUES (?1, ?2, ?3, '', ?4, ?5, ?6)",
        params![project_id, i.preset_id, toml, now_secs(), name, i.budget_usd],
    )
    .map_err(db_err)?;
    get(conn, conn.last_insert_rowid())
}

/// Nom de la station créée avec chaque projet.
pub const DEFAULT_NAME: &str = "Par défaut";

/// Crée la station « Par défaut » du projet si elle manque ; idempotent.
pub fn ensure_default(conn: &Connection, project_id: i64) -> Result<(), String> {
    let has: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM stations WHERE project_id = ?1 AND name = ?2)",
            params![project_id, DEFAULT_NAME],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    if has {
        return Ok(());
    }
    create_named(
        conn,
        project_id,
        &StationInput {
            name: DEFAULT_NAME.into(),
            preset_id: preset::default_preset().id.clone(),
            cli: None,
            model: None,
            skills: Vec::new(),
            budget_usd: None,
        },
    )
    .map(|_| ())
}

/// Édition : le preset et les réglages valent pour les prochains agents.
pub fn update_named(conn: &Connection, id: i64, i: &StationInput) -> Result<Station, String> {
    let st = get(conn, id)?;
    let name = check_name(conn, st.project_id, &i.name, Some(id))?;
    let toml = build_toml(i)?;
    conn.execute(
        "UPDATE stations SET name = ?1, preset_id = ?2, preset_toml = ?3, budget_usd = ?4 WHERE id = ?5",
        params![name, i.preset_id, toml, i.budget_usd, id],
    )
    .map_err(db_err)?;
    get(conn, id)
}

#[tauri::command]
pub async fn station_create(
    app: tauri::AppHandle,
    project_id: i64,
    input: StationInput,
) -> Result<Station, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        create_named(&conn, project_id, &input)
    })
    .await
}

#[tauri::command]
pub async fn station_update(
    app: tauri::AppHandle,
    id: i64,
    input: StationInput,
) -> Result<Station, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        update_named(&conn, id, &input)
    })
    .await
}

/// Lit une station (édition : préremplit la modale).
#[tauri::command]
pub async fn station_get(app: tauri::AppHandle, id: i64) -> Result<Station, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        get(&conn, id)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::projects::init(&c).unwrap();
        crate::agents::init(&c).unwrap();
        crate::bestof::init(&c).unwrap();
        c.execute(
            "INSERT INTO projects (id, name, path, added_at) VALUES (1, 'p', '/p', 0)",
            [],
        )
        .unwrap();
        c
    }

    fn agent(c: &Connection, id: i64, parent: Option<i64>, group: Option<i64>) {
        c.execute(
            "INSERT INTO agents (id, project_id, name, branch, base_branch, worktree_path, created_at, parent_agent_id, bestof_group)
             VALUES (?1, 1, ?2, 'b', 'main', '/w', ?3, ?4, ?5)",
            params![id, format!("a{id}"), 100 + id, parent, group],
        )
        .unwrap();
    }

    fn sid(c: &Connection, id: i64) -> Option<i64> {
        c.query_row("SELECT station_id FROM agents WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .unwrap()
    }

    #[test]
    fn migration_orchestrateur_enfants_et_bestof_idempotente() {
        let c = setup();
        c.execute(
            "INSERT INTO bestof_groups (id, project_id, task, created_at) VALUES (7, 1, 't', 1)",
            [],
        )
        .unwrap();
        agent(&c, 1, None, None); // orchestrateur
        agent(&c, 2, Some(1), None); // enfant
        agent(&c, 3, Some(2), None); // petit-enfant
        agent(&c, 4, None, Some(7)); // candidat best-of
        agent(&c, 5, None, Some(7)); // candidat best-of
        agent(&c, 6, Some(99), None); // parent supprimé
        init(&c).unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM stations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 4);
        assert_eq!(sid(&c, 1), sid(&c, 2));
        assert_eq!(sid(&c, 1), sid(&c, 3));
        assert_ne!(sid(&c, 4), sid(&c, 5));
        assert_ne!(sid(&c, 6), sid(&c, 1));
        let s = get(&c, sid(&c, 4).unwrap()).unwrap();
        assert_eq!(
            (s.preset_id.as_str(), s.bestof_group, s.request.as_str()),
            ("legacy", Some(7), "a4")
        );
        assert_eq!(s.created_at, 104);
        let before: Vec<Option<i64>> = (1..=6).map(|i| sid(&c, i)).collect();
        init(&c).unwrap();
        init(&c).unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM stations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 4);
        assert_eq!(before, (1..=6).map(|i| sid(&c, i)).collect::<Vec<_>>());
    }

    #[test]
    fn archive_restore_et_preset_modifiable() {
        let c = setup();
        init(&c).unwrap();
        let s = create(&c, 1, "legacy", LEGACY_TOML, "demande", None).unwrap();
        assert!(s.archived_at.is_none());
        assert!(archive(&c, s.id).unwrap().archived_at.is_some());
        assert!(restore(&c, s.id).unwrap().archived_at.is_none());
        let s = set_preset(&c, s.id, preset::default_preset().id.as_str()).unwrap();
        assert_eq!(s.preset_id, preset::default_preset().id);
        assert!(preset::parse(&s.preset_toml).is_ok());
        assert!(set_preset(&c, s.id, "nope").is_err());
        assert!(set_preset(&c, 999, preset::default_preset().id.as_str()).is_err());
    }

    #[test]
    fn migration_cloture_selon_session_et_cycle() {
        let c = setup();
        agent(&c, 1, None, None);
        agent(&c, 2, Some(1), None);
        agent(&c, 3, None, None);
        agent(&c, 4, Some(5), None); // cycle 4 <-> 5
        agent(&c, 5, Some(4), None);
        for id in [1, 2] {
            c.execute(
                "UPDATE agents SET session_state = ?2 WHERE id = ?1",
                params![id, crate::resume::EXITED],
            )
            .unwrap();
        }
        init(&c).unwrap();
        let ended = |a: i64| -> Option<i64> {
            c.query_row(
                "SELECT s.ended_at FROM stations s JOIN agents a ON a.station_id = s.id WHERE a.id = ?1",
                [a],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert!(ended(1).is_some());
        assert!(ended(3).is_none());
        assert!(ended(4).is_none());
        assert!(sid(&c, 4).is_some() && sid(&c, 5).is_some());
        assert_eq!(sid(&c, 4), sid(&c, 5));
    }

    #[test]
    fn nom_en_double_refuse_et_edition() {
        let c = setup();
        init(&c).unwrap();
        let i = |n: &str| StationInput {
            name: n.into(),
            preset_id: "ponytail".into(),
            cli: Some("codex".into()),
            model: None,
            skills: vec!["rtk".into()],
            budget_usd: Some(2.0),
        };
        let a = create_named(&c, 1, &i("Alpha")).unwrap();
        assert!(a.preset_toml.contains("codex"));
        assert_eq!(
            create_named(&c, 1, &i(" alpha ")).unwrap_err(),
            ERR_NAME_TAKEN
        );
        assert_eq!(create_named(&c, 1, &i("  ")).unwrap_err(), ERR_NAME_EMPTY);
        let b = create_named(&c, 1, &i("Beta")).unwrap();
        assert_eq!(
            update_named(&c, b.id, &i("ALPHA")).unwrap_err(),
            ERR_NAME_TAKEN
        );
        let mut e = i("Beta");
        e.preset_id = "lean".into();
        let b2 = update_named(&c, b.id, &e).unwrap();
        assert_eq!(b2.preset_id, "lean");
    }
}
