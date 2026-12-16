//! Stations isolées : caches, ports et fichiers temporaires rangés par projet.
//!
//! Disque : `<app_data>/stations/<projet>/{cache,tmp,data}` et
//! `<app_data>/shared/` pour les caches dédupliqués entre projets.
//! Les variables des CLI d'agents (dossier de config de Claude Code, etc.)
//! ne sont jamais touchées : sinon elles perdraient leur connexion.

use crate::projects::{self, Db};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use tauri::Manager;

/// Premier port du premier bloc.
pub const START_PORT: u16 = 41000;
/// Taille du bloc de ports d'un projet.
pub const BLOCK: u16 = 20;
/// Ports par agent (un sous-bloc). Le sous-bloc 0 sert au terminal du projet.
pub const AGENT_PORTS: u16 = 4;
/// Nombre maximal d'agents (le bloc de 20 ports compte 5 sous-blocs).
pub const MAX_AGENTS_CAP: u32 = (BLOCK / AGENT_PORTS - 1) as u32;
const LAST_PORT: u32 = 65000;

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CacheMode {
    Isolated,
    Shared,
    Off,
}

impl CacheMode {
    fn code(self) -> &'static str {
        match self {
            CacheMode::Isolated => "isolated",
            CacheMode::Shared => "shared",
            CacheMode::Off => "off",
        }
    }
}

/// Mode par famille de cache.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Modes {
    /// npm, pnpm, yarn.
    pub node: CacheMode,
    /// pip, uv.
    pub python: CacheMode,
    /// HF_HOME, TORCH_HOME.
    pub models: CacheMode,
    /// XDG_CACHE_HOME.
    pub xdg: CacheMode,
    /// TMP, TEMP.
    pub tmp: CacheMode,
}

impl Default for Modes {
    fn default() -> Self {
        Modes {
            node: CacheMode::Shared,
            python: CacheMode::Shared,
            models: CacheMode::Shared,
            xdg: CacheMode::Isolated,
            tmp: CacheMode::Isolated,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModesPatch {
    pub node: Option<CacheMode>,
    pub python: Option<CacheMode>,
    pub models: Option<CacheMode>,
    pub xdg: Option<CacheMode>,
    pub tmp: Option<CacheMode>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct StationSettings {
    pub isolation: bool,
    pub modes: Modes,
    pub max_agents: u32,
    /// Premier port du bloc du projet ; attribué une fois puis mémorisé.
    pub base_port: Option<u16>,
    /// Budget en dollars par agent du projet (vide : aucun).
    pub agent_budget_usd: Option<f64>,
    /// Budget en dollars par jour pour tout le projet (vide : aucun).
    pub day_budget_usd: Option<f64>,
    /// Que faire à 100 % : alerter seulement ou arrêter l'agent.
    pub budget_mode: crate::budget::BudgetMode,
    /// Préréglage d'autonomie des agents du projet.
    pub autonomy: crate::profiles::Autonomy,
    /// Faire confiance au dépôt pour les CLI : l'écran de confiance des
    /// worktrees est accepté par l'app (désactivé par défaut).
    pub trust_repo: bool,
    /// « Spec d'abord » : une demande moyenne ou grosse passe par une spec
    /// validée avant tout code (désactivé par défaut).
    pub spec_first: bool,
    /// « Qualité visuelle » : `None` = défaut selon le type de projet.
    pub visual_quality: Option<bool>,
    /// Dernier preset choisi pour le projet (`None` : le défaut du catalogue).
    pub preset: Option<String>,
}

impl Default for StationSettings {
    fn default() -> Self {
        StationSettings {
            isolation: true,
            modes: Modes::default(),
            max_agents: MAX_AGENTS_CAP,
            base_port: None,
            agent_budget_usd: None,
            day_budget_usd: None,
            budget_mode: crate::budget::BudgetMode::Warn,
            autonomy: crate::profiles::Autonomy::default(),
            trust_repo: false,
            spec_first: false,
            visual_quality: None,
            preset: None,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SettingsPatch {
    pub isolation: Option<bool>,
    pub modes: Option<ModesPatch>,
    pub max_agents: Option<u32>,
    pub base_port: Option<u16>,
    /// Un montant nul ou négatif retire le budget.
    pub agent_budget_usd: Option<f64>,
    pub day_budget_usd: Option<f64>,
    pub budget_mode: Option<crate::budget::BudgetMode>,
    pub autonomy: Option<crate::profiles::Autonomy>,
    pub trust_repo: Option<bool>,
    pub spec_first: Option<bool>,
    pub visual_quality: Option<bool>,
    pub preset: Option<String>,
}

/// Une variable injectée. `reason` est un code (`node.shared`, `port`…) que
/// l'interface traduit.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct EnvVar {
    pub name: String,
    pub value: String,
    pub reason: String,
    /// Le dossier doit exister avant le lancement.
    #[serde(skip)]
    pub is_dir: bool,
}

/// À appeler après `projects::init` (clé étrangère vers `projects`).
pub fn init(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS project_settings (
            project_id INTEGER PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
            data TEXT NOT NULL
        )",
        [],
    )
    .map(|_| ())
    .map_err(db_err)
}

pub fn load(conn: &Connection, project_id: i64) -> Result<StationSettings, String> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT data FROM project_settings WHERE project_id = ?1",
            params![project_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_err)?;
    Ok(raw
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default())
}

fn save(conn: &Connection, project_id: i64, s: &StationSettings) -> Result<(), String> {
    let data = serde_json::to_string(s).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO project_settings (project_id, data) VALUES (?1, ?2)
         ON CONFLICT(project_id) DO UPDATE SET data = excluded.data",
        params![project_id, data],
    )
    .map(|_| ())
    .map_err(db_err)
}

fn project_exists(conn: &Connection, project_id: i64) -> Result<(), String> {
    projects::list(conn)?
        .into_iter()
        .find(|p| p.id == project_id)
        .map(|_| ())
        .ok_or_else(|| "Projet introuvable".to_string())
}

/// Premiers ports des blocs des autres projets.
fn other_bases(conn: &Connection, except: i64) -> Result<Vec<u16>, String> {
    let mut stmt = conn
        .prepare("SELECT project_id, data FROM project_settings")
        .map_err(db_err)?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .map_err(db_err)?;
    let mut out = Vec::new();
    for row in rows {
        let (id, data) = row.map_err(db_err)?;
        if id == except {
            continue;
        }
        if let Some(b) = serde_json::from_str::<StationSettings>(&data)
            .ok()
            .and_then(|s| s.base_port)
        {
            out.push(b);
        }
    }
    Ok(out)
}

fn block_is_free(base: u16) -> bool {
    (base..base + BLOCK).all(|p| TcpListener::bind(("127.0.0.1", p)).is_ok())
}

/// Premier port du bloc du projet ; l'attribue (puis le mémorise) au besoin.
pub fn ensure_ports(conn: &Connection, project_id: i64) -> Result<u16, String> {
    project_exists(conn, project_id)?;
    let mut s = load(conn, project_id)?;
    if let Some(b) = s.base_port {
        return Ok(b);
    }
    let mut candidate = other_bases(conn, project_id)?
        .into_iter()
        .max()
        .map_or(u32::from(START_PORT), |m| u32::from(m) + u32::from(BLOCK));
    loop {
        if candidate + u32::from(BLOCK) > LAST_PORT {
            return Err("Plus de bloc de ports libre pour ce projet".to_string());
        }
        let base = candidate as u16;
        if block_is_free(base) {
            s.base_port = Some(base);
            save(conn, project_id, &s)?;
            return Ok(base);
        }
        candidate += u32::from(BLOCK);
    }
}

/// Applique un patch ; `base_port` n'est accepté que libre et sans chevauchement.
pub fn update(
    conn: &Connection,
    project_id: i64,
    patch: &SettingsPatch,
) -> Result<StationSettings, String> {
    project_exists(conn, project_id)?;
    let mut s = load(conn, project_id)?;
    if let Some(v) = patch.isolation {
        s.isolation = v;
    }
    if let Some(m) = &patch.modes {
        let modes = &mut s.modes;
        modes.node = m.node.unwrap_or(modes.node);
        modes.python = m.python.unwrap_or(modes.python);
        modes.models = m.models.unwrap_or(modes.models);
        modes.xdg = m.xdg.unwrap_or(modes.xdg);
        modes.tmp = m.tmp.unwrap_or(modes.tmp);
    }
    if let Some(n) = patch.max_agents {
        if !(1..=MAX_AGENTS_CAP).contains(&n) {
            return Err(format!(
                "Le nombre maximal d'agents doit être compris entre 1 et {MAX_AGENTS_CAP}"
            ));
        }
        s.max_agents = n;
    }
    let budget = |v: f64| (v.is_finite() && v > 0.0).then_some(v);
    if let Some(v) = patch.agent_budget_usd {
        s.agent_budget_usd = budget(v);
    }
    if let Some(v) = patch.day_budget_usd {
        s.day_budget_usd = budget(v);
    }
    if let Some(m) = patch.budget_mode {
        s.budget_mode = m;
    }
    if let Some(a) = patch.autonomy {
        let ceiling = crate::vault::load(conn, project_id)?.max_autonomy;
        if crate::vault::autonomy_exceeds(a, ceiling) {
            return Err(
                "Ce préréglage dépasse l'autonomie maximale autorisée par les règles du projet (section Coffre)"
                    .to_string(),
            );
        }
        s.autonomy = a;
    }
    if let Some(v) = patch.trust_repo {
        s.trust_repo = v;
    }
    if let Some(v) = patch.spec_first {
        s.spec_first = v;
    }
    if let Some(v) = patch.visual_quality {
        s.visual_quality = Some(v);
    }
    if let Some(id) = &patch.preset {
        // Chaîne vide : retour au défaut.
        if id.is_empty() {
            s.preset = None;
        } else if crate::stations::preset::get(id).is_some_and(crate::stations::preset::selectable)
        {
            s.preset = Some(id.clone());
        } else {
            return Err(format!("Preset inconnu : {id}"));
        }
    }
    // « Autonome » n'existe qu'avec l'isolation de station.
    if s.autonomy == crate::profiles::Autonomy::Autonomous && !s.isolation {
        if patch.autonomy.is_some() {
            return Err(
                "Le préréglage Autonome exige l'isolation de station du projet".to_string(),
            );
        }
        s.autonomy = crate::profiles::Autonomy::Balanced;
    }
    if let Some(b) = patch.base_port
        && s.base_port != Some(b)
    {
        if b < 1024 || u32::from(b) + u32::from(BLOCK) > LAST_PORT {
            return Err("Port de départ hors limites (1024 à 64980)".to_string());
        }
        let overlap = other_bases(conn, project_id)?
            .into_iter()
            .any(|o| b < o + BLOCK && o < b + BLOCK);
        if overlap {
            return Err("Ce bloc de ports chevauche celui d'un autre projet".to_string());
        }
        if !block_is_free(b) {
            return Err("Certains ports de ce bloc sont déjà utilisés".to_string());
        }
        s.base_port = Some(b);
    }
    save(conn, project_id, &s)?;
    Ok(s)
}

/// Réglages du projet, avec le bloc de ports attribué.
pub fn get_settings(conn: &Connection, project_id: i64) -> Result<StationSettings, String> {
    ensure_ports(conn, project_id)?;
    load(conn, project_id)
}

/// Refuse la création d'un agent au-delà de `max_agents`.
///
/// Règle (M8.3) : seuls comptent les agents dont une session est en cours
/// (`session_state = running`). Un agent terminé, interrompu, jamais lancé ou
/// un relecteur en attente/annulé garde son worktree mais libère sa place.
pub fn check_agent_limit(conn: &Connection, project_id: i64) -> Result<(), String> {
    let s = load(conn, project_id)?;
    let count = crate::resume::running_count(conn, project_id)?;
    if count >= s.max_agents {
        return Err(format!(
            "Limite atteinte : ce projet autorise {} agent(s) (réglage « Agents max » de la station)",
            s.max_agents
        ));
    }
    Ok(())
}

pub fn station_dir(root: &Path, project_id: i64) -> PathBuf {
    root.join("stations").join(project_id.to_string())
}

fn cache_root(mode: CacheMode, station: &Path, shared: &Path) -> Option<PathBuf> {
    match mode {
        CacheMode::Isolated => Some(station.join("cache")),
        CacheMode::Shared => Some(shared.to_path_buf()),
        CacheMode::Off => None,
    }
}

/// Variables à injecter dans un terminal du projet (ou de l'agent). Liste
/// vide si l'isolation est désactivée. N'écrit que les ports (une fois).
pub fn station_env(
    conn: &Connection,
    root: &Path,
    project_id: i64,
    agent_id: Option<i64>,
) -> Result<Vec<EnvVar>, String> {
    let s = load(conn, project_id)?;
    let project = projects::list(conn)?
        .into_iter()
        .find(|p| p.id == project_id)
        .ok_or("Projet introuvable")?;
    if !s.isolation {
        return Ok(Vec::new());
    }
    let agent = match agent_id {
        Some(aid) => {
            let list = crate::agents::list(conn, project_id)?;
            let rank = list
                .iter()
                .position(|a| a.id == aid)
                .ok_or("Agent introuvable pour ce projet")?;
            Some((list[rank].name.clone(), rank as u16))
        }
        None => None,
    };
    let base = ensure_ports(conn, project_id)?;
    let station = station_dir(root, project_id);
    let shared = root.join("shared");
    let mut out: Vec<EnvVar> = Vec::new();

    let mut family = |code: &str, mode: CacheMode, vars: &[(&str, &str)]| {
        let Some(dir) = cache_root(mode, &station, &shared) else {
            return;
        };
        for (name, sub) in vars {
            out.push(EnvVar {
                name: (*name).to_string(),
                value: dir.join(sub).to_string_lossy().into_owned(),
                reason: format!("{code}.{}", mode.code()),
                is_dir: true,
            });
        }
    };
    family(
        "node",
        s.modes.node,
        &[
            ("npm_config_cache", "npm"),
            ("npm_config_store_dir", "pnpm-store"),
            ("YARN_CACHE_FOLDER", "yarn"),
        ],
    );
    family(
        "python",
        s.modes.python,
        &[("PIP_CACHE_DIR", "pip"), ("UV_CACHE_DIR", "uv")],
    );
    family(
        "models",
        s.modes.models,
        &[("HF_HOME", "huggingface"), ("TORCH_HOME", "torch")],
    );
    family("xdg", s.modes.xdg, &[("XDG_CACHE_HOME", "xdg")]);

    let tmp = match s.modes.tmp {
        CacheMode::Isolated => Some(station.join("tmp")),
        CacheMode::Shared => Some(shared.join("tmp")),
        CacheMode::Off => None,
    };
    if let Some(dir) = tmp {
        for name in ["TMP", "TEMP"] {
            out.push(EnvVar {
                name: name.to_string(),
                value: dir.to_string_lossy().into_owned(),
                reason: format!("tmp.{}", s.modes.tmp.code()),
                is_dir: true,
            });
        }
    }

    let slot = match &agent {
        Some((_, rank)) => 1 + rank % (BLOCK / AGENT_PORTS - 1),
        None => 0,
    };
    let first = base + slot * AGENT_PORTS;
    let ports: Vec<String> = (first..first + AGENT_PORTS)
        .map(|p| p.to_string())
        .collect();
    let plain = |name: &str, value: String, reason: &str| EnvVar {
        name: name.to_string(),
        value,
        reason: reason.to_string(),
        is_dir: false,
    };
    out.push(plain("PORT", first.to_string(), "port"));
    out.push(plain("PSAS_PORTS", ports.join(","), "ports"));
    out.push(plain("PSAS_PROJECT", project.name, "project"));
    if let Some((name, _)) = agent {
        out.push(plain("PSAS_AGENT", name, "agent"));
    }
    Ok(out)
}

/// Comme `station_env`, avec création des dossiers ; prêt pour un PTY.
pub fn prepare_env(
    conn: &Connection,
    root: &Path,
    project_id: i64,
    agent_id: Option<i64>,
) -> Result<Vec<(String, String)>, String> {
    let vars = station_env(conn, root, project_id, agent_id)?;
    if vars.is_empty() {
        return Ok(Vec::new());
    }
    let station = station_dir(root, project_id);
    let mk = |p: &Path| {
        std::fs::create_dir_all(p).map_err(|e| format!("Création du dossier {} : {e}", p.display()))
    };
    for d in ["cache", "tmp", "data"] {
        mk(&station.join(d))?;
    }
    mk(&root.join("shared"))?;
    for v in vars.iter().filter(|v| v.is_dir) {
        mk(Path::new(&v.value))?;
    }
    Ok(vars.into_iter().map(|v| (v.name, v.value)).collect())
}

fn app_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path().app_data_dir().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_project_settings(
    app: tauri::AppHandle,
    project_id: i64,
) -> Result<StationSettings, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        get_settings(&conn, project_id)
    })
    .await
}

#[tauri::command]
pub async fn update_project_settings(
    app: tauri::AppHandle,
    project_id: i64,
    patch: SettingsPatch,
) -> Result<StationSettings, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        update(&conn, project_id, &patch)?;
        get_settings(&conn, project_id)
    })
    .await
}

#[tauri::command]
pub async fn get_station_env(
    app: tauri::AppHandle,
    project_id: i64,
    agent_id: Option<i64>,
) -> Result<Vec<EnvVar>, String> {
    let root = app_root(&app)?;
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        station_env(&conn, &root, project_id, agent_id)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(n: usize) -> (Connection, Vec<i64>) {
        let c = Connection::open_in_memory().unwrap();
        projects::init(&c).unwrap();
        crate::agents::init(&c).unwrap();
        init(&c).unwrap();
        let base = std::env::temp_dir().join(format!("psas-station-{}", std::process::id()));
        let mut ids = Vec::new();
        for i in 0..n {
            let d = base.join(format!("p{i}"));
            std::fs::create_dir_all(&d).unwrap();
            ids.push(projects::add(&c, &d.to_string_lossy()).unwrap().id);
        }
        (c, ids)
    }

    fn get<'a>(v: &'a [EnvVar], name: &str) -> Option<&'a EnvVar> {
        v.iter().find(|e| e.name == name)
    }

    #[test]
    fn preset_inconnu_ou_cache_refuse_et_vide_efface() {
        let (c, ids) = setup(1);
        let patch = |id: &str| SettingsPatch {
            preset: Some(id.to_string()),
            ..Default::default()
        };
        assert!(update(&c, ids[0], &patch("nope")).is_err());
        assert!(update(&c, ids[0], &patch("baseline")).is_err());
        update(&c, ids[0], &patch("lean")).unwrap();
        assert_eq!(load(&c, ids[0]).unwrap().preset.as_deref(), Some("lean"));
        update(&c, ids[0], &patch("")).unwrap();
        assert_eq!(load(&c, ids[0]).unwrap().preset, None);
    }

    #[test]
    fn confiance_du_depot_desactivee_par_defaut_et_par_projet() {
        let (c, ids) = setup(2);
        assert!(!load(&c, ids[0]).unwrap().trust_repo);
        let patch = SettingsPatch {
            trust_repo: Some(true),
            ..Default::default()
        };
        assert!(update(&c, ids[0], &patch).unwrap().trust_repo);
        assert!(load(&c, ids[0]).unwrap().trust_repo);
        // L'autre projet n'est pas touché, et un patch vide garde le réglage.
        assert!(!load(&c, ids[1]).unwrap().trust_repo);
        assert!(
            update(&c, ids[0], &SettingsPatch::default())
                .unwrap()
                .trust_repo
        );
        let off = SettingsPatch {
            trust_repo: Some(false),
            ..Default::default()
        };
        assert!(!update(&c, ids[0], &off).unwrap().trust_repo);
    }

    #[test]
    fn env_par_defaut() {
        let (c, ids) = setup(1);
        let root = PathBuf::from("R");
        let v = station_env(&c, &root, ids[0], None).unwrap();
        let names: Vec<&str> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "npm_config_cache",
                "npm_config_store_dir",
                "YARN_CACHE_FOLDER",
                "PIP_CACHE_DIR",
                "UV_CACHE_DIR",
                "HF_HOME",
                "TORCH_HOME",
                "XDG_CACHE_HOME",
                "TMP",
                "TEMP",
                "PORT",
                "PSAS_PORTS",
                "PSAS_PROJECT"
            ]
        );
        let npm = get(&v, "npm_config_cache").unwrap();
        assert!(Path::new(&npm.value).starts_with(root.join("shared")));
        assert_eq!(npm.reason, "node.shared");
        let tmp = get(&v, "TMP").unwrap();
        assert!(Path::new(&tmp.value).starts_with(station_dir(&root, ids[0]).join("tmp")));
        assert_eq!(tmp.reason, "tmp.isolated");
        let xdg = get(&v, "XDG_CACHE_HOME").unwrap();
        assert!(Path::new(&xdg.value).starts_with(station_dir(&root, ids[0]).join("cache")));
        // Ne touche jamais aux variables des CLI.
        assert!(
            v.iter()
                .all(|e| !e.name.contains("CLAUDE") && !e.name.contains("CODEX"))
        );
    }

    #[test]
    fn env_selon_les_modes() {
        let (c, ids) = setup(1);
        let root = PathBuf::from("R");
        let patch = SettingsPatch {
            modes: Some(ModesPatch {
                node: Some(CacheMode::Isolated),
                python: Some(CacheMode::Off),
                tmp: Some(CacheMode::Off),
                ..Default::default()
            }),
            ..Default::default()
        };
        update(&c, ids[0], &patch).unwrap();
        let v = station_env(&c, &root, ids[0], None).unwrap();
        let npm = get(&v, "npm_config_cache").unwrap();
        assert!(Path::new(&npm.value).starts_with(station_dir(&root, ids[0]).join("cache")));
        assert_eq!(npm.reason, "node.isolated");
        assert!(get(&v, "PIP_CACHE_DIR").is_none());
        assert!(get(&v, "UV_CACHE_DIR").is_none());
        assert!(get(&v, "TMP").is_none());
        assert!(get(&v, "HF_HOME").is_some());
    }

    #[test]
    fn isolation_desactivee_ne_injecte_rien() {
        let (c, ids) = setup(1);
        let patch = SettingsPatch {
            isolation: Some(false),
            ..Default::default()
        };
        update(&c, ids[0], &patch).unwrap();
        assert!(
            station_env(&c, Path::new("R"), ids[0], None)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn autonome_exige_l_isolation() {
        use crate::profiles::Autonomy;
        let (c, ids) = setup(1);
        let auto = |a, iso| SettingsPatch {
            autonomy: Some(a),
            isolation: iso,
            ..Default::default()
        };
        assert_eq!(load(&c, ids[0]).unwrap().autonomy, Autonomy::Balanced);
        let s = update(&c, ids[0], &auto(Autonomy::Autonomous, None)).unwrap();
        assert_eq!(s.autonomy, Autonomy::Autonomous);
        // Couper l'isolation ramène l'autonomie à Équilibré.
        let s = update(&c, ids[0], &auto(Autonomy::Autonomous, Some(false)));
        assert!(s.is_err());
        let patch = SettingsPatch {
            isolation: Some(false),
            ..Default::default()
        };
        assert_eq!(
            update(&c, ids[0], &patch).unwrap().autonomy,
            Autonomy::Balanced
        );
        assert!(update(&c, ids[0], &auto(Autonomy::Autonomous, None)).is_err());
    }

    #[test]
    fn ports_sans_chevauchement_et_memorises() {
        let (c, ids) = setup(2);
        let a = ensure_ports(&c, ids[0]).unwrap();
        // Occupe le début du bloc suivant : il doit être sauté.
        let _held = TcpListener::bind(("127.0.0.1", a + BLOCK)).ok();
        let b = ensure_ports(&c, ids[1]).unwrap();
        assert!(a >= START_PORT);
        assert!(b >= a + BLOCK, "{a} {b}");
        assert_ne!(b, a + BLOCK, "bloc occupé non évité");
        assert_eq!(ensure_ports(&c, ids[0]).unwrap(), a);
        assert_eq!(get_settings(&c, ids[1]).unwrap().base_port, Some(b));
    }

    #[test]
    fn ports_de_chaque_agent() {
        let (c, ids) = setup(1);
        let base = ensure_ports(&c, ids[0]).unwrap();
        let mk = |n: &str| {
            c.execute(
                "INSERT INTO agents (project_id, name, cli_id, branch, base_branch, worktree_path, created_at)
                 VALUES (?1, ?2, NULL, 'b', 'm', 'w', 0)",
                params![ids[0], n],
            )
            .unwrap();
            c.last_insert_rowid()
        };
        let a1 = mk("un");
        let a2 = mk("deux");
        let root = Path::new("R");
        let p0 = station_env(&c, root, ids[0], None).unwrap();
        let p1 = station_env(&c, root, ids[0], Some(a1)).unwrap();
        let p2 = station_env(&c, root, ids[0], Some(a2)).unwrap();
        assert_eq!(get(&p0, "PORT").unwrap().value, base.to_string());
        assert_eq!(get(&p1, "PORT").unwrap().value, (base + 4).to_string());
        assert_eq!(get(&p2, "PORT").unwrap().value, (base + 8).to_string());
        assert_eq!(
            get(&p1, "PSAS_PORTS").unwrap().value,
            format!("{},{},{},{}", base + 4, base + 5, base + 6, base + 7)
        );
        assert_eq!(get(&p2, "PSAS_AGENT").unwrap().value, "deux");
        assert!(get(&p0, "PSAS_AGENT").is_none());
    }

    #[test]
    fn limite_max_agents() {
        let (c, ids) = setup(1);
        let patch = SettingsPatch {
            max_agents: Some(1),
            ..Default::default()
        };
        update(&c, ids[0], &patch).unwrap();
        check_agent_limit(&c, ids[0]).unwrap();
        c.execute(
            "INSERT INTO agents (project_id, name, cli_id, branch, base_branch, worktree_path, created_at)
             VALUES (?1, 'x', NULL, 'b', 'm', 'w', 0)",
            params![ids[0]],
        )
        .unwrap();
        // Jamais lancé : ne compte pas.
        check_agent_limit(&c, ids[0]).unwrap();
        c.execute("UPDATE agents SET session_state = 'running'", [])
            .unwrap();
        let err = check_agent_limit(&c, ids[0]).unwrap_err();
        assert!(err.contains("Limite atteinte"), "{err}");
        let bad = SettingsPatch {
            max_agents: Some(0),
            ..Default::default()
        };
        assert!(update(&c, ids[0], &bad).is_err());
    }

    #[test]
    fn prepare_cree_les_dossiers() {
        let (c, ids) = setup(1);
        let root = std::env::temp_dir().join(format!("psas-prep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let env = prepare_env(&c, &root, ids[0], None).unwrap();
        let st = station_dir(&root, ids[0]);
        for d in ["cache", "tmp", "data"] {
            assert!(st.join(d).is_dir());
        }
        let tmp = env.iter().find(|(n, _)| n == "TEMP").unwrap();
        assert!(Path::new(&tmp.1).is_dir());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn suppression_du_projet_efface_les_reglages() {
        let (c, ids) = setup(1);
        c.pragma_update(None, "foreign_keys", true).unwrap();
        ensure_ports(&c, ids[0]).unwrap();
        projects::remove(&c, ids[0]).unwrap();
        assert!(other_bases(&c, -1).unwrap().is_empty());
    }
}
