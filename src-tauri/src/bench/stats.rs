//! Agrégation des résultats : moyennes, écart type, % d'économie, taux de
//! réussite, et export Markdown.

use super::store::BenchResult;
use serde::Serialize;
use std::collections::BTreeMap;

pub const BASELINE: &str = "baseline";
pub const OPTIMIZED: &str = "optimized";

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub n: usize,
    pub tokens_mean: f64,
    /// Écart type d'échantillon (0 pour une seule mesure).
    pub tokens_std: f64,
    pub duration_mean_ms: f64,
    pub successes: usize,
    /// Entre 0 et 1.
    pub success_rate: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub task_id: String,
    pub cli_id: String,
    pub variants: BTreeMap<String, Stats>,
    /// (baseline − optimized) / baseline, en %. `None` sans les deux variantes.
    pub savings_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub runs: usize,
    /// Somme des moyennes, sur les groupes qui ont les deux variantes.
    pub tokens_baseline: f64,
    pub tokens_optimized: f64,
    pub tokens_savings_pct: Option<f64>,
    pub duration_baseline_ms: f64,
    pub duration_optimized_ms: f64,
    pub success_baseline: Option<f64>,
    pub success_optimized: Option<f64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Aggregate {
    pub groups: Vec<Group>,
    pub summary: Summary,
}

fn mean(v: &[f64]) -> f64 {
    if v.is_empty() {
        0.0
    } else {
        v.iter().sum::<f64>() / v.len() as f64
    }
}

fn std_dev(v: &[f64]) -> f64 {
    if v.len() < 2 {
        return 0.0;
    }
    let m = mean(v);
    (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (v.len() - 1) as f64).sqrt()
}

fn stats_of(rows: &[&BenchResult]) -> Stats {
    let tokens: Vec<f64> = rows.iter().map(|r| r.tokens as f64).collect();
    let durations: Vec<f64> = rows.iter().map(|r| r.duration_ms as f64).collect();
    let successes = rows.iter().filter(|r| r.success).count();
    Stats {
        n: rows.len(),
        tokens_mean: mean(&tokens),
        tokens_std: std_dev(&tokens),
        duration_mean_ms: mean(&durations),
        successes,
        success_rate: if rows.is_empty() {
            0.0
        } else {
            successes as f64 / rows.len() as f64
        },
    }
}

/// Économie en % (positive = moins de tokens). `None` si la base est nulle.
pub fn savings_pct(baseline: f64, optimized: f64) -> Option<f64> {
    (baseline > 0.0).then(|| (baseline - optimized) / baseline * 100.0)
}

fn rate(rows: &[&BenchResult]) -> Option<f64> {
    (!rows.is_empty()).then(|| rows.iter().filter(|r| r.success).count() as f64 / rows.len() as f64)
}

pub fn aggregate(rows: &[BenchResult]) -> Aggregate {
    let mut by: BTreeMap<(String, String), Vec<&BenchResult>> = BTreeMap::new();
    for r in rows {
        by.entry((r.task_id.clone(), r.cli_id.clone()))
            .or_default()
            .push(r);
    }
    let mut groups = Vec::new();
    for ((task_id, cli_id), list) in by {
        let mut variants = BTreeMap::new();
        for v in list.iter().map(|r| r.variant.clone()) {
            if variants.contains_key(&v) {
                continue;
            }
            let of: Vec<&BenchResult> = list.iter().copied().filter(|r| r.variant == v).collect();
            variants.insert(v, stats_of(&of));
        }
        let savings = match (variants.get(BASELINE), variants.get(OPTIMIZED)) {
            (Some(b), Some(o)) => savings_pct(b.tokens_mean, o.tokens_mean),
            _ => None,
        };
        groups.push(Group {
            task_id,
            cli_id,
            variants,
            savings_pct: savings,
        });
    }
    let (mut tb, mut to, mut db, mut dopt) = (0.0, 0.0, 0.0, 0.0);
    for g in &groups {
        if let (Some(b), Some(o)) = (g.variants.get(BASELINE), g.variants.get(OPTIMIZED)) {
            tb += b.tokens_mean;
            to += o.tokens_mean;
            db += b.duration_mean_ms;
            dopt += o.duration_mean_ms;
        }
    }
    let of = |v: &str| rows.iter().filter(|r| r.variant == v).collect::<Vec<_>>();
    let summary = Summary {
        runs: rows.len(),
        tokens_baseline: tb,
        tokens_optimized: to,
        tokens_savings_pct: savings_pct(tb, to),
        duration_baseline_ms: db,
        duration_optimized_ms: dopt,
        success_baseline: rate(&of(BASELINE)),
        success_optimized: rate(&of(OPTIMIZED)),
    };
    Aggregate { groups, summary }
}

fn tokens_label(n: f64) -> String {
    if n >= 1_000_000.0 {
        format!("{:.2} M", n / 1_000_000.0)
    } else if n >= 1_000.0 {
        format!("{:.1} k", n / 1_000.0)
    } else {
        format!("{n:.0}")
    }
}

fn secs(ms: f64) -> String {
    format!("{:.1} s", ms / 1000.0)
}

fn pct(v: Option<f64>) -> String {
    v.map_or_else(|| "—".into(), |p| format!("{:.0} %", p * 100.0))
}

fn saving_label(v: Option<f64>) -> String {
    v.map_or_else(
        || "—".into(),
        |p| format!("{}{:.0} %", if p > 0.0 { "−" } else { "+" }, p.abs()),
    )
}

/// Tableau Markdown pour le README. `title` donne le nom d'une tâche.
pub fn markdown(agg: &Aggregate, lang: &str, title: &dyn Fn(&str) -> String) -> String {
    let fr = lang != "en";
    let s = &agg.summary;
    let h = if fr {
        [
            "Tâche",
            "CLI",
            "Tokens baseline",
            "Tokens optimized",
            "Économie",
            "Durée",
            "Réussite",
        ]
    } else {
        [
            "Task",
            "CLI",
            "Tokens baseline",
            "Tokens optimized",
            "Savings",
            "Duration",
            "Success",
        ]
    };
    let mut out = String::new();
    out.push_str(if fr {
        "### Banc de mesure\n\n"
    } else {
        "### Benchmark\n\n"
    });
    let headline = match s.tokens_savings_pct {
        Some(p) => format!(
            "{}{:.0} % {}, {} {} → {}",
            if p > 0.0 { "−" } else { "+" },
            p.abs(),
            if fr { "de tokens" } else { "tokens" },
            if fr { "réussite" } else { "success" },
            pct(s.success_baseline),
            pct(s.success_optimized)
        ),
        None => if fr {
            "Pas assez de mesures"
        } else {
            "Not enough data"
        }
        .to_string(),
    };
    out.push_str(&format!("**{headline}**\n\n"));
    out.push_str(&format!("| {} |\n", h.join(" | ")));
    out.push_str("|---|---|--:|--:|--:|--:|--:|\n");
    for g in &agg.groups {
        let b = g.variants.get(BASELINE);
        let o = g.variants.get(OPTIMIZED);
        let tok = |x: Option<&Stats>| {
            x.map_or_else(
                || "—".into(),
                |s| {
                    if s.n > 1 {
                        format!(
                            "{} ± {}",
                            tokens_label(s.tokens_mean),
                            tokens_label(s.tokens_std)
                        )
                    } else {
                        tokens_label(s.tokens_mean)
                    }
                },
            )
        };
        let dur = format!(
            "{} → {}",
            b.map_or("—".into(), |s| secs(s.duration_mean_ms)),
            o.map_or("—".into(), |s| secs(s.duration_mean_ms))
        );
        let ok = format!(
            "{} → {}",
            pct(b.map(|s| s.success_rate)),
            pct(o.map(|s| s.success_rate))
        );
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} |\n",
            title(&g.task_id),
            g.cli_id,
            tok(b),
            tok(o),
            saving_label(g.savings_pct),
            dur,
            ok
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(task: &str, variant: &str, tokens: i64, ms: i64, ok: bool) -> BenchResult {
        BenchResult {
            id: 0,
            run_id: 1,
            task_id: task.into(),
            cli_id: "claude".into(),
            variant: variant.into(),
            rep: 1,
            input: tokens,
            output: 0,
            cache_read: 0,
            cache_write: 0,
            tokens,
            cost_usd: None,
            duration_ms: ms,
            success: ok,
            detail: String::new(),
            source: "cli".into(),
            error: String::new(),
            created_at: 0,
        }
    }

    fn sample() -> Vec<BenchResult> {
        vec![
            row("a", BASELINE, 100, 1000, true),
            row("a", BASELINE, 120, 3000, false),
            row("a", OPTIMIZED, 60, 800, true),
            row("a", OPTIMIZED, 60, 1200, true),
            row("b", BASELINE, 200, 2000, true),
            row("b", OPTIMIZED, 100, 1000, true),
            row("c", BASELINE, 50, 500, true),
        ]
    }

    #[test]
    fn moyennes_ecart_type_et_economie() {
        let agg = aggregate(&sample());
        let a = &agg.groups[0];
        let b = &a.variants[BASELINE];
        assert_eq!(b.n, 2);
        assert_eq!(b.tokens_mean, 110.0);
        assert!((b.tokens_std - 14.142135).abs() < 1e-4);
        assert_eq!(b.duration_mean_ms, 2000.0);
        assert_eq!(b.success_rate, 0.5);
        assert_eq!(a.variants[OPTIMIZED].tokens_std, 0.0);
        let p = a.savings_pct.unwrap();
        assert!((p - 45.4545).abs() < 1e-3);
        assert_eq!(agg.groups[1].savings_pct, Some(50.0));
        // « c » n'a qu'une variante : pas d'économie.
        assert_eq!(agg.groups[2].savings_pct, None);
    }

    #[test]
    fn resume_global() {
        let s = aggregate(&sample()).summary;
        assert_eq!(s.runs, 7);
        // Groupes comparables a et b : 110 + 200 contre 60 + 100.
        assert_eq!(s.tokens_baseline, 310.0);
        assert_eq!(s.tokens_optimized, 160.0);
        assert!((s.tokens_savings_pct.unwrap() - 48.387).abs() < 1e-2);
        // Réussite pooled : baseline 3/4, optimized 3/3.
        assert_eq!(s.success_baseline, Some(0.75));
        assert_eq!(s.success_optimized, Some(1.0));
    }

    #[test]
    fn base_nulle_et_vide() {
        assert_eq!(savings_pct(0.0, 5.0), None);
        assert_eq!(savings_pct(100.0, 150.0), Some(-50.0));
        let s = aggregate(&[]).summary;
        assert_eq!(s.tokens_savings_pct, None);
        assert_eq!(s.success_baseline, None);
    }

    #[test]
    fn export_markdown() {
        let agg = aggregate(&sample());
        let md = markdown(&agg, "fr", &|id| format!("T-{id}"));
        assert!(md.contains("**−48 % de tokens, réussite 75 % → 100 %**"));
        assert!(md.contains("| T-a | claude |"));
        assert!(md.contains("−45 %"));
        let en = markdown(&agg, "en", &|id| id.to_string());
        assert!(en.contains("success 75 % → 100 %") && en.contains("| Task |"));
    }
}
