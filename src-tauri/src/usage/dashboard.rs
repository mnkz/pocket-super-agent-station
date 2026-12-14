//! Tableau de bord de l'accueil : agrège usage, agents, commits git, disque et
//! quotas en un seul appel. L'agrégation est pure (testée sur données
//! synthétiques) ; la commande ne fait que charger les entrées.

use super::paths::Resolver;
use super::query::{Attributed, Group, Totals, with_conn};
use super::quota::QuotaStatus;
use rusqlite::Connection;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use tauri::Manager;

const DAY_MS: i64 = 86_400_000;

/// Groupe d'événements d'un jour local (indice de jour depuis l'epoch).
pub struct DayGroup {
    pub day: i64,
    pub group: Group,
}

/// Événements depuis `since` (ms), regroupés par jour local, CLI, session,
/// cwd et modèle. `tz_ms` est le décalage local par rapport à UTC.
pub fn load_daily(conn: &Connection, since: i64, tz_ms: i64) -> Result<Vec<DayGroup>, String> {
    let db_err = |e: rusqlite::Error| format!("Base de données : {e}");
    let mut stmt = conn
        .prepare(
            "SELECT (ts + ?2) / 86400000, cli_id, cli_session_id, cwd, model, MIN(ts), MAX(ts),
                    SUM(input), SUM(output), SUM(cache_read), SUM(cache_write)
             FROM usage_events WHERE ts >= ?1
             GROUP BY 1, cli_id, cli_session_id, cwd, model",
        )
        .map_err(db_err)?;
    stmt.query_map([since, tz_ms], |r| {
        Ok(DayGroup {
            day: r.get(0)?,
            group: Group {
                cli_id: r.get(1)?,
                session_id: r.get(2)?,
                cwd: r.get(3)?,
                model: r.get(4)?,
                first_ts: r.get(5)?,
                last_ts: r.get(6)?,
                input: r.get(7)?,
                output: r.get(8)?,
                cache_read: r.get(9)?,
                cache_write: r.get(10)?,
            },
        })
    })
    .map_err(db_err)?
    .collect::<Result<_, _>>()
    .map_err(db_err)
}

fn tokens(t: &Totals) -> i64 {
    t.input + t.output + t.cache_read + t.cache_write
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Slice {
    pub tokens: i64,
    pub cost_usd: f64,
    pub cost_partial: bool,
}

impl From<&Totals> for Slice {
    fn from(t: &Totals) -> Self {
        Slice {
            tokens: tokens(t),
            cost_usd: t.cost_usd,
            cost_partial: t.cost_partial,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliSlice {
    pub cli_id: String,
    #[serde(flatten)]
    pub slice: Slice,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayPoint {
    /// `YYYY-MM-DD` (jour local).
    pub day: String,
    pub tokens: i64,
    pub cost_usd: f64,
    pub by_cli: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TopProject {
    pub project_id: i64,
    pub name: String,
    pub tokens: i64,
    pub cost_usd: f64,
    pub commits: u64,
}

/// Résultat de l'agrégation de l'usage (sans git, disque ni quotas).
#[derive(Debug, Clone, PartialEq)]
pub struct UsageAgg {
    pub period: Slice,
    pub today: Slice,
    pub sessions: usize,
    pub by_cli: Vec<CliSlice>,
    pub daily: Vec<DayPoint>,
    /// Tous les projets avec consommation, triés par tokens décroissants.
    pub by_project: Vec<(i64, Slice)>,
}

/// Jour civil `YYYY-MM-DD` d'un indice de jour depuis l'epoch (Hinnant).
pub fn civil_from_days(z: i64) -> String {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Agrège `rows` sur les `days` derniers jours locaux (aujourd'hui compris).
pub fn aggregate(
    rows: &[DayGroup],
    resolver: &Resolver,
    now_ms: i64,
    tz_ms: i64,
    days: i64,
) -> UsageAgg {
    let today = (now_ms + tz_ms).div_euclid(DAY_MS);
    let first = today - (days - 1);
    let mut at = Attributed::new(resolver);
    let mut period = Totals::default();
    let mut today_t = Totals::default();
    let mut sessions = std::collections::HashSet::new();
    let mut by_cli: BTreeMap<String, Totals> = BTreeMap::new();
    let mut by_project: HashMap<i64, Totals> = HashMap::new();
    let mut per_day: BTreeMap<i64, (Totals, BTreeMap<String, i64>)> =
        (first..=today).map(|d| (d, Default::default())).collect();
    for r in rows.iter().filter(|r| r.day >= first && r.day <= today) {
        let g = &r.group;
        period.add(g);
        if r.day == today {
            today_t.add(g);
        }
        sessions.insert((g.cli_id.clone(), g.session_id.clone()));
        by_cli.entry(g.cli_id.clone()).or_default().add(g);
        if let Some(p) = at.owner(&g.cwd).project_id {
            by_project.entry(p).or_default().add(g);
        }
        if let Some((t, c)) = per_day.get_mut(&r.day) {
            t.add(g);
            *c.entry(g.cli_id.clone()).or_default() +=
                g.input + g.output + g.cache_read + g.cache_write;
        }
    }
    let mut by_cli: Vec<CliSlice> = by_cli
        .iter()
        .map(|(id, t)| CliSlice {
            cli_id: id.clone(),
            slice: t.into(),
        })
        .collect();
    by_cli.sort_by_key(|c| std::cmp::Reverse(c.slice.tokens));
    let mut by_project: Vec<(i64, Slice)> = by_project
        .iter()
        .map(|(id, t)| (*id, Slice::from(t)))
        .collect();
    by_project.sort_by_key(|(id, s)| (std::cmp::Reverse(s.tokens), *id));
    UsageAgg {
        period: (&period).into(),
        today: (&today_t).into(),
        sessions: sessions.len(),
        by_cli,
        daily: per_day
            .into_iter()
            .map(|(d, (t, c))| DayPoint {
                day: civil_from_days(d),
                tokens: tokens(&t),
                cost_usd: t.cost_usd,
                by_cli: c,
            })
            .collect(),
        by_project,
    }
}

/// Les `n` premiers projets par tokens, avec leur nom et leurs commits.
pub fn top_projects(
    by_project: &[(i64, Slice)],
    names: &HashMap<i64, String>,
    commits: &HashMap<i64, u64>,
    n: usize,
) -> Vec<TopProject> {
    by_project
        .iter()
        .filter(|(id, s)| s.tokens > 0 && names.contains_key(id))
        .take(n)
        .map(|(id, s)| TopProject {
            project_id: *id,
            name: names[id].clone(),
            tokens: s.tokens,
            cost_usd: s.cost_usd,
            commits: commits.get(id).copied().unwrap_or(0),
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Commits {
    /// Branche courante des dépôts principaux.
    pub main: u64,
    /// Branches d'agents `psas/*`, comptées à part.
    pub agents: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dashboard {
    pub days: i64,
    pub projects: usize,
    pub agents_total: usize,
    pub agents_running: usize,
    /// Sessions de CLI ayant consommé sur la période.
    pub sessions: usize,
    pub commits: Commits,
    pub period: Slice,
    pub today: Slice,
    pub by_cli: Vec<CliSlice>,
    pub daily: Vec<DayPoint>,
    pub top_projects: Vec<TopProject>,
    /// `None` tant que l'espace disque n'a jamais été calculé.
    pub disk_bytes: Option<u64>,
    pub quotas: Vec<QuotaStatus>,
}

struct Inputs {
    projects: Vec<(i64, String, PathBuf)>,
    agents_total: usize,
    demo_project: Option<i64>,
    rows: Vec<DayGroup>,
    resolver: Resolver,
    quotas: Vec<QuotaStatus>,
}

fn load_inputs(conn: &Connection, since: i64, tz_ms: i64, now: i64) -> Result<Inputs, String> {
    let projects = crate::demo::real_projects(conn)?
        .into_iter()
        .map(|p| (p.id, p.name, PathBuf::from(p.path)))
        .collect();
    let agents_total: i64 = conn
        .query_row("SELECT COUNT(*) FROM agents", [], |r| r.get(0))
        .map_err(|e| format!("Base de données : {e}"))?;
    // Les agents simulés de la démo ne comptent pas.
    let agents_total = agents_total - crate::demo::agent_count(conn);
    let settings = crate::settings::load(conn)?;
    Ok(Inputs {
        projects,
        agents_total: agents_total as usize,
        demo_project: crate::demo::project_id(conn),
        rows: load_daily(conn, since, tz_ms)?,
        resolver: Resolver::load(conn)?,
        quotas: super::quota::status(conn, &settings, now)?,
    })
}

/// Tableau de bord sur `range` (`"7d"` ou `"30d"`). `tz_offset_minutes` :
/// décalage local par rapport à UTC (UTC si absent).
#[tauri::command]
pub async fn dashboard_summary(
    app: tauri::AppHandle,
    range: String,
    tz_offset_minutes: Option<i32>,
) -> Result<Dashboard, String> {
    let days: i64 = match range.as_str() {
        "7d" => 7,
        "30d" => 30,
        _ => return Err(format!("Période inconnue : {range}")),
    };
    let tz_ms = i64::from(tz_offset_minutes.unwrap_or(0)) * 60_000;
    let now = super::ingest::now_ms();
    let since = ((now + tz_ms).div_euclid(DAY_MS) - (days - 1)) * DAY_MS - tz_ms;
    let sessions = app.state::<crate::terminal::Terminals>().list();
    let disk_bytes = crate::disk::cached_app_bytes(&app);
    let inputs = with_conn(app, move |c| load_inputs(c, since, tz_ms, now)).await?;
    // Les agents simulés de la démo ne comptent pas, comme dans le total.
    let running = {
        let mut ids: Vec<i64> = sessions
            .iter()
            .filter(|s| s.status == crate::terminal::Status::Running)
            .filter(|s| Some(s.project_id) != inputs.demo_project)
            .filter_map(|s| s.agent_id)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids.len()
    };
    crate::blocking(move || {
        let agg = aggregate(&inputs.rows, &inputs.resolver, now, tz_ms, days);
        // Un git par projet, en parallèle : les erreurs comptent 0.
        let counts: Vec<(i64, (u64, u64))> = std::thread::scope(|s| {
            let jobs: Vec<_> = inputs
                .projects
                .iter()
                .map(|(id, _, path)| {
                    s.spawn(move || (*id, crate::git::commit_counts(path, since / 1000)))
                })
                .collect();
            jobs.into_iter().filter_map(|j| j.join().ok()).collect()
        });
        let commits = Commits {
            main: counts.iter().map(|(_, c)| c.0).sum(),
            agents: counts.iter().map(|(_, c)| c.1).sum(),
        };
        let per_project: HashMap<i64, u64> =
            counts.iter().map(|(id, c)| (*id, c.0 + c.1)).collect();
        let names: HashMap<i64, String> = inputs
            .projects
            .iter()
            .map(|(id, n, _)| (*id, n.clone()))
            .collect();
        Ok(Dashboard {
            days,
            projects: inputs.projects.len(),
            agents_total: inputs.agents_total,
            agents_running: running,
            sessions: agg.sessions,
            commits,
            top_projects: top_projects(&agg.by_project, &names, &per_project, 5),
            period: agg.period,
            today: agg.today,
            by_cli: agg.by_cli,
            daily: agg.daily,
            disk_bytes,
            quotas: inputs.quotas,
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(cli: &str, sess: &str, cwd: &str, input: i64, output: i64) -> Group {
        Group {
            cli_id: cli.into(),
            session_id: sess.into(),
            cwd: cwd.into(),
            model: "claude-sonnet-4-5".into(),
            first_ts: 0,
            last_ts: 0,
            input,
            output,
            cache_read: 0,
            cache_write: 0,
        }
    }

    #[test]
    fn jours_civils() {
        assert_eq!(civil_from_days(0), "1970-01-01");
        assert_eq!(civil_from_days(20_798), "2026-12-11");
    }

    #[test]
    fn agrege_periode_jour_cli_et_projets() {
        let resolver = Resolver::new(
            false,
            [("/w/a/1".to_string(), 7, 1)],
            [("/p/a".to_string(), 1), ("/p/b".to_string(), 2)],
        );
        // Jour 100 = aujourd'hui, décalage nul. Fenêtre de 3 jours : 98..=100.
        let rows = vec![
            DayGroup {
                day: 100,
                group: g("claude", "s1", "/p/a", 100, 50),
            },
            DayGroup {
                day: 100,
                group: g("codex", "s2", "/w/a/1", 10, 0),
            },
            DayGroup {
                day: 98,
                group: g("claude", "s1", "/p/b", 1000, 0),
            },
            DayGroup {
                day: 97,
                group: g("claude", "s3", "/p/b", 9999, 0),
            }, // hors période
            DayGroup {
                day: 99,
                group: g("claude", "s4", "/ailleurs", 5, 5),
            }, // sans projet
        ];
        let a = aggregate(&rows, &resolver, 100 * DAY_MS + 5, 0, 3);
        assert_eq!(a.period.tokens, 150 + 10 + 1000 + 10);
        assert_eq!(a.today.tokens, 160);
        assert_eq!(a.sessions, 3);
        assert_eq!(a.daily.len(), 3);
        assert_eq!(a.daily[0].tokens, 1000);
        assert_eq!(a.daily[1].tokens, 10);
        assert_eq!(a.daily[2].by_cli["claude"], 150);
        assert_eq!(a.daily[2].by_cli["codex"], 10);
        assert_eq!(a.by_cli[0].cli_id, "claude");
        assert_eq!(a.by_cli[0].slice.tokens, 1160);
        // Le worktree de l'agent est rattaché au projet 1.
        assert_eq!(a.by_project.len(), 2);
        assert_eq!((a.by_project[0].0, a.by_project[0].1.tokens), (2, 1000));
        assert_eq!((a.by_project[1].0, a.by_project[1].1.tokens), (1, 160));
        let names = HashMap::from([(1, "A".to_string()), (2, "B".to_string())]);
        let commits = HashMap::from([(2, 4)]);
        let top = top_projects(&a.by_project, &names, &commits, 1);
        assert_eq!(top.len(), 1);
        assert_eq!((top[0].name.as_str(), top[0].commits), ("B", 4));
    }

    #[test]
    fn top_projets_coherent_avec_usage_summary() {
        use super::super::query::{Filter, summary};
        let resolver = Resolver::new(
            false,
            [("/w/a/1".to_string(), 7, 1)],
            [("/p/a".to_string(), 1), ("/p/b".to_string(), 2)],
        );
        let rows = vec![
            DayGroup {
                day: 100,
                group: g("claude", "s1", "/p/a", 100, 50),
            },
            DayGroup {
                day: 99,
                group: g("codex", "s2", "/w/a/1", 10, 0),
            },
            DayGroup {
                day: 99,
                group: g("claude", "s3", "/p/b", 7, 3),
            },
            DayGroup {
                day: 99,
                group: g("claude", "s4", "/hors/projet", 500, 0),
            },
        ];
        let a = aggregate(&rows, &resolver, 100 * DAY_MS, 0, 7);
        let groups: Vec<Group> = rows.iter().map(|r| r.group.clone()).collect();
        for (id, slice) in &a.by_project {
            let f = Filter {
                project_id: Some(*id),
                ..Default::default()
            };
            let t = summary(&groups, &resolver, &f).totals;
            assert_eq!(
                slice.tokens,
                t.input + t.output + t.cache_read + t.cache_write
            );
        }
        assert_eq!(a.by_project.len(), 2);
    }

    #[test]
    fn fuseau_decale_le_jour() {
        let resolver = Resolver::new(false, [], []);
        // 23:30 UTC le jour 100 = 01:30 le jour 101 à UTC+2.
        let now = 100 * DAY_MS + 23 * 3_600_000 + 30 * 60_000;
        let tz = 2 * 3_600_000;
        let rows = vec![DayGroup {
            day: 101,
            group: g("claude", "s", "/x", 1, 1),
        }];
        let a = aggregate(&rows, &resolver, now, tz, 1);
        assert_eq!(a.today.tokens, 2);
        assert_eq!(a.daily.len(), 1);
    }
}
