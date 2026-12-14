//! Vue « Toutes les CLI » : consommation normalisée côte à côte, calculée avec
//! les mêmes agrégats que le reste (`query.rs`) : tokens et coût estimé sur
//! aujourd'hui, 7 jours et 30 jours, quota par fenêtre, coût moyen par session
//! et part du cache.

use super::SUPPORTED;
use super::query::{Group, Totals, load_groups, with_conn};
use super::quota::{self, QuotaWindow};
use serde::Serialize;
use std::collections::HashSet;

const DAY_MS: i64 = 86_400_000;

/// CLI connues de l'utilisateur mais sans adaptateur : (id, raison).
/// OpenCode : base SQLite au schéma mouvant, non vérifiable sans la CLI.
/// Antigravity (`agy`) : conversations en SQLite dont les étapes et les
/// métadonnées de génération sont des blobs protobuf non documentés.
const UNTRACKED: [(&str, &str); 2] = [("opencode", "sqlite"), ("agy", "protobuf")];

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Period {
    #[serde(flatten)]
    pub totals: Totals,
    pub sessions: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliRow {
    pub cli_id: String,
    /// Faux pour une CLI sans adaptateur de journaux.
    pub tracked: bool,
    /// Code de la raison (`sqlite`…) quand la CLI n'est pas suivie.
    pub reason: Option<String>,
    pub today: Period,
    pub week: Period,
    pub month: Period,
    /// Coût moyen par session sur `range`, `None` sans session.
    pub avg_cost_usd: Option<f64>,
    /// Part de l'entrée servie par le cache sur `range` (lecture de cache sur
    /// entrée fraîche + lecture + écriture), `None` sans entrée.
    pub cache_share: Option<f64>,
    pub quota: Vec<QuotaWindow>,
    pub quota_stale: bool,
}

fn period(groups: &[Group], cli: &str) -> Period {
    let mut totals = Totals::default();
    let mut sessions = HashSet::new();
    for g in groups.iter().filter(|g| g.cli_id == cli) {
        totals.add(g);
        sessions.insert(&g.session_id);
    }
    Period {
        totals,
        sessions: sessions.len(),
    }
}

fn pick<'a>(range: &str, today: &'a Period, week: &'a Period, month: &'a Period) -> &'a Period {
    match range {
        "today" => today,
        "30d" => month,
        _ => week,
    }
}

pub struct Inputs<'a> {
    pub today: &'a [Group],
    pub week: &'a [Group],
    pub month: &'a [Group],
    pub quotas: &'a [quota::QuotaStatus],
}

pub fn build(inputs: &Inputs, cli_ids: &[&str], range: &str) -> Vec<CliRow> {
    let mut rows: Vec<CliRow> = cli_ids
        .iter()
        .map(|id| {
            let tracked = SUPPORTED.contains(id);
            let (today, week, month) = if tracked {
                (
                    period(inputs.today, id),
                    period(inputs.week, id),
                    period(inputs.month, id),
                )
            } else {
                Default::default()
            };
            let p = pick(range, &today, &week, &month);
            let avg_cost_usd = (p.sessions > 0).then(|| p.totals.cost_usd / p.sessions as f64);
            let served = p.totals.input + p.totals.cache_read + p.totals.cache_write;
            let cache_share = (served > 0).then(|| p.totals.cache_read as f64 / served as f64);
            let q = inputs.quotas.iter().find(|q| q.cli_id == *id);
            CliRow {
                cli_id: (*id).into(),
                tracked,
                reason: UNTRACKED
                    .iter()
                    .find(|(u, _)| u == id)
                    .map(|(_, r)| (*r).into()),
                avg_cost_usd,
                cache_share,
                quota: q.map(|q| q.windows.clone()).unwrap_or_default(),
                quota_stale: q.is_some_and(|q| q.stale),
                today,
                week,
                month,
            }
        })
        .collect();
    // Les CLI suivies d'abord, puis par tokens du mois décroissants.
    rows.sort_by_key(|r| {
        (
            !r.tracked,
            std::cmp::Reverse(r.month.totals.input + r.month.totals.output),
        )
    });
    rows
}

/// `range` : `today`, `7d` ou `30d` (base du coût moyen et de la part du cache).
/// `tz_offset_minutes` : décalage local par rapport à UTC, comme le tableau de bord.
#[tauri::command]
pub async fn usage_by_cli(
    app: tauri::AppHandle,
    range: String,
    tz_offset_minutes: Option<i32>,
) -> Result<Vec<CliRow>, String> {
    if !["today", "7d", "30d"].contains(&range.as_str()) {
        return Err(format!("Période inconnue : {range}"));
    }
    let tz_ms = i64::from(tz_offset_minutes.unwrap_or(0)) * 60_000;
    let now = super::ingest::now_ms();
    let day = (now + tz_ms).div_euclid(DAY_MS);
    let since = move |back: i64| (day - back) * DAY_MS - tz_ms;
    with_conn(app, move |c| {
        let (today, week, month) = (
            load_groups(c, Some(since(0)))?,
            load_groups(c, Some(since(6)))?,
            load_groups(c, Some(since(29)))?,
        );
        let settings = crate::settings::load(c)?;
        let quotas = quota::status(c, &settings, now)?;
        let mut ids = crate::clis::known_ids();
        for (id, _) in UNTRACKED {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        Ok(build(
            &Inputs {
                today: &today,
                week: &week,
                month: &month,
                quotas: &quotas,
            },
            &ids,
            &range,
        ))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::quota::Source;

    fn g(cli: &str, sid: &str, model: &str, input: i64, output: i64, cr: i64) -> Group {
        Group {
            cli_id: cli.into(),
            session_id: sid.into(),
            cwd: "D:/p".into(),
            model: model.into(),
            first_ts: 1,
            last_ts: 2,
            input,
            output,
            cache_read: cr,
            cache_write: 0,
        }
    }

    #[test]
    fn colonnes_par_cli() {
        let today = vec![g("claude", "a", "claude-sonnet-4-5", 100, 10, 300)];
        let week = vec![
            g("claude", "a", "claude-sonnet-4-5", 100, 10, 300),
            g("claude", "b", "claude-sonnet-4-5", 100, 10, 100),
            g("grok", "x", "grok-4.7-build", 1_000_000, 0, 0),
            g("grok", "y", "modele-sans-prix", 10, 10, 0),
        ];
        let month = week.clone();
        let quotas = vec![quota::QuotaStatus {
            cli_id: "codex".into(),
            source: Source::Cli,
            supported: true,
            stale: true,
            reference_calibrated_at: None,
            windows: vec![],
        }];
        let rows = build(
            &Inputs {
                today: &today,
                week: &week,
                month: &month,
                quotas: &quotas,
            },
            &["claude", "codex", "grok", "agy", "opencode"],
            "7d",
        );
        let by = |id: &str| rows.iter().find(|r| r.cli_id == id).unwrap();
        let c = by("claude");
        assert_eq!((c.today.sessions, c.week.sessions), (1, 2));
        assert_eq!(c.week.totals.input, 200);
        // 400 en cache sur 200 + 400 : part du cache 2/3.
        assert!((c.cache_share.unwrap() - 400.0 / 600.0).abs() < 1e-9);
        let one = crate::usage::pricing::cost("claude-sonnet-4-5", 100, 10, 300, 0).unwrap()
            + crate::usage::pricing::cost("claude-sonnet-4-5", 100, 10, 100, 0).unwrap();
        assert!((c.avg_cost_usd.unwrap() - one / 2.0).abs() < 1e-9);
        // Grok suivi : 1 M tokens d'entrée à 2 $.
        assert!((by("grok").week.totals.cost_usd - 2.0).abs() < 1e-9);
        // Modèle sans prix : coût partiel (« non estimé »), tokens comptés.
        assert!(by("grok").week.totals.cost_partial);
        // Codex suivi sans données ; son quota périmé est relayé.
        assert!(by("codex").tracked && by("codex").avg_cost_usd.is_none());
        assert!(by("codex").quota_stale);
        let a = by("agy");
        assert!(!a.tracked && a.reason.as_deref() == Some("protobuf"));
        let o = by("opencode");
        assert!(!o.tracked && o.reason.as_deref() == Some("sqlite"));
        assert_eq!(o.week.sessions, 0);
        // Les CLI suivies passent avant celles qui ne le sont pas.
        assert_eq!(rows.last().unwrap().cli_id, "opencode");
    }

    #[test]
    fn base_du_cout_moyen() {
        let t = vec![g("grok", "a", "grok-4.7-build", 1_000_000, 0, 0)];
        let w = vec![
            g("grok", "a", "grok-4.7-build", 1_000_000, 0, 0),
            g("grok", "b", "grok-4.7-build", 1_000_000, 0, 0),
            g("grok", "c", "grok-4.7-build", 1_000_000, 0, 0),
            g("grok", "d", "grok-4.7-build", 2_000_000, 0, 0),
        ];
        let mk = |range| {
            build(
                &Inputs {
                    today: &t,
                    week: &w,
                    month: &w,
                    quotas: &[],
                },
                &["grok"],
                range,
            )
        };
        assert!((mk("today")[0].avg_cost_usd.unwrap() - 2.0).abs() < 1e-9);
        assert!((mk("7d")[0].avg_cost_usd.unwrap() - 10.0 / 4.0).abs() < 1e-9);
    }
}
