//! Part de quota : exprime une dépense en pourcentage de la fenêtre de quota
//! (5 h ou hebdo) de la CLI concernée, plutôt qu'en dollars. Sur abonnement,
//! c'est la part du quota qui parle, pas le coût en API.
//!
//! Capacité d'une fenêtre (en USD) : quota rapporté par la CLI (conso de la
//! fenêtre / pourcentage rapporté) ou limite du budget configuré. À défaut,
//! part du budget du jour du projet ; sinon rien (l'UI garde le `$`).

use super::paths::Resolver;
use super::quota::{self, QuotaStatus, Source};
use super::{pricing, query};
use crate::settings::{BudgetUnit, Settings};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Sous 1 %, la capacité estimée serait trop bruitée.
const MIN_REPORTED_PERCENT: f64 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Basis {
    #[serde(rename = "5h")]
    FiveHour,
    #[serde(rename = "week")]
    Week,
    #[serde(rename = "day")]
    Day,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Share {
    pub percent: f64,
    pub basis: Basis,
    pub capacity_usd: f64,
    /// Vrai si la capacité vient du quota hebdo de référence (estimation des
    /// réglages) ou du budget du jour, et non d'un quota mesuré.
    pub estimated: bool,
    /// Date (ms) du quota réel qui a calibré la référence, si c'est le cas.
    pub calibrated_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Capacity {
    pub basis: Basis,
    pub usd: f64,
    pub reference: bool,
    pub calibrated_at: Option<i64>,
}

/// Fenêtre de quota reconnue : 5 h (≤ 10 h) ou hebdo (6 à 8 jours) ; les autres sont ignorées.
pub fn window_basis(label: &str, minutes: i64) -> Option<Basis> {
    match label {
        "5h" => return Some(Basis::FiveHour),
        "week" => return Some(Basis::Week),
        _ => {}
    }
    if (1..=600).contains(&minutes) {
        Some(Basis::FiveHour)
    } else if (6 * 1440..=8 * 1440).contains(&minutes) {
        Some(Basis::Week)
    } else {
        None
    }
}

/// Capacité (USD) d'une fenêtre à partir de la part déjà consommée.
pub fn estimate_capacity(used_percent: f64, used_usd: f64) -> Option<f64> {
    if used_percent < MIN_REPORTED_PERCENT || used_usd <= 0.0 {
        None
    } else {
        Some(used_usd / (used_percent / 100.0))
    }
}

/// Capacités connues par CLI, de la fenêtre la plus courte à la plus longue.
pub fn capacities(
    conn: &Connection,
    s: &Settings,
    statuses: &[QuotaStatus],
    now: i64,
) -> Result<BTreeMap<String, Vec<Capacity>>, String> {
    let mut out: BTreeMap<String, Vec<Capacity>> = BTreeMap::new();
    for q in statuses {
        if !q.supported || q.stale {
            continue;
        }
        let reference = q.source == Source::Reference;
        let usd_budget = reference
            || (q.source == Source::Budget
                && s.budgets
                    .get(&q.cli_id)
                    .is_some_and(|b| b.unit == BudgetUnit::Usd));
        for w in &q.windows {
            let Some(basis) = window_basis(&w.label, w.window_minutes) else {
                continue;
            };
            let usd = if usd_budget {
                w.limit.filter(|l| *l > 0.0)
            } else {
                let (used, _) = quota::window_usage(
                    conn,
                    &q.cli_id,
                    BudgetUnit::Usd,
                    w.window_minutes * 60_000,
                    now,
                )?;
                estimate_capacity(w.used_percent, used)
            };
            if let Some(usd) = usd {
                out.entry(q.cli_id.clone()).or_default().push(Capacity {
                    basis,
                    usd,
                    reference,
                    calibrated_at: q.reference_calibrated_at,
                });
            }
        }
    }
    for v in out.values_mut() {
        v.sort_by_key(|c| c.basis as u8);
    }
    Ok(out)
}

/// Part d'une dépense : fenêtre la plus courte qui la contient (sinon la plus
/// longue) ; à défaut de capacité, part du budget du jour ; sinon `None`.
pub fn share(spend_usd: f64, caps: &[Capacity], day_limit_usd: Option<f64>) -> Option<Share> {
    let spend = spend_usd.max(0.0);
    let pick = caps
        .iter()
        .find(|c| c.usd >= spend)
        .or_else(|| caps.last())
        .copied();
    if let Some(c) = pick {
        return Some(Share {
            percent: spend / c.usd * 100.0,
            basis: c.basis,
            capacity_usd: c.usd,
            estimated: c.reference,
            calibrated_at: c.calibrated_at,
        });
    }
    day_limit_usd.filter(|l| *l > 0.0).map(|l| Share {
        percent: spend / l * 100.0,
        basis: Basis::Day,
        capacity_usd: l,
        estimated: true,
        calibrated_at: None,
    })
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareQuery {
    pub key: String,
    pub cli_id: Option<String>,
    pub project_id: Option<i64>,
    pub usd: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareResult {
    pub key: String,
    pub share: Option<Share>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliShare {
    pub cli_id: String,
    pub usd: f64,
    pub share: Option<Share>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TodayShare {
    pub total_usd: f64,
    /// Part de la CLI la plus consommée (ou, à défaut, du budget du jour).
    pub headline: Option<Share>,
    pub headline_cli: Option<String>,
    pub per_cli: Vec<CliShare>,
}

/// Synthèse du jour : un pourcentage par CLI et, en tête, la plus consommée.
pub fn today_summary(
    per_cli_usd: &BTreeMap<String, f64>,
    caps: &BTreeMap<String, Vec<Capacity>>,
    day_limit_usd: Option<f64>,
) -> TodayShare {
    let per_cli: Vec<CliShare> = per_cli_usd
        .iter()
        .map(|(cli, usd)| CliShare {
            cli_id: cli.clone(),
            usd: *usd,
            share: caps.get(cli).and_then(|c| share(*usd, c, None)),
        })
        .collect();
    let total_usd: f64 = per_cli_usd.values().sum();
    let top = per_cli
        .iter()
        .filter_map(|c| c.share.map(|s| (c, s)))
        .max_by(|a, b| a.1.percent.total_cmp(&b.1.percent));
    let (headline, headline_cli) = match top {
        Some((c, s)) => (Some(s), Some(c.cli_id.clone())),
        None => (share(total_usd, &[], day_limit_usd), None),
    };
    TodayShare {
        total_usd,
        headline,
        headline_cli,
        per_cli,
    }
}

/// Coût (modèles connus) par CLI depuis `since` (ms) ; `station_only` ne garde
/// que ce qui est rattaché à un projet de la station.
pub fn cost_by_cli(
    conn: &Connection,
    since: i64,
    station_only: bool,
) -> Result<BTreeMap<String, f64>, String> {
    let mut m: BTreeMap<String, f64> = BTreeMap::new();
    let resolver = Resolver::load(conn)?;
    for g in query::load_groups(conn, Some(since))? {
        if station_only && resolver.owner(&g.cwd).project_id.is_none() {
            continue;
        }
        let c = pricing::cost(&g.model, g.input, g.output, g.cache_read, g.cache_write);
        *m.entry(g.cli_id).or_default() += c.unwrap_or(0.0);
    }
    Ok(m)
}

fn day_limit(conn: &Connection, project_id: Option<i64>) -> Option<f64> {
    crate::station::load(conn, project_id?)
        .ok()
        .and_then(|s| s.day_budget_usd)
}

#[tauri::command]
pub async fn usage_shares(
    app: tauri::AppHandle,
    queries: Vec<ShareQuery>,
) -> Result<Vec<ShareResult>, String> {
    query::with_conn(app, move |c| {
        let settings = crate::settings::load(c)?;
        let now = super::ingest::now_ms();
        let caps = capacities(
            c,
            &settings,
            &quota::status_with_reference(c, &settings, now)?,
            now,
        )?;
        Ok(queries
            .into_iter()
            .map(|q| {
                let cli_caps = q
                    .cli_id
                    .as_deref()
                    .and_then(|id| caps.get(id))
                    .map_or(&[][..], Vec::as_slice);
                ShareResult {
                    share: share(q.usd, cli_caps, day_limit(c, q.project_id)),
                    key: q.key,
                }
            })
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn usage_share_today(
    app: tauri::AppHandle,
    project_id: Option<i64>,
    station_only: Option<bool>,
) -> Result<TodayShare, String> {
    query::with_conn(app, move |c| {
        let settings = crate::settings::load(c)?;
        let now = super::ingest::now_ms();
        let caps = capacities(
            c,
            &settings,
            &quota::status_with_reference(c, &settings, now)?,
            now,
        )?;
        let since = crate::budget::day_start_ms(crate::budget::day_index(now));
        let per_cli = cost_by_cli(c, since, station_only.unwrap_or(false))?;
        Ok(today_summary(&per_cli, &caps, day_limit(c, project_id)))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Budget;
    use crate::usage::{UsageEvent, store};

    fn cap(basis: Basis, usd: f64) -> Capacity {
        Capacity {
            basis,
            usd,
            reference: false,
            calibrated_at: None,
        }
    }

    #[test]
    fn libelles_de_fenetre() {
        assert_eq!(window_basis("5h", 300), Some(Basis::FiveHour));
        assert_eq!(window_basis("week", 10080), Some(Basis::Week));
        assert_eq!(window_basis("primary", 300), Some(Basis::FiveHour));
        assert_eq!(window_basis("secondary", 10080), Some(Basis::Week));
        assert_eq!(window_basis("secondary", 1440), None);
        assert_eq!(window_basis("primary", 43200), None);
        assert_eq!(window_basis("primary", 0), None);
    }

    #[test]
    fn capacite_estimee() {
        assert_eq!(estimate_capacity(20.0, 2.0), Some(10.0));
        assert_eq!(estimate_capacity(0.5, 2.0), None);
        assert_eq!(estimate_capacity(20.0, 0.0), None);
    }

    #[test]
    fn part_quota_connu() {
        let caps = [cap(Basis::FiveHour, 10.0), cap(Basis::Week, 100.0)];
        let s = share(0.4, &caps, Some(5.0)).unwrap();
        assert_eq!(s.basis, Basis::FiveHour);
        assert!((s.percent - 4.0).abs() < 1e-9);
        // Dépasse la fenêtre 5 h : bascule sur l'hebdo.
        let s = share(25.0, &caps, None).unwrap();
        assert_eq!(s.basis, Basis::Week);
        assert!((s.percent - 25.0).abs() < 1e-9);
        // Dépasse tout : la plus longue, au-delà de 100 %.
        assert!(share(250.0, &caps, None).unwrap().percent > 100.0);
    }

    #[test]
    fn part_budget_du_jour_ou_rien() {
        let s = share(1.0, &[], Some(4.0)).unwrap();
        assert_eq!(s.basis, Basis::Day);
        assert_eq!(s.percent, 25.0);
        assert!(share(1.0, &[], None).is_none());
        assert!(share(1.0, &[], Some(0.0)).is_none());
    }

    #[test]
    fn synthese_du_jour() {
        let mut usd = BTreeMap::new();
        usd.insert("claude".to_string(), 1.0);
        usd.insert("codex".to_string(), 3.0);
        let mut caps = BTreeMap::new();
        caps.insert("claude".to_string(), vec![cap(Basis::FiveHour, 10.0)]);
        caps.insert("codex".to_string(), vec![cap(Basis::FiveHour, 20.0)]);
        let t = today_summary(&usd, &caps, Some(100.0));
        assert_eq!(t.total_usd, 4.0);
        assert_eq!(t.headline_cli.as_deref(), Some("codex"));
        assert_eq!(t.headline.unwrap().percent, 15.0);
        assert_eq!(t.per_cli.len(), 2);
        // Aucune capacité : budget du jour sur le total.
        let t = today_summary(&usd, &BTreeMap::new(), Some(8.0));
        assert_eq!(t.headline.unwrap().basis, Basis::Day);
        assert_eq!(t.headline.unwrap().percent, 50.0);
        assert!(t.headline_cli.is_none());
        assert!(
            today_summary(&usd, &BTreeMap::new(), None)
                .headline
                .is_none()
        );
    }

    #[test]
    fn capacites_depuis_quota_cli_et_budget() {
        let conn = Connection::open_in_memory().unwrap();
        store::init(&conn).unwrap();
        let now = 10 * quota::WEEK_MS;
        // 1 M tokens d'entrée Sonnet dans les 5 h.
        store::upsert_event(
            &conn,
            &UsageEvent {
                cli_id: "claude".into(),
                session_id: "s".into(),
                cwd: "D:/p".into(),
                model: "claude-sonnet-4-5".into(),
                ts: now - 1000,
                input: 1_000_000,
                output: 0,
                cache_read: 0,
                cache_write: 0,
                dedup_key: "a".into(),
            },
        )
        .unwrap();
        let used = quota::window_usage(&conn, "claude", BudgetUnit::Usd, quota::FIVE_HOURS_MS, now)
            .unwrap()
            .0;
        assert!(used > 0.0);
        let mut s = Settings::default();
        let st = |source, label: &str, minutes, pct, limit| QuotaStatus {
            cli_id: "claude".into(),
            source,
            supported: true,
            stale: false,
            reference_calibrated_at: None,
            windows: vec![quota::QuotaWindow {
                label: label.into(),
                window_minutes: minutes,
                used_percent: pct,
                resets_at: None,
                used: None,
                limit,
            }],
        };
        // Quota rapporté : 50 % consommés => capacité = 2 x conso.
        let c = capacities(
            &conn,
            &s,
            &[st(Source::Cli, "primary", 300, 50.0, None)],
            now,
        )
        .unwrap();
        assert!((c["claude"][0].usd - used * 2.0).abs() < 1e-9);
        // Budget en USD : la limite configurée.
        s.budgets.insert(
            "claude".into(),
            Budget {
                unit: BudgetUnit::Usd,
                five_hour: Some(8.0),
                week: None,
            },
        );
        let c = capacities(
            &conn,
            &s,
            &[st(Source::Budget, "5h", 300, 10.0, Some(8.0))],
            now,
        )
        .unwrap();
        assert_eq!(c["claude"][0], cap(Basis::FiveHour, 8.0));
        // Périmé, non suivi ou pourcentage trop bas : aucune capacité.
        let mut stale = st(Source::Cli, "primary", 300, 50.0, None);
        stale.stale = true;
        assert!(capacities(&conn, &s, &[stale], now).unwrap().is_empty());
        // Quota de référence : capacité = limite de réglage, marquée estimée.
        let c = capacities(
            &conn,
            &s,
            &[st(Source::Reference, "week", 10_080, 3.0, Some(50.0))],
            now,
        )
        .unwrap();
        assert_eq!(
            c["claude"][0],
            Capacity {
                basis: Basis::Week,
                usd: 50.0,
                reference: true,
                calibrated_at: None
            }
        );
        assert!(share(5.0, &c["claude"], None).unwrap().estimated);
        assert!(
            !share(1.0, &[cap(Basis::Week, 50.0)], None)
                .unwrap()
                .estimated
        );
        let low = st(Source::Cli, "primary", 300, 0.2, None);
        assert!(capacities(&conn, &s, &[low], now).unwrap().is_empty());
    }
}
