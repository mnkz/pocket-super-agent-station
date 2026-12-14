//! Quotas : dernier `rate_limits` connu (Codex), sinon budget optionnel des
//! réglages calculé sur fenêtre glissante (5 h et 7 jours).
//! Pour un budget en tokens : entrée + sortie + écriture cache (la lecture de
//! cache n'est pas comptée). Pour un budget en USD : coût estimé.

use super::pricing;
use super::store::{self, db_err};
use crate::settings::{Budget, BudgetUnit, Settings};
use rusqlite::Connection;
use serde::Serialize;

pub const FIVE_HOURS_MS: i64 = 5 * 3_600_000;
pub const WEEK_MS: i64 = 7 * 86_400_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Cli,
    Budget,
    /// Quota hebdo de référence des réglages (estimation, jamais un quota réel).
    Reference,
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWindow {
    /// `5h`, `week` (budget) ou `primary`, `secondary` (CLI).
    pub label: String,
    pub window_minutes: i64,
    pub used_percent: f64,
    /// Secondes depuis l'epoch.
    pub resets_at: Option<i64>,
    pub used: Option<f64>,
    pub limit: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaStatus {
    pub cli_id: String,
    pub source: Source,
    /// Faux pour les CLI dont les journaux ne sont pas lus (Grok).
    pub supported: bool,
    /// Vrai si une fenêtre du CLI est déjà remise à zéro depuis la dernière mesure.
    pub stale: bool,
    /// Pour `Source::Reference` : date (ms) du quota réel qui a calibré la
    /// référence ; `None` = valeur saisie ou valeur par défaut.
    pub reference_calibrated_at: Option<i64>,
    pub windows: Vec<QuotaWindow>,
}

pub fn percent(used: f64, limit: f64) -> f64 {
    if limit <= 0.0 {
        0.0
    } else {
        used / limit * 100.0
    }
}

/// Consommation d'un CLI sur `(now - window, now]` et date du plus ancien événement.
pub fn window_usage(
    conn: &Connection,
    cli: &str,
    unit: BudgetUnit,
    window_ms: i64,
    now: i64,
) -> Result<(f64, Option<i64>), String> {
    let mut stmt = conn
        .prepare(
            "SELECT model, SUM(input), SUM(output), SUM(cache_read), SUM(cache_write), MIN(ts)
             FROM usage_events WHERE cli_id = ?1 AND ts > ?2 AND ts <= ?3 GROUP BY model",
        )
        .map_err(db_err)?;
    let rows = stmt
        .query_map(rusqlite::params![cli, now - window_ms, now], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })
        .map_err(db_err)?;
    let (mut used, mut oldest) = (0.0, None::<i64>);
    for row in rows {
        let (model, i, o, cr, cw, min_ts) = row.map_err(db_err)?;
        used += match unit {
            BudgetUnit::Tokens => (i + o + cw) as f64,
            BudgetUnit::Usd => pricing::cost(&model, i, o, cr, cw).unwrap_or(0.0),
        };
        oldest = Some(oldest.map_or(min_ts, |x| x.min(min_ts)));
    }
    Ok((used, oldest))
}

fn budget_windows(
    conn: &Connection,
    cli: &str,
    b: &Budget,
    now: i64,
) -> Result<Vec<QuotaWindow>, String> {
    let mut out = Vec::new();
    for (label, limit, win) in [
        ("5h", b.five_hour, FIVE_HOURS_MS),
        ("week", b.week, WEEK_MS),
    ] {
        let Some(limit) = limit.filter(|l| *l > 0.0) else {
            continue;
        };
        let (used, oldest) = window_usage(conn, cli, b.unit, win, now)?;
        out.push(QuotaWindow {
            label: label.into(),
            window_minutes: win / 60_000,
            used_percent: percent(used, limit),
            // La fenêtre se libère quand le plus ancien événement en sort.
            resets_at: oldest.map(|t| (t + win) / 1000),
            used: Some(used),
            limit: Some(limit),
        });
    }
    Ok(out)
}

pub fn status(conn: &Connection, s: &Settings, now: i64) -> Result<Vec<QuotaStatus>, String> {
    let mut out = Vec::new();
    for cli in crate::clis::known_ids() {
        let supported = super::SUPPORTED.contains(&cli);
        let mut st = QuotaStatus {
            cli_id: cli.into(),
            source: Source::None,
            supported,
            stale: false,
            reference_calibrated_at: None,
            windows: Vec::new(),
        };
        if let Some(snap) = store::load_rate(conn, cli)? {
            for (label, w) in [("primary", snap.primary), ("secondary", snap.secondary)] {
                if let Some(w) = w {
                    st.stale |= w.resets_at.is_some_and(|r| r * 1000 < now);
                    st.windows.push(QuotaWindow {
                        label: label.into(),
                        window_minutes: w.window_minutes,
                        used_percent: w.used_percent,
                        resets_at: w.resets_at,
                        used: None,
                        limit: None,
                    });
                }
            }
            if !st.windows.is_empty() {
                st.source = Source::Cli;
            }
        }
        if st.source == Source::None
            && supported
            && let Some(b) = s.budgets.get(cli)
        {
            st.windows = budget_windows(conn, cli, b, now)?;
            if !st.windows.is_empty() {
                st.source = Source::Budget;
            }
        }
        out.push(st);
    }
    Ok(out)
}

/// Pourcentage minimal d'un quota réel pour calibrer la référence (en dessous, trop bruité).
const CALIBRATION_MIN_PERCENT: f64 = 5.0;

/// Quota hebdo de référence déduit d'un quota réel : coût estimé de la fenêtre
/// divisé par la part déjà consommée.
pub fn calibrated_reference(used_percent: f64, window_cost_usd: f64) -> Option<f64> {
    if !used_percent.is_finite() || used_percent < CALIBRATION_MIN_PERCENT || window_cost_usd <= 0.0
    {
        None
    } else {
        Some(window_cost_usd / (used_percent / 100.0))
    }
}

fn calibration_key(cli: &str) -> String {
    format!("calibration.referenceWeek.{cli}")
}

/// Dernière référence calibrée d'un CLI : (USD, date en ms).
fn load_calibration(conn: &Connection, cli: &str) -> Option<(f64, i64)> {
    let raw: String = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            [calibration_key(cli)],
            |r| r.get(0),
        )
        .ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let usd = v.get("usd")?.as_f64().filter(|u| *u > 0.0)?;
    Some((usd, v.get("at")?.as_i64()?))
}

/// Mémorise la référence déduite de chaque quota réel hebdo récent (>= 5 %).
fn calibrate(conn: &Connection, statuses: &[QuotaStatus], now: i64) -> Result<(), String> {
    for st in statuses {
        if st.source != Source::Cli || st.stale {
            continue;
        }
        let Some(w) = st
            .windows
            .iter()
            .find(|w| w.label == "week" || w.window_minutes == WEEK_MS / 60_000)
        else {
            continue;
        };
        let (cost, _) = window_usage(
            conn,
            &st.cli_id,
            BudgetUnit::Usd,
            w.window_minutes * 60_000,
            now,
        )?;
        if let Some(usd) = calibrated_reference(w.used_percent, cost) {
            conn.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                rusqlite::params![
                    calibration_key(&st.cli_id),
                    serde_json::json!({"usd": usd, "at": now}).to_string()
                ],
            )
            .map_err(db_err)?;
        }
    }
    Ok(())
}

/// Comme `status`, mais complète les CLI sans quota connu (ou périmé) par une
/// fenêtre hebdo estimée sur le quota de référence des réglages (`Source::Reference`).
/// Réservé aux affichages en % de coût : jamais utilisé pour les alertes ni le mode nuit.
pub fn status_with_reference(
    conn: &Connection,
    s: &Settings,
    now: i64,
) -> Result<Vec<QuotaStatus>, String> {
    let mut out = status(conn, s, now)?;
    calibrate(conn, &out, now)?;
    for st in &mut out {
        if !st.supported || (st.source != Source::None && !st.stale) {
            continue;
        }
        let (limit, calibrated_at) = match s.reference_week_usd.get(&st.cli_id) {
            Some(v) => ((v.is_finite() && *v > 0.0).then_some(*v), None),
            None => match load_calibration(conn, &st.cli_id) {
                Some((usd, at)) => (Some(usd), Some(at)),
                None => (s.reference_week(&st.cli_id), None),
            },
        };
        let Some(limit) = limit else {
            continue;
        };
        let (used, oldest) = window_usage(conn, &st.cli_id, BudgetUnit::Usd, WEEK_MS, now)?;
        st.windows = vec![QuotaWindow {
            label: "week".into(),
            window_minutes: WEEK_MS / 60_000,
            used_percent: percent(used, limit),
            resets_at: oldest.map(|t| (t + WEEK_MS) / 1000),
            used: Some(used),
            limit: Some(limit),
        }];
        st.source = Source::Reference;
        st.reference_calibrated_at = calibrated_at;
        st.stale = false;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::{RateSnapshot, RateWindow, UsageEvent};

    fn ev(ts: i64, input: i64, output: i64, key: &str) -> UsageEvent {
        UsageEvent {
            cli_id: "claude".into(),
            session_id: "s".into(),
            cwd: "D:/p".into(),
            model: "claude-sonnet-4-5".into(),
            ts,
            input,
            output,
            cache_read: 999,
            cache_write: 0,
            dedup_key: key.into(),
        }
    }

    #[test]
    fn pourcentage() {
        assert_eq!(percent(25.0, 100.0), 25.0);
        assert_eq!(percent(5.0, 0.0), 0.0);
    }

    #[test]
    fn budget_sur_fenetre_glissante() {
        let conn = Connection::open_in_memory().unwrap();
        store::init(&conn).unwrap();
        let now = 10 * WEEK_MS;
        // Hors des 5 h mais dans la semaine ; deux événements dans les 5 h ; un hors semaine.
        store::upsert_event(&conn, &ev(now - 6 * 3_600_000, 100, 100, "a")).unwrap();
        store::upsert_event(&conn, &ev(now - 3_600_000, 50, 50, "b")).unwrap();
        store::upsert_event(&conn, &ev(now - 1000, 10, 10, "c")).unwrap();
        store::upsert_event(&conn, &ev(now - WEEK_MS - 1, 5000, 5000, "d")).unwrap();
        let (u5, old5) =
            window_usage(&conn, "claude", BudgetUnit::Tokens, FIVE_HOURS_MS, now).unwrap();
        assert_eq!(u5, 120.0); // la lecture de cache n'est pas comptée
        assert_eq!(old5, Some(now - 3_600_000));
        let (uw, _) = window_usage(&conn, "claude", BudgetUnit::Tokens, WEEK_MS, now).unwrap();
        assert_eq!(uw, 320.0);

        let mut s = Settings::default();
        s.budgets.insert(
            "claude".into(),
            Budget {
                unit: BudgetUnit::Tokens,
                five_hour: Some(240.0),
                week: Some(640.0),
            },
        );
        let st = status(&conn, &s, now).unwrap();
        let c = st.iter().find(|x| x.cli_id == "claude").unwrap();
        assert_eq!(c.source, Source::Budget);
        assert_eq!(c.windows[0].used_percent, 50.0);
        assert_eq!(c.windows[1].used_percent, 50.0);
        assert_eq!(
            c.windows[0].resets_at,
            Some((now - 3_600_000 + FIVE_HOURS_MS) / 1000)
        );
        let other = st.iter().find(|x| x.cli_id == "codex").unwrap();
        assert_eq!(other.source, Source::None);
    }

    #[test]
    fn calibration_pure() {
        assert_eq!(calibrated_reference(10.0, 45.0), Some(450.0));
        assert_eq!(calibrated_reference(4.9, 45.0), None);
        assert_eq!(calibrated_reference(5.0, 0.0), None);
        assert_eq!(calibrated_reference(f64::NAN, 45.0), None);
    }

    #[test]
    fn reference_calibree_puis_saisie_prioritaire() {
        let conn = Connection::open_in_memory().unwrap();
        store::init(&conn).unwrap();
        crate::settings::init(&conn).unwrap();
        let now = 10 * WEEK_MS;
        store::upsert_event(&conn, &ev(now - 1000, 1_000_000, 0, "a")).unwrap();
        let cost = pricing::cost("claude-sonnet-4-5", 1_000_000, 0, 999, 0).unwrap();
        store::save_rate(
            &conn,
            "claude",
            &RateSnapshot {
                ts: now,
                primary: None,
                secondary: Some(RateWindow {
                    used_percent: 10.0,
                    window_minutes: 10_080,
                    resets_at: Some(now / 1000 + 3600),
                }),
            },
        )
        .unwrap();
        let s = Settings::default();
        status_with_reference(&conn, &s, now).unwrap();
        assert_eq!(load_calibration(&conn, "claude"), Some((cost * 10.0, now)));
        // Le quota réel expire : la référence calibrée prend le relais, datée.
        let later = now + WEEK_MS;
        let st = status_with_reference(&conn, &s, later).unwrap();
        let c = st.iter().find(|x| x.cli_id == "claude").unwrap();
        assert_eq!(c.source, Source::Reference);
        assert_eq!(c.reference_calibrated_at, Some(now));
        assert!((c.windows[0].limit.unwrap() - cost * 10.0).abs() < 1e-9);
        // Valeur saisie par l'utilisateur : prioritaire, non calibrée.
        let mut s2 = Settings::default();
        s2.reference_week_usd.insert("claude".into(), 7.0);
        let st = status_with_reference(&conn, &s2, later).unwrap();
        let c = st.iter().find(|x| x.cli_id == "claude").unwrap();
        assert_eq!(c.reference_calibrated_at, None);
        assert_eq!(c.windows[0].limit, Some(7.0));
    }

    #[test]
    fn quota_de_reference_en_dernier_recours() {
        let conn = Connection::open_in_memory().unwrap();
        store::init(&conn).unwrap();
        let now = 10 * WEEK_MS;
        // 1 M tokens d'entrée Sonnet : coût connu, converti en % du quota de référence.
        store::upsert_event(&conn, &ev(now - 1000, 1_000_000, 0, "a")).unwrap();
        let cost = pricing::cost("claude-sonnet-4-5", 1_000_000, 0, 999, 0).unwrap();
        let mut s = Settings::default();
        s.reference_week_usd.insert("claude".into(), cost * 4.0);
        s.reference_week_usd.insert("codex".into(), 0.0);
        let st = status_with_reference(&conn, &s, now).unwrap();
        let c = st.iter().find(|x| x.cli_id == "claude").unwrap();
        assert_eq!(c.source, Source::Reference);
        assert!((c.windows[0].used_percent - 25.0).abs() < 1e-6);
        assert_eq!(c.windows[0].label, "week");
        // Désactivé (0) : reste sans quota.
        let codex = st.iter().find(|x| x.cli_id == "codex").unwrap();
        assert_eq!(codex.source, Source::None);
        // Un quota réel prime sur la référence.
        let w = RateWindow {
            used_percent: 40.0,
            window_minutes: 300,
            resets_at: Some(now / 1000 + 3600),
        };
        store::save_rate(
            &conn,
            "claude",
            &RateSnapshot {
                ts: now,
                primary: Some(w),
                secondary: None,
            },
        )
        .unwrap();
        let st = status_with_reference(&conn, &s, now).unwrap();
        let c = st.iter().find(|x| x.cli_id == "claude").unwrap();
        assert_eq!(c.source, Source::Cli);
    }

    #[test]
    fn quota_cli_prioritaire_et_perime() {
        let conn = Connection::open_in_memory().unwrap();
        store::init(&conn).unwrap();
        let w = |p, r| RateWindow {
            used_percent: p,
            window_minutes: 300,
            resets_at: Some(r),
        };
        store::save_rate(
            &conn,
            "codex",
            &RateSnapshot {
                ts: 2,
                primary: Some(w(40.0, 100)),
                secondary: None,
            },
        )
        .unwrap();
        // Un instantané plus ancien n'écrase pas le plus récent.
        store::save_rate(
            &conn,
            "codex",
            &RateSnapshot {
                ts: 1,
                primary: Some(w(90.0, 100)),
                secondary: None,
            },
        )
        .unwrap();
        let st = status(&conn, &Settings::default(), 500_000).unwrap();
        let c = st.iter().find(|x| x.cli_id == "codex").unwrap();
        assert_eq!(c.source, Source::Cli);
        assert_eq!(c.windows[0].used_percent, 40.0);
        assert!(c.stale);
    }
}
