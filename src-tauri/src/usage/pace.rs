//! Rythme de consommation (M6.2) : tokens et dollars par heure sur les 30
//! dernières minutes, puis heure d'épuisement de chaque fenêtre de quota au
//! rythme actuel.
//!
//! - Fenêtre de budget (unité connue) : le rythme est celui de l'unité du
//!   budget, rapporté à la limite.
//! - Fenêtre mesurée par la CLI (pourcentage seul, ex. Codex) : on suppose que
//!   la part consommée a suivi les tokens de la fenêtre, et on la prolonge au
//!   rythme des 30 dernières minutes.

use super::quota;
use crate::settings::{BudgetUnit, Settings};
use rusqlite::Connection;
use serde::Serialize;

/// Fenêtre d'observation du rythme.
pub const PACE_WINDOW_MS: i64 = 30 * 60_000;
const HOUR_MS: f64 = 3_600_000.0;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowPace {
    pub label: String,
    pub window_minutes: i64,
    pub used_percent: f64,
    /// Secondes depuis l'epoch.
    pub resets_at: Option<i64>,
    /// Épuisement prévu au rythme actuel (ms depuis l'epoch) ; `None` sans consommation.
    pub exhaust_at: Option<i64>,
    /// Vrai si l'épuisement tombe avant la remise à zéro de la fenêtre.
    pub before_reset: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliPace {
    pub cli_id: String,
    /// Tokens (entrée + sortie + écriture cache) par heure, sur 30 minutes.
    pub tokens_per_hour: f64,
    pub usd_per_hour: f64,
    pub windows: Vec<WindowPace>,
}

/// Heure d'épuisement d'une fenêtre à `used_percent` qui avance de
/// `rate_pct_per_hour`, et si elle tombe avant `resets_at_ms`.
pub fn project(
    used_percent: f64,
    rate_pct_per_hour: f64,
    now: i64,
    resets_at_ms: Option<i64>,
) -> (Option<i64>, bool) {
    if !(rate_pct_per_hour.is_finite() && rate_pct_per_hour > 0.0) {
        return (None, false);
    }
    let left = (100.0 - used_percent).max(0.0);
    let at = now + (left / rate_pct_per_hour * HOUR_MS).round() as i64;
    (Some(at), resets_at_ms.is_some_and(|r| at < r))
}

pub fn compute(conn: &Connection, s: &Settings, now: i64) -> Result<Vec<CliPace>, String> {
    let mut out = Vec::new();
    for st in quota::status(conn, s, now)? {
        if st.windows.is_empty() {
            continue;
        }
        let per_hour = HOUR_MS / PACE_WINDOW_MS as f64;
        let tokens =
            quota::window_usage(conn, &st.cli_id, BudgetUnit::Tokens, PACE_WINDOW_MS, now)?.0;
        let usd = quota::window_usage(conn, &st.cli_id, BudgetUnit::Usd, PACE_WINDOW_MS, now)?.0;
        let mut windows = Vec::new();
        for w in &st.windows {
            let stale = w.resets_at.is_some_and(|r| r * 1000 < now);
            let used_percent = if stale { 0.0 } else { w.used_percent };
            let rate = match (w.used, w.limit) {
                // Budget : le rythme est mesuré dans l'unité du budget.
                (Some(_), Some(limit)) if limit > 0.0 => {
                    let unit = s
                        .budgets
                        .get(&st.cli_id)
                        .map_or(BudgetUnit::Tokens, |b| b.unit);
                    let recent = match unit {
                        BudgetUnit::Tokens => tokens,
                        BudgetUnit::Usd => usd,
                    };
                    recent * per_hour / limit * 100.0
                }
                // Quota de la CLI : pourcentage par token de la fenêtre.
                _ => {
                    let in_window = quota::window_usage(
                        conn,
                        &st.cli_id,
                        BudgetUnit::Tokens,
                        w.window_minutes * 60_000,
                        now,
                    )?
                    .0;
                    if in_window > 0.0 {
                        tokens * per_hour * (used_percent / in_window)
                    } else {
                        0.0
                    }
                }
            };
            let (exhaust_at, before_reset) = if stale {
                (None, false)
            } else {
                project(used_percent, rate, now, w.resets_at.map(|r| r * 1000))
            };
            windows.push(WindowPace {
                label: w.label.clone(),
                window_minutes: w.window_minutes,
                used_percent,
                resets_at: w.resets_at,
                exhaust_at,
                before_reset,
            });
        }
        out.push(CliPace {
            cli_id: st.cli_id,
            tokens_per_hour: tokens * per_hour,
            usd_per_hour: usd * per_hour,
            windows,
        });
    }
    Ok(out)
}

#[tauri::command]
pub async fn usage_pace(app: tauri::AppHandle) -> Result<Vec<CliPace>, String> {
    super::query::with_conn(app, move |c| {
        let settings = crate::settings::load(c)?;
        compute(c, &settings, super::ingest::now_ms())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Budget;
    use crate::usage::{UsageEvent, store};

    const H: i64 = 3_600_000;

    #[test]
    fn projection_de_l_epuisement() {
        let now = 1_000_000_000;
        // 50 % utilisés, 25 %/h : épuisé dans 2 h.
        let (at, before) = project(50.0, 25.0, now, Some(now + 3 * H));
        assert_eq!(at, Some(now + 2 * H));
        assert!(before);
        // Remise à zéro avant l'épuisement : pas d'alerte.
        let (at, before) = project(50.0, 25.0, now, Some(now + H));
        assert_eq!(at, Some(now + 2 * H));
        assert!(!before);
        // Pas de consommation : pas de projection.
        assert_eq!(project(50.0, 0.0, now, Some(now + H)), (None, false));
        // Déjà plein : épuisé maintenant.
        assert_eq!(project(100.0, 10.0, now, Some(now + H)), (Some(now), true));
        // Sans date de remise : projection mais jamais d'alerte.
        assert_eq!(project(10.0, 90.0, now, None), (Some(now + H), false));
    }

    fn ev(ts: i64, input: i64, key: &str) -> UsageEvent {
        UsageEvent {
            cli_id: "claude".into(),
            session_id: "s".into(),
            cwd: "D:/p".into(),
            model: "claude-sonnet-4-5".into(),
            ts,
            input,
            output: 0,
            cache_read: 0,
            cache_write: 0,
            dedup_key: key.into(),
        }
    }

    #[test]
    fn rythme_d_un_budget_en_tokens() {
        let conn = Connection::open_in_memory().unwrap();
        store::init(&conn).unwrap();
        let now = 100 * H;
        // 1 000 tokens il y a 2 h (hors des 30 min), 1 000 tokens il y a 10 min.
        store::upsert_event(&conn, &ev(now - 2 * H, 1_000, "a")).unwrap();
        store::upsert_event(&conn, &ev(now - 600_000, 1_000, "b")).unwrap();
        let mut s = Settings::default();
        s.budgets.insert(
            "claude".into(),
            Budget {
                unit: BudgetUnit::Tokens,
                five_hour: Some(10_000.0),
                week: None,
            },
        );
        let all = compute(&conn, &s, now).unwrap();
        assert_eq!(all.len(), 1);
        let c = &all[0];
        assert_eq!(c.cli_id, "claude");
        // 1 000 tokens sur 30 min = 2 000 par heure.
        assert_eq!(c.tokens_per_hour, 2_000.0);
        let w = &c.windows[0];
        assert!((w.used_percent - 20.0).abs() < 1e-9);
        // 2 000 / 10 000 = 20 %/h : 80 % restants = 4 h.
        assert!(
            w.exhaust_at
                .is_some_and(|at| (at - (now + 4 * H)).abs() < 5)
        );
        // La fenêtre de 5 h se libère 3 h après maintenant (événement vieux de 2 h) : épuisement après.
        assert!(!w.before_reset);
        // Plus de consommation récente : plus de projection.
        let quiet = compute(&conn, &s, now + 3 * H).unwrap();
        assert_eq!(quiet[0].windows[0].exhaust_at, None);
        assert_eq!(quiet[0].tokens_per_hour, 0.0);
    }

    #[test]
    fn epuisement_avant_la_remise_a_zero() {
        let conn = Connection::open_in_memory().unwrap();
        store::init(&conn).unwrap();
        let now = 100 * H;
        store::upsert_event(&conn, &ev(now - 4 * H, 100, "a")).unwrap();
        store::upsert_event(&conn, &ev(now - 600_000, 4_000, "b")).unwrap();
        let mut s = Settings::default();
        s.budgets.insert(
            "claude".into(),
            Budget {
                unit: BudgetUnit::Tokens,
                five_hour: Some(10_000.0),
                week: None,
            },
        );
        let w = &compute(&conn, &s, now).unwrap()[0].windows[0];
        // 8 000 tokens/h : 5 900 restants = 44 min, bien avant la libération (dans 1 h).
        assert!((w.used_percent - 41.0).abs() < 1e-9);
        assert!(w.exhaust_at.is_some_and(|at| at < now + H));
        assert!(w.before_reset);
    }
}
