//! Page « Économies » : ce que l'activité a coûté (quota, dollars) et une
//! ESTIMATION de ce qu'elle aurait coûté avec la CLI brute.
//!
//! Méthode (volontairement simple et prudente) :
//! - Le coût réel est mesuré (journaux des CLI × tarifs connus), jamais estimé.
//! - L'estimation ne s'applique qu'aux sessions Claude lancées par un agent de
//!   la station (cwd rattaché à un agent) : seules celles passent par les
//!   profils intégrés. Tout le reste compte pour 1 (aucune économie supposée).
//! - Pour ces sessions, si le pack Recommandé est actif, coût brut estimé =
//!   coût réel / `ratio`, où `ratio` = coût par tâche mesuré au banc avec les
//!   réglages ÷ coût de la CLI brute (`docs/BENCH.md`, runs 4 et 5 : 0,020 $ /
//!   0,254 $ pour le pack complet). La part de chaque réglage suit les étapes
//!   mesurées : contexte allégé 0,084, raisonnement adapté 0,072, modèle adapté
//!   0,020 (coût par tâche, $).
//! - Limites : le banc compte 7 tâches sur une seule CLI ; la station ne garde pas
//!   l'historique des réglages, donc l'état actuel est supposé valable sur toute la
//!   période ; ponytail et le compacteur n'ont pas de gain mesuré, ils ne
//!   comptent pour rien. Pas assez de données (moins de `MIN_COVERED_USD` de
//!   coût couvert) : aucune estimation n'est donnée.
//! - Quota : pourcentage hebdomadaire actuel du CLI × part du coût de la période
//!   dans le coût des 7 derniers jours (période d'au plus 7 jours seulement).

use super::dashboard::{DayGroup, civil_from_days, load_daily};
use super::paths::Resolver;
use super::pricing;
use super::query::with_conn;
use super::quota::QuotaStatus;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

const DAY_MS: i64 = 86_400_000;
/// Coût par tâche mesuré au banc (docs/BENCH.md) : CLI brute, contexte allégé,
/// raisonnement adapté. Le modèle adapté vient de `recommended::definition()`.
const BASE_COST: f64 = 0.254;
const LEAN_COST: f64 = 0.084;
const EFFORT_COST: f64 = 0.072;
/// Coût couvert minimal (en dollars) sous lequel on ne donne aucune estimation.
pub const MIN_COVERED_USD: f64 = 0.10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Estimate {
    /// Estimation donnée.
    Ok,
    /// Aucun réglage d'économie actif sur la période : 0 évité.
    NoLevers,
    /// Pas assez d'activité couverte par les réglages pour estimer.
    NotEnoughData,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DaySavings {
    pub day: String,
    pub cost_usd: f64,
    pub avoided_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeverSavings {
    /// `lean`, `effort`, `routing`, `compact`.
    pub id: String,
    pub active: bool,
    /// Part du coût de la CLI brute évitée au banc, en pourcent ; `None` : non mesuré.
    pub bench_gain_pct: Option<f64>,
    /// `None` : non mesuré ou estimation impossible.
    pub avoided_usd: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupSavings {
    pub id: Option<i64>,
    /// `None` : hors agent / hors projet.
    pub name: Option<String>,
    pub cost_usd: f64,
    pub avoided_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavingsSummary {
    pub range: String,
    pub days: i64,
    /// Part estimée du quota hebdomadaire consommée sur la période.
    pub quota_percent: Option<f64>,
    pub quota_cli: Option<String>,
    pub cost_usd: f64,
    pub cost_partial: bool,
    pub estimate: Estimate,
    /// Coût de la CLI brute estimé (`None` sans estimation).
    pub raw_cost_usd: Option<f64>,
    pub avoided_usd: Option<f64>,
    /// Part évitée du coût brut estimé, en pourcent.
    pub avoided_pct: Option<f64>,
    /// Coût des sessions auxquelles l'estimation s'applique.
    pub covered_cost_usd: f64,
    pub daily: Vec<DaySavings>,
    pub levers: Vec<LeverSavings>,
    pub by_agent: Vec<GroupSavings>,
    pub by_project: Vec<GroupSavings>,
}

pub struct Config {
    pub pack_enabled: bool,
    pub compact_enabled: bool,
    /// Coût avec le pack ÷ coût brut (0,08 pour −92 %).
    pub ratio: f64,
}

impl Config {
    pub fn new(pack_enabled: bool, compact_enabled: bool) -> Self {
        let pct = f64::from(
            crate::recommended::definition()
                .primary()
                .cost_vs_baseline_pct,
        );
        Self {
            pack_enabled,
            compact_enabled,
            ratio: (1.0 + pct / 100.0).clamp(0.01, 1.0),
        }
    }
}

#[derive(Default)]
pub struct Names {
    pub agents: HashMap<i64, String>,
    pub projects: HashMap<i64, String>,
}

fn range_days(range: &str) -> Option<i64> {
    match range {
        "today" => Some(1),
        "7d" => Some(7),
        "30d" => Some(30),
        _ => None,
    }
}

/// Parts du coût brut évitées par réglage (contexte, effort, modèle), qui
/// somment à `1 - ratio`.
fn lever_fractions(ratio: f64) -> [f64; 3] {
    let lean = LEAN_COST / BASE_COST;
    let effort = EFFORT_COST / BASE_COST;
    [1.0 - lean, lean - effort, effort - ratio]
}

/// Pourcentage hebdomadaire d'un CLI, hors mesure périmée.
pub fn weekly_percent(q: &QuotaStatus) -> Option<f64> {
    if q.stale {
        return None;
    }
    q.windows
        .iter()
        .find(|w| w.label == "week" || w.window_minutes == 10_080)
        .map(|w| w.used_percent)
}

#[allow(clippy::too_many_arguments)]
pub fn compute(
    rows: &[DayGroup],
    resolver: &Resolver,
    quotas: &[QuotaStatus],
    cfg: &Config,
    names: &Names,
    range: &str,
    now_ms: i64,
    tz_ms: i64,
) -> Option<SavingsSummary> {
    let days = range_days(range)?;
    let today = (now_ms + tz_ms).div_euclid(DAY_MS);
    let first = today - (days - 1);
    let week_first = today - 6;
    let fr = lever_fractions(cfg.ratio);
    let mut at = super::query::Attributed::new(resolver);

    let mut cost = 0.0;
    let mut partial = false;
    let mut covered = 0.0;
    let mut avoided = 0.0;
    let mut lever_avoided = [0.0_f64; 3];
    let mut cli_range: BTreeMap<String, f64> = BTreeMap::new();
    let mut cli_week: BTreeMap<String, f64> = BTreeMap::new();
    let mut per_day: BTreeMap<i64, (f64, f64)> = (first..=today).map(|d| (d, (0.0, 0.0))).collect();
    let mut agents: HashMap<Option<i64>, (f64, f64)> = HashMap::new();
    let mut projects: HashMap<Option<i64>, (f64, f64)> = HashMap::new();

    for r in rows.iter().filter(|r| r.day <= today) {
        let g = &r.group;
        let Some(c) = pricing::cost(&g.model, g.input, g.output, g.cache_read, g.cache_write)
        else {
            if r.day >= first {
                partial = true;
            }
            continue;
        };
        if r.day >= week_first {
            *cli_week.entry(g.cli_id.clone()).or_default() += c;
        }
        if r.day < first {
            continue;
        }
        let owner = at.owner(&g.cwd);
        let applies = cfg.pack_enabled && g.cli_id == "claude" && owner.agent_id.is_some();
        let raw = if applies { c / cfg.ratio } else { c };
        let saved = raw - c;
        cost += c;
        if applies {
            covered += c;
            avoided += saved;
            for (acc, f) in lever_avoided.iter_mut().zip(fr) {
                *acc += raw * f;
            }
        }
        *cli_range.entry(g.cli_id.clone()).or_default() += c;
        if let Some(d) = per_day.get_mut(&r.day) {
            d.0 += c;
            d.1 += saved;
        }
        for (map, key) in [
            (&mut agents, owner.agent_id),
            (&mut projects, owner.project_id),
        ] {
            let e = map.entry(key).or_default();
            e.0 += c;
            e.1 += saved;
        }
    }

    let estimate = if !cfg.pack_enabled {
        Estimate::NoLevers
    } else if covered < MIN_COVERED_USD {
        Estimate::NotEnoughData
    } else {
        Estimate::Ok
    };
    let have = estimate == Estimate::Ok;
    let (raw_cost, avoided_usd, avoided_pct) = match estimate {
        Estimate::Ok => (
            Some(cost + avoided),
            Some(avoided),
            Some(avoided / (cost + avoided) * 100.0),
        ),
        Estimate::NoLevers if cost > 0.0 => (Some(cost), Some(0.0), Some(0.0)),
        _ => (None, None, None),
    };

    // Quota : le CLI qui a le plus coûté sur la période et dont la semaine est connue.
    let (quota_cli, quota_percent) = if days <= 7 {
        quotas
            .iter()
            .filter_map(|q| {
                let pct = weekly_percent(q)?;
                let range_c = *cli_range.get(&q.cli_id)?;
                let week_c = *cli_week.get(&q.cli_id)?;
                (week_c > 0.0)
                    .then(|| (q.cli_id.clone(), pct * (range_c / week_c).min(1.0), range_c))
            })
            .max_by(|a, b| a.2.total_cmp(&b.2))
            .map_or((None, None), |(id, p, _)| (Some(id), Some(p)))
    } else {
        (None, None)
    };

    let lever = |id: &str, active: bool, i: usize| LeverSavings {
        id: id.into(),
        active,
        bench_gain_pct: Some(fr[i] * 100.0),
        avoided_usd: have.then_some(lever_avoided[i]),
    };
    let levers = vec![
        lever("lean", cfg.pack_enabled, 0),
        lever("effort", cfg.pack_enabled, 1),
        lever("routing", cfg.pack_enabled, 2),
        LeverSavings {
            id: "compact".into(),
            active: cfg.compact_enabled,
            bench_gain_pct: None,
            avoided_usd: None,
        },
    ];

    let group = |m: HashMap<Option<i64>, (f64, f64)>, n: &HashMap<i64, String>| {
        let mut v: Vec<GroupSavings> = m
            .into_iter()
            .filter(|(_, (c, _))| *c > 0.0)
            .map(|(id, (c, s))| GroupSavings {
                id,
                name: id.and_then(|i| n.get(&i).cloned()),
                cost_usd: c,
                avoided_usd: if have { s } else { 0.0 },
            })
            .collect();
        v.sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd));
        v
    };

    Some(SavingsSummary {
        range: range.into(),
        days,
        quota_percent,
        quota_cli,
        cost_usd: cost,
        cost_partial: partial,
        estimate,
        raw_cost_usd: raw_cost,
        avoided_usd,
        avoided_pct,
        covered_cost_usd: covered,
        daily: per_day
            .into_iter()
            .map(|(d, (c, s))| DaySavings {
                day: civil_from_days(d),
                cost_usd: c,
                avoided_usd: if have { s } else { 0.0 },
            })
            .collect(),
        levers,
        by_agent: group(agents, &names.agents),
        by_project: group(projects, &names.projects),
    })
}

/// Économies sur `range` (`today`, `7d`, `30d`). `tz_offset_minutes` : décalage
/// local par rapport à UTC (UTC si absent).
#[tauri::command]
pub async fn savings_summary(
    app: tauri::AppHandle,
    range: String,
    tz_offset_minutes: Option<i32>,
) -> Result<SavingsSummary, String> {
    let days = range_days(&range).ok_or_else(|| format!("Période inconnue : {range}"))?;
    let tz_ms = i64::from(tz_offset_minutes.unwrap_or(0)) * 60_000;
    let now = super::ingest::now_ms();
    let since = ((now + tz_ms).div_euclid(DAY_MS) - (days.max(7) - 1)) * DAY_MS - tz_ms;
    with_conn(app, move |c| {
        let db_err = |e: rusqlite::Error| format!("Base de données : {e}");
        let settings = crate::settings::load(c)?;
        let cfg = Config::new(crate::recommended::is_enabled(c)?, settings.compact.enabled);
        let mut names = Names::default();
        for p in crate::demo::real_projects(c)? {
            names.projects.insert(p.id, p.name);
        }
        names.agents = c
            .prepare("SELECT id, name FROM agents")
            .map_err(db_err)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(db_err)?
            .collect::<Result<_, _>>()
            .map_err(db_err)?;
        let rows = load_daily(c, since, tz_ms)?;
        let quotas = super::quota::status_with_reference(c, &settings, now)?;
        compute(
            &rows,
            &Resolver::load(c)?,
            &quotas,
            &cfg,
            &names,
            &range,
            now,
            tz_ms,
        )
        .ok_or_else(|| format!("Période inconnue : {range}"))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::query::Group;
    use crate::usage::quota::{QuotaWindow, Source};

    fn row(day: i64, cli: &str, cwd: &str, input: i64) -> DayGroup {
        DayGroup {
            day,
            group: Group {
                cli_id: cli.into(),
                session_id: "s".into(),
                cwd: cwd.into(),
                model: "claude-sonnet-4-5".into(),
                first_ts: 0,
                last_ts: 0,
                input,
                output: 0,
                cache_read: 0,
                cache_write: 0,
            },
        }
    }

    fn resolver() -> Resolver {
        Resolver::new(
            false,
            [("/w/a".to_string(), 7, 1)],
            [("/p/a".to_string(), 1)],
        )
    }

    fn unit_cost() -> f64 {
        pricing::cost("claude-sonnet-4-5", 1_000_000, 0, 0, 0).unwrap()
    }

    fn quota(week: f64) -> QuotaStatus {
        QuotaStatus {
            cli_id: "claude".into(),
            source: Source::Cli,
            supported: true,
            stale: false,
            reference_calibrated_at: None,
            windows: vec![QuotaWindow {
                label: "week".into(),
                window_minutes: 10_080,
                used_percent: week,
                resets_at: None,
                used: None,
                limit: None,
            }],
        }
    }

    const NOW: i64 = 100 * DAY_MS + 5;

    #[test]
    fn estimation_sur_sessions_d_agent_seulement() {
        let rows = vec![
            row(100, "claude", "/w/a", 1_000_000), // agent : couvert
            row(100, "claude", "/p/a", 1_000_000), // hors agent : ratio 1
            row(100, "codex", "/w/a", 1_000_000),  // autre CLI : ratio 1
        ];
        let cfg = Config::new(true, false);
        let s = compute(
            &rows,
            &resolver(),
            &[],
            &cfg,
            &Names::default(),
            "today",
            NOW,
            0,
        )
        .unwrap();
        let u = unit_cost();
        assert!((s.cost_usd - 3.0 * u).abs() < 1e-9);
        assert!((s.covered_cost_usd - u).abs() < 1e-9);
        assert_eq!(s.estimate, Estimate::Ok);
        let avoided = s.avoided_usd.unwrap();
        assert!((avoided - u * (1.0 / cfg.ratio - 1.0)).abs() < 1e-9);
        // Les trois réglages mesurés somment à l'économie totale.
        let sum: f64 = s.levers.iter().filter_map(|l| l.avoided_usd).sum();
        assert!((sum - avoided).abs() < 1e-9);
        assert!(
            s.levers
                .iter()
                .find(|l| l.id == "compact")
                .unwrap()
                .avoided_usd
                .is_none()
        );
        assert!(s.avoided_pct.unwrap() > 0.0 && s.avoided_pct.unwrap() < 100.0);
        // Par agent : l'agent 7 (claude + codex) et le reste.
        assert_eq!(s.by_agent.len(), 2);
    }

    #[test]
    fn pas_assez_de_donnees_ou_pack_coupe() {
        let rows = vec![row(100, "claude", "/w/a", 10)];
        let s = compute(
            &rows,
            &resolver(),
            &[],
            &Config::new(true, false),
            &Names::default(),
            "today",
            NOW,
            0,
        )
        .unwrap();
        assert_eq!(s.estimate, Estimate::NotEnoughData);
        assert!(s.avoided_usd.is_none() && s.raw_cost_usd.is_none());
        let rows = vec![row(100, "claude", "/w/a", 1_000_000)];
        let s = compute(
            &rows,
            &resolver(),
            &[],
            &Config::new(false, false),
            &Names::default(),
            "today",
            NOW,
            0,
        )
        .unwrap();
        assert_eq!(s.estimate, Estimate::NoLevers);
        assert_eq!(s.avoided_usd, Some(0.0));
        assert!(
            compute(
                &rows,
                &resolver(),
                &[],
                &Config::new(true, false),
                &Names::default(),
                "1an",
                NOW,
                0
            )
            .is_none()
        );
    }

    #[test]
    fn quota_proportionnel_au_cout_de_la_semaine() {
        // Aujourd'hui = 1/4 du coût des 7 derniers jours ; semaine à 40 % -> 10 %.
        let u = unit_cost();
        let rows = vec![
            row(100, "claude", "/p/a", 1_000_000),
            row(97, "claude", "/p/a", 3_000_000),
            row(80, "claude", "/p/a", 9_000_000), // hors semaine
        ];
        let cfg = Config::new(true, false);
        let s = compute(
            &rows,
            &resolver(),
            &[quota(40.0)],
            &cfg,
            &Names::default(),
            "today",
            NOW,
            0,
        )
        .unwrap();
        assert_eq!(s.quota_cli.as_deref(), Some("claude"));
        assert!((s.quota_percent.unwrap() - 10.0).abs() < 1e-9);
        assert!((s.cost_usd - u).abs() < 1e-9);
        // Sur 30 jours : pas de quota calculable.
        let s = compute(
            &rows,
            &resolver(),
            &[quota(40.0)],
            &cfg,
            &Names::default(),
            "30d",
            NOW,
            0,
        )
        .unwrap();
        assert!(s.quota_percent.is_none());
        assert_eq!(s.daily.len(), 30);
        // Mesure périmée : ignorée.
        let mut q = quota(40.0);
        q.stale = true;
        let s = compute(
            &rows,
            &resolver(),
            &[q],
            &cfg,
            &Names::default(),
            "7d",
            NOW,
            0,
        )
        .unwrap();
        assert!(s.quota_percent.is_none());
    }
}
