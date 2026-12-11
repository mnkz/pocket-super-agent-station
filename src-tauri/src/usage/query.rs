use super::Owner;
use super::paths::Resolver;
use super::pricing;
use super::store::db_err;
use crate::projects::Db;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use tauri::Manager;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Filter {
    pub project_id: Option<i64>,
    pub agent_id: Option<i64>,
    /// Millisecondes depuis l'epoch.
    pub since: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    /// Somme des coûts des modèles connus.
    pub cost_usd: f64,
    /// Vrai si des tokens d'un modèle sans prix connu ne sont pas chiffrés.
    pub cost_partial: bool,
}

impl Totals {
    pub(super) fn add(&mut self, g: &Group) {
        self.input += g.input;
        self.output += g.output;
        self.cache_read += g.cache_read;
        self.cache_write += g.cache_write;
        match pricing::cost(&g.model, g.input, g.output, g.cache_read, g.cache_write) {
            Some(c) => self.cost_usd += c,
            None => self.cost_partial = true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Group {
    pub cli_id: String,
    pub session_id: String,
    pub cwd: String,
    pub model: String,
    pub first_ts: i64,
    pub last_ts: i64,
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
}

/// Événements agrégés par (CLI, session, cwd, modèle) : le rattachement se fait
/// ensuite par cwd, donc reste juste quand agents et projets changent.
pub fn load_groups(conn: &Connection, since: Option<i64>) -> Result<Vec<Group>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT cli_id, cli_session_id, cwd, model, MIN(ts), MAX(ts),
                    SUM(input), SUM(output), SUM(cache_read), SUM(cache_write)
             FROM usage_events WHERE ts >= ?1
             GROUP BY cli_id, cli_session_id, cwd, model",
        )
        .map_err(db_err)?;
    stmt.query_map([since.unwrap_or(0)], |r| {
        Ok(Group {
            cli_id: r.get(0)?,
            session_id: r.get(1)?,
            cwd: r.get(2)?,
            model: r.get(3)?,
            first_ts: r.get(4)?,
            last_ts: r.get(5)?,
            input: r.get(6)?,
            output: r.get(7)?,
            cache_read: r.get(8)?,
            cache_write: r.get(9)?,
        })
    })
    .map_err(db_err)?
    .collect::<Result<_, _>>()
    .map_err(db_err)
}

fn matches(f: &Filter, o: &Owner) -> bool {
    f.agent_id.is_none_or(|a| o.agent_id == Some(a))
        && f.project_id.is_none_or(|p| o.project_id == Some(p))
}

pub(super) struct Attributed<'a> {
    resolver: &'a Resolver,
    cache: HashMap<String, Owner>,
}

impl<'a> Attributed<'a> {
    pub(super) fn new(resolver: &'a Resolver) -> Self {
        Self {
            resolver,
            cache: HashMap::new(),
        }
    }
    pub(super) fn owner(&mut self, cwd: &str) -> Owner {
        *self
            .cache
            .entry(cwd.to_string())
            .or_insert_with(|| self.resolver.owner(cwd))
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelTotals {
    pub cli_id: String,
    pub model: String,
    #[serde(flatten)]
    pub totals: Totals,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    #[serde(flatten)]
    pub totals: Totals,
    pub sessions: usize,
    pub by_model: Vec<ModelTotals>,
}

pub fn summary(groups: &[Group], resolver: &Resolver, f: &Filter) -> Summary {
    let mut at = Attributed::new(resolver);
    let mut totals = Totals::default();
    let mut sessions = HashSet::new();
    let mut models: BTreeMap<(String, String), Totals> = BTreeMap::new();
    for g in groups {
        if !matches(f, &at.owner(&g.cwd)) {
            continue;
        }
        totals.add(g);
        sessions.insert((g.cli_id.clone(), g.session_id.clone()));
        models
            .entry((g.cli_id.clone(), g.model.clone()))
            .or_default()
            .add(g);
    }
    let mut by_model: Vec<ModelTotals> = models
        .into_iter()
        .map(|((cli_id, model), totals)| ModelTotals {
            cli_id,
            model,
            totals,
        })
        .collect();
    by_model.sort_by_key(|m| std::cmp::Reverse(m.totals.input + m.totals.output));
    Summary {
        totals,
        sessions: sessions.len(),
        by_model,
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentUsage {
    /// `None` : consommation du projet hors agents (dossier du projet).
    pub agent_id: Option<i64>,
    pub name: Option<String>,
    #[serde(flatten)]
    pub totals: Totals,
    pub sessions: usize,
}

pub fn by_agent(
    groups: &[Group],
    resolver: &Resolver,
    project_id: i64,
    agents: &[(i64, String)],
) -> Vec<AgentUsage> {
    let mut at = Attributed::new(resolver);
    type Acc = (Totals, HashSet<(String, String)>);
    let mut acc: HashMap<Option<i64>, Acc> = HashMap::new();
    for g in groups {
        let o = at.owner(&g.cwd);
        if o.project_id != Some(project_id) {
            continue;
        }
        let e = acc.entry(o.agent_id).or_default();
        e.0.add(g);
        e.1.insert((g.cli_id.clone(), g.session_id.clone()));
    }
    let mut out: Vec<AgentUsage> = agents
        .iter()
        .map(|(id, name)| (Some(*id), Some(name.clone())))
        .chain([(None, None)])
        .map(|(agent_id, name)| {
            let (totals, s) = acc.remove(&agent_id).unwrap_or_default();
            AgentUsage {
                agent_id,
                name,
                totals,
                sessions: s.len(),
            }
        })
        .collect();
    out.sort_by_key(|a| std::cmp::Reverse(a.totals.input + a.totals.output));
    out
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub cli_id: String,
    pub session_id: String,
    pub cwd: String,
    pub agent_id: Option<i64>,
    pub project_id: Option<i64>,
    pub started_at: i64,
    pub ended_at: i64,
    pub models: Vec<String>,
    #[serde(flatten)]
    pub totals: Totals,
}

pub fn sessions(groups: &[Group], resolver: &Resolver, f: &Filter) -> Vec<SessionInfo> {
    let mut at = Attributed::new(resolver);
    let mut map: HashMap<(String, String), SessionInfo> = HashMap::new();
    for g in groups {
        let o = at.owner(&g.cwd);
        if !matches(f, &o) {
            continue;
        }
        let s = map
            .entry((g.cli_id.clone(), g.session_id.clone()))
            .or_insert_with(|| SessionInfo {
                cli_id: g.cli_id.clone(),
                session_id: g.session_id.clone(),
                cwd: g.cwd.clone(),
                agent_id: o.agent_id,
                project_id: o.project_id,
                started_at: g.first_ts,
                ended_at: g.last_ts,
                models: Vec::new(),
                totals: Totals::default(),
            });
        s.started_at = s.started_at.min(g.first_ts);
        s.ended_at = s.ended_at.max(g.last_ts);
        if !s.models.contains(&g.model) {
            s.models.push(g.model.clone());
        }
        s.totals.add(g);
    }
    let mut v: Vec<SessionInfo> = map.into_values().collect();
    v.sort_by_key(|s| std::cmp::Reverse(s.ended_at));
    v
}

#[cfg(test)]
/// Totaux par CLI depuis `since` (sans rattachement).
pub fn by_cli(groups: &[Group]) -> BTreeMap<String, Totals> {
    let mut m: BTreeMap<String, Totals> = BTreeMap::new();
    for cli in super::SUPPORTED {
        m.entry(cli.to_string()).or_default();
    }
    for g in groups {
        m.entry(g.cli_id.clone()).or_default().add(g);
    }
    m
}

pub(super) fn with_conn<T: Send + 'static>(
    app: tauri::AppHandle,
    f: impl FnOnce(&Connection) -> Result<T, String> + Send + 'static,
) -> impl std::future::Future<Output = Result<T, String>> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        f(&conn)
    })
}

#[tauri::command]
pub async fn usage_summary(
    app: tauri::AppHandle,
    filter: Option<Filter>,
) -> Result<Summary, String> {
    let f = filter.unwrap_or_default();
    with_conn(app, move |c| {
        let groups = load_groups(c, f.since)?;
        Ok(summary(&groups, &Resolver::load(c)?, &f))
    })
    .await
}

#[tauri::command]
pub async fn usage_by_agent(
    app: tauri::AppHandle,
    project_id: i64,
) -> Result<Vec<AgentUsage>, String> {
    with_conn(app, move |c| {
        let groups = load_groups(c, None)?;
        let agents = c
            .prepare("SELECT id, name FROM agents WHERE project_id = ?1")
            .map_err(db_err)?
            .query_map([project_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(by_agent(&groups, &Resolver::load(c)?, project_id, &agents))
    })
    .await
}

#[tauri::command]
pub async fn usage_sessions(
    app: tauri::AppHandle,
    filter: Option<Filter>,
) -> Result<Vec<SessionInfo>, String> {
    let f = filter.unwrap_or_default();
    with_conn(app, move |c| {
        let groups = load_groups(c, f.since)?;
        Ok(sessions(&groups, &Resolver::load(c)?, &f))
    })
    .await
}

#[tauri::command]
pub async fn quota_status(app: tauri::AppHandle) -> Result<Vec<super::quota::QuotaStatus>, String> {
    with_conn(app, move |c| {
        let settings = crate::settings::load(c)?;
        super::quota::status(c, &settings, super::ingest::now_ms())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Vérif réelle : `cargo test real_logs -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_logs() {
        use crate::usage::{ingest, store};
        let home = std::path::PathBuf::from(std::env::var("USERPROFILE").unwrap());
        let db = std::env::temp_dir().join(format!("psas-real-{}.db", std::process::id()));
        let mut conn = Connection::open(&db).unwrap();
        store::init(&conn).unwrap();
        let roots = ingest::Roots::from_home(&home);
        let now = ingest::now_ms();
        let t = std::time::Instant::now();
        let n = ingest::scan(&mut conn, &roots, now - 30 * 86_400_000).unwrap();
        println!("scan 30 j : {n} lignes en {:?}", t.elapsed());
        let t = std::time::Instant::now();
        let again = ingest::scan(&mut conn, &roots, now - 30 * 86_400_000).unwrap();
        println!("rescan : {again} lignes en {:?}", t.elapsed());
        let g = load_groups(&conn, Some(now - 7 * 86_400_000)).unwrap();
        for (cli, t) in by_cli(&g) {
            println!("{cli} 7 j : {t:?}");
        }
        println!(
            "sessions : {}",
            sessions(&g, &Resolver::new(true, [], []), &Filter::default()).len()
        );
        drop(conn);
        let _ = std::fs::remove_file(&db);
    }

    fn g(cwd: &str, sid: &str, model: &str, out: i64) -> Group {
        Group {
            cli_id: "claude".into(),
            session_id: sid.into(),
            cwd: cwd.into(),
            model: model.into(),
            first_ts: 10,
            last_ts: 20,
            input: 100,
            output: out,
            cache_read: 0,
            cache_write: 0,
        }
    }

    fn resolver() -> Resolver {
        Resolver::new(
            true,
            [("C:/wt/a1".to_string(), 5, 1)],
            [("D:/proj".to_string(), 1)],
        )
    }

    #[test]
    fn totaux_par_agent_et_projet() {
        let groups = vec![
            g("c:\\wt\\A1\\src", "s1", "claude-sonnet-4-5", 10),
            g("D:\\proj", "s2", "claude-sonnet-4-5", 20),
            g("D:\\proj\\x", "s2", "modele-inconnu", 30),
            g("E:\\autre", "s3", "claude-sonnet-4-5", 40),
        ];
        let r = resolver();
        let all_p = summary(
            &groups,
            &r,
            &Filter {
                project_id: Some(1),
                ..Default::default()
            },
        );
        assert_eq!((all_p.totals.output, all_p.sessions), (60, 2));
        assert!(all_p.totals.cost_partial);
        assert_eq!(all_p.by_model.len(), 2);
        let ag = summary(
            &groups,
            &r,
            &Filter {
                agent_id: Some(5),
                ..Default::default()
            },
        );
        assert_eq!((ag.totals.output, ag.sessions), (10, 1));
        assert!(!ag.totals.cost_partial && ag.totals.cost_usd > 0.0);
        let by = by_agent(&groups, &r, 1, &[(5, "fix".into())]);
        let find = |id| by.iter().find(|a| a.agent_id == id).unwrap();
        assert_eq!(find(Some(5)).totals.output, 10);
        assert_eq!(find(None).totals.output, 50);
        let ss = sessions(
            &groups,
            &r,
            &Filter {
                project_id: Some(1),
                ..Default::default()
            },
        );
        assert_eq!(ss.len(), 2);
        assert_eq!(
            ss.iter()
                .find(|s| s.session_id == "s2")
                .unwrap()
                .models
                .len(),
            2
        );
    }
}
