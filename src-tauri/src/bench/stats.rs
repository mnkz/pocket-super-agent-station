//! Agrégation des résultats : moyennes, écart type, variation des tokens par
//! rapport à la baseline, taux de réussite, modèles utilisés et export Markdown.

use super::store::BenchResult;
use serde::Serialize;
use std::collections::BTreeMap;

pub const BASELINE: &str = "baseline";
pub const OPTIMIZED: &str = "optimized";
pub const ROUTED: &str = "routed";

/// Ordre d'affichage des variantes ; les inconnues suivent par ordre alphabétique.
const ORDER: [&str; 15] = [
    BASELINE,
    OPTIMIZED,
    ROUTED,
    "lean",
    "lean-skills",
    "bare",
    "lean-effort",
    "lean-effort-routed",
    "short-prompt",
    "ponytail",
    "lean-effort-routed-ponytail",
    "lean-effort-routed-compact",
    "model-light",
    "model-standard",
    "model-heavy",
];

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub n: usize,
    pub tokens_mean: f64,
    /// Écart type d'échantillon (0 pour une seule mesure).
    pub tokens_std: f64,
    /// Décomposition des tokens (moyennes) : neufs = entrée non cachée + sortie,
    /// cache lu, cache écrit. Leur somme est `tokens_mean`.
    pub fresh_mean: f64,
    pub cache_read_mean: f64,
    pub cache_write_mean: f64,
    pub duration_mean_ms: f64,
    pub successes: usize,
    /// Entre 0 et 1.
    pub success_rate: f64,
    /// Coût moyen en $ (champ de la CLI ou estimé), `None` si inconnu.
    pub cost_mean: Option<f64>,
    /// Modèles réellement utilisés, sans doublon (vide si inconnu).
    pub models: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub task_id: String,
    pub cli_id: String,
    pub variants: BTreeMap<String, Stats>,
    /// Variation des tokens de chaque variante par rapport à la baseline, en %
    /// et signée : moins = moins de tokens. Absente sans baseline.
    pub variations: BTreeMap<String, f64>,
    /// Idem pour le coût (indicateur principal), quand les deux coûts sont connus.
    pub cost_variations: BTreeMap<String, f64>,
}

/// Une variante comparée à la baseline, sur les groupes qui ont les deux.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VariantSummary {
    pub tokens: f64,
    pub baseline_tokens: f64,
    /// Décomposition des tokens de la variante et de la baseline : neufs
    /// (entrée non cachée + sortie), cache lu, cache écrit.
    pub fresh: f64,
    pub baseline_fresh: f64,
    pub cache_read: f64,
    pub baseline_cache_read: f64,
    pub cache_write: f64,
    pub baseline_cache_write: f64,
    /// (variante − baseline) / baseline, en %, signée (moins = moins de tokens).
    pub variation_pct: Option<f64>,
    pub cost: Option<f64>,
    pub baseline_cost: Option<f64>,
    pub cost_variation_pct: Option<f64>,
    pub duration_ms: f64,
    pub baseline_duration_ms: f64,
    pub success_rate: Option<f64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub runs: usize,
    pub success_baseline: Option<f64>,
    /// Une entrée par variante autre que la baseline.
    pub by_variant: BTreeMap<String, VariantSummary>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Aggregate {
    pub groups: Vec<Group>,
    pub summary: Summary,
    /// Variantes présentes, dans l'ordre d'affichage.
    pub variant_order: Vec<String>,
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
    let costs: Vec<f64> = rows.iter().filter_map(|r| r.cost_usd).collect();
    let successes = rows.iter().filter(|r| r.success).count();
    let mut models: Vec<String> = Vec::new();
    for r in rows {
        if !r.model.is_empty() && !models.contains(&r.model) {
            models.push(r.model.clone());
        }
    }
    Stats {
        n: rows.len(),
        tokens_mean: mean(&tokens),
        tokens_std: std_dev(&tokens),
        fresh_mean: mean(
            &rows
                .iter()
                .map(|r| (r.input + r.output) as f64)
                .collect::<Vec<_>>(),
        ),
        cache_read_mean: mean(&rows.iter().map(|r| r.cache_read as f64).collect::<Vec<_>>()),
        cache_write_mean: mean(
            &rows
                .iter()
                .map(|r| r.cache_write as f64)
                .collect::<Vec<_>>(),
        ),
        duration_mean_ms: mean(&durations),
        successes,
        success_rate: if rows.is_empty() {
            0.0
        } else {
            successes as f64 / rows.len() as f64
        },
        cost_mean: (!costs.is_empty()).then(|| mean(&costs)),
        models,
    }
}

/// Variation signée en % de `value` par rapport à `base` (moins = moins de
/// tokens). `None` si la base est nulle.
pub fn variation_pct(base: f64, value: f64) -> Option<f64> {
    (base > 0.0).then(|| (value - base) / base * 100.0)
}

fn rate(rows: &[&BenchResult]) -> Option<f64> {
    (!rows.is_empty()).then(|| rows.iter().filter(|r| r.success).count() as f64 / rows.len() as f64)
}

fn rank(v: &str) -> (usize, String) {
    (
        ORDER.iter().position(|o| *o == v).unwrap_or(ORDER.len()),
        v.to_string(),
    )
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
        let mut variations = BTreeMap::new();
        let mut cost_variations = BTreeMap::new();
        if let Some(b) = variants.get(BASELINE) {
            for (v, s) in &variants {
                if v == BASELINE {
                    continue;
                }
                if let Some(p) = variation_pct(b.tokens_mean, s.tokens_mean) {
                    variations.insert(v.clone(), p);
                }
                if let (Some(bc), Some(sc)) = (b.cost_mean, s.cost_mean)
                    && let Some(p) = variation_pct(bc, sc)
                {
                    cost_variations.insert(v.clone(), p);
                }
            }
        }
        groups.push(Group {
            task_id,
            cli_id,
            variants,
            variations,
            cost_variations,
        });
    }
    let of = |v: &str| rows.iter().filter(|r| r.variant == v).collect::<Vec<_>>();
    let mut names: Vec<String> = Vec::new();
    for r in rows {
        if !names.contains(&r.variant) {
            names.push(r.variant.clone());
        }
    }
    names.sort_by_key(|v| rank(v));
    let mut by_variant = BTreeMap::new();
    for v in names.iter().filter(|v| *v != BASELINE) {
        let (mut tv, mut tb, mut dv, mut db) = (0.0, 0.0, 0.0, 0.0);
        let (mut fv, mut fb, mut rv, mut rb, mut wv, mut wb) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let (mut cv, mut cb, mut all_cost) = (0.0, 0.0, true);
        for g in &groups {
            if let (Some(b), Some(s)) = (g.variants.get(BASELINE), g.variants.get(v)) {
                tv += s.tokens_mean;
                tb += b.tokens_mean;
                fv += s.fresh_mean;
                fb += b.fresh_mean;
                rv += s.cache_read_mean;
                rb += b.cache_read_mean;
                wv += s.cache_write_mean;
                wb += b.cache_write_mean;
                dv += s.duration_mean_ms;
                db += b.duration_mean_ms;
                match (b.cost_mean, s.cost_mean) {
                    (Some(b), Some(s)) => {
                        cb += b;
                        cv += s;
                    }
                    _ => all_cost = false,
                }
            }
        }
        let paired = tb > 0.0 || tv > 0.0;
        by_variant.insert(
            v.clone(),
            VariantSummary {
                tokens: tv,
                baseline_tokens: tb,
                fresh: fv,
                baseline_fresh: fb,
                cache_read: rv,
                baseline_cache_read: rb,
                cache_write: wv,
                baseline_cache_write: wb,
                variation_pct: variation_pct(tb, tv),
                cost: (paired && all_cost).then_some(cv),
                baseline_cost: (paired && all_cost).then_some(cb),
                cost_variation_pct: if all_cost {
                    variation_pct(cb, cv)
                } else {
                    None
                },
                duration_ms: dv,
                baseline_duration_ms: db,
                success_rate: rate(&of(v)),
            },
        );
    }
    Aggregate {
        groups,
        summary: Summary {
            runs: rows.len(),
            success_baseline: rate(&of(BASELINE)),
            by_variant,
        },
        variant_order: names,
    }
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

/// Variation signée avec un signe explicite : « −12 % », « +5 % », « 0 % ».
pub fn variation_label(v: Option<f64>) -> String {
    v.map_or_else(
        || "—".into(),
        |p| {
            let r = p.round();
            if r < 0.0 {
                format!("−{:.0} %", r.abs())
            } else if r > 0.0 {
                format!("+{r:.0} %")
            } else {
                "0 %".into()
            }
        },
    )
}

/// Tableau Markdown pour le README. `title` donne le nom d'une tâche.
pub fn markdown(agg: &Aggregate, lang: &str, title: &dyn Fn(&str) -> String) -> String {
    let fr = lang != "en";
    let s = &agg.summary;
    let others: Vec<&String> = agg
        .variant_order
        .iter()
        .filter(|v| *v != BASELINE)
        .collect();
    let has_cost = agg
        .groups
        .iter()
        .any(|g| g.variants.values().any(|s| s.cost_mean.is_some()));
    let mut h: Vec<String> = vec![if fr { "Tâche" } else { "Task" }.into(), "CLI".into()];
    if has_cost {
        for v in &agg.variant_order {
            h.push(format!("{} {v}", if fr { "Coût" } else { "Cost" }));
        }
    }
    for v in &agg.variant_order {
        h.push(format!("Tokens {v}"));
    }
    if has_cost {
        h.push(
            if fr {
                "Variation du coût"
            } else {
                "Cost change"
            }
            .into(),
        );
    }
    h.push(
        if fr {
            "Variation des tokens"
        } else {
            "Token change"
        }
        .into(),
    );
    h.push(if fr { "Durée" } else { "Duration" }.into());
    h.push(if fr { "Réussite" } else { "Success" }.into());
    let mut out = String::new();
    out.push_str(if fr {
        "### Banc de mesure\n\n"
    } else {
        "### Benchmark\n\n"
    });
    let mut lines: Vec<String> = Vec::new();
    for v in &others {
        let Some(vs) = s.by_variant.get(*v) else {
            continue;
        };
        let Some(p) = vs.variation_pct else { continue };
        // Le coût est l'indicateur principal, les tokens bruts viennent après.
        let mut line = String::new();
        if let Some(c) = vs.cost_variation_pct {
            line.push_str(&format!(
                "{} {}, ",
                variation_label(Some(c)),
                if fr { "de coût" } else { "cost" },
            ));
        }
        line.push_str(&format!(
            "{} {}, {} {} → {}",
            variation_label(Some(p)),
            if fr { "de tokens" } else { "tokens" },
            if fr { "réussite" } else { "success" },
            pct(s.success_baseline),
            pct(vs.success_rate)
        ));
        lines.push(if others.len() > 1 {
            format!("{v} : {line}")
        } else {
            line
        });
    }
    let headline = if lines.is_empty() {
        if fr {
            "Pas assez de mesures"
        } else {
            "Not enough data"
        }
        .to_string()
    } else {
        lines.join(" · ")
    };
    out.push_str(&format!("**{headline}**\n\n"));
    out.push_str(&format!("| {} |\n", h.join(" | ")));
    out.push_str(&format!(
        "|---|---{}|--:|--:|--:|{}\n",
        "|--:".repeat(agg.variant_order.len() * if has_cost { 2 } else { 1 }),
        if has_cost { "--:|" } else { "" }
    ));
    for g in &agg.groups {
        let cell = |v: &String| {
            g.variants.get(v).map_or_else(
                || "—".to_string(),
                |s| {
                    let split = format!(
                        " [{} / {} / {}]",
                        tokens_label(s.fresh_mean),
                        tokens_label(s.cache_read_mean),
                        tokens_label(s.cache_write_mean)
                    );
                    let t = if s.n > 1 {
                        format!(
                            "{} ± {}",
                            tokens_label(s.tokens_mean),
                            tokens_label(s.tokens_std)
                        )
                    } else {
                        tokens_label(s.tokens_mean)
                    };
                    let t = format!("{t}{split}");
                    if s.models.is_empty() {
                        t
                    } else {
                        format!("{t} ({})", s.models.join(", "))
                    }
                },
            )
        };
        let var: Vec<String> = others
            .iter()
            .map(|v| {
                let l = variation_label(g.variations.get(*v).copied());
                if others.len() > 1 {
                    format!("{v} {l}")
                } else {
                    l
                }
            })
            .collect();
        let dur: Vec<String> = agg
            .variant_order
            .iter()
            .map(|v| {
                g.variants
                    .get(v)
                    .map_or("—".into(), |s| secs(s.duration_mean_ms))
            })
            .collect();
        let ok: Vec<String> = agg
            .variant_order
            .iter()
            .map(|v| pct(g.variants.get(v).map(|s| s.success_rate)))
            .collect();
        let cells: Vec<String> = agg.variant_order.iter().map(cell).collect();
        let mut head = format!("| {} | {} |", title(&g.task_id), g.cli_id);
        if has_cost {
            for v in &agg.variant_order {
                head.push_str(&format!(
                    " {} |",
                    g.variants
                        .get(v)
                        .and_then(|s| s.cost_mean)
                        .map_or("—".to_string(), |c| format!("{c:.3} $"))
                ));
            }
        }
        let cost_var = if has_cost {
            let l: Vec<String> = others
                .iter()
                .map(|v| {
                    let l = variation_label(g.cost_variations.get(*v).copied());
                    if others.len() > 1 {
                        format!("{v} {l}")
                    } else {
                        l
                    }
                })
                .collect();
            format!(" {} |", l.join(" ; "))
        } else {
            String::new()
        };
        out.push_str(&format!(
            "{head} {} |{cost_var} {} | {} | {} |\n",
            cells.join(" | "),
            var.join(" ; "),
            dur.join(" → "),
            ok.join(" → ")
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
            model: String::new(),
            src_loc: None,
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
    fn moyennes_ecart_type_et_variation() {
        let agg = aggregate(&sample());
        let a = &agg.groups[0];
        let b = &a.variants[BASELINE];
        assert_eq!(b.n, 2);
        assert_eq!(b.tokens_mean, 110.0);
        assert!((b.tokens_std - 14.142135).abs() < 1e-4);
        assert_eq!(b.duration_mean_ms, 2000.0);
        assert_eq!(b.success_rate, 0.5);
        assert_eq!(a.variants[OPTIMIZED].tokens_std, 0.0);
        // Variation signée : moins de tokens = négatif.
        assert!((a.variations[OPTIMIZED] + 45.4545).abs() < 1e-3);
        assert_eq!(agg.groups[1].variations[OPTIMIZED], -50.0);
        // « c » n'a qu'une variante : pas de variation.
        assert!(agg.groups[2].variations.is_empty());
    }

    #[test]
    fn resume_global_par_variante() {
        let s = aggregate(&sample()).summary;
        assert_eq!(s.runs, 7);
        let o = &s.by_variant[OPTIMIZED];
        // Groupes comparables a et b : 110 + 200 contre 60 + 100.
        assert_eq!((o.baseline_tokens, o.tokens), (310.0, 160.0));
        assert!((o.variation_pct.unwrap() + 48.387).abs() < 1e-2);
        // Réussite pooled : baseline 3/4, optimized 3/3.
        assert_eq!(s.success_baseline, Some(0.75));
        assert_eq!(o.success_rate, Some(1.0));
        assert_eq!(o.cost, None);
    }

    #[test]
    fn variation_signee_et_etiquettes() {
        assert_eq!(variation_pct(0.0, 5.0), None);
        assert_eq!(variation_pct(100.0, 150.0), Some(50.0));
        assert_eq!(variation_pct(100.0, 60.0), Some(-40.0));
        assert_eq!(variation_label(Some(-12.6)), "−13 %");
        assert_eq!(variation_label(Some(12.6)), "+13 %");
        assert_eq!(variation_label(Some(0.2)), "0 %");
        assert_eq!(variation_label(None), "—");
        let s = aggregate(&[]).summary;
        assert!(s.by_variant.is_empty());
        assert_eq!(s.success_baseline, None);
    }

    #[test]
    fn modeles_et_cout_par_variante() {
        let mut rows = sample();
        rows.push(row("a", ROUTED, 30, 500, true));
        rows.push(row("b", ROUTED, 50, 500, true));
        for r in &mut rows {
            r.cost_usd = Some(if r.variant == ROUTED { 0.01 } else { 0.10 });
            r.model = if r.variant == ROUTED {
                "claude-haiku".into()
            } else {
                "claude-sonnet".into()
            };
        }
        let agg = aggregate(&rows);
        assert_eq!(agg.variant_order, [BASELINE, OPTIMIZED, ROUTED]);
        assert_eq!(agg.groups[0].variants[ROUTED].models, ["claude-haiku"]);
        let r = &agg.summary.by_variant[ROUTED];
        assert!((r.cost_variation_pct.unwrap() + 90.0).abs() < 1e-6);
        let md = markdown(&agg, "fr", &|id| id.to_string());
        assert!(md.contains("Variation des tokens") && !md.contains("Économie"));
        assert!(
            md.contains("(claude-haiku)") && md.contains("routed −"),
            "{md}"
        );
        // Le coût passe avant les tokens dans l'en-tête et le tableau.
        assert!(md.contains("−90 % de coût, "), "{md}");
        assert!(md.contains("Coût baseline") && md.contains("Variation du coût"));
        assert!(
            md.contains("0.100 $") && md.contains("[110 / 0 / 0]"),
            "{md}"
        );
    }

    #[test]
    fn decomposition_des_tokens() {
        let mut rows = vec![row("a", BASELINE, 0, 1, true), row("a", "lean", 0, 1, true)];
        rows[0].input = 100;
        rows[0].output = 50;
        rows[0].cache_read = 1000;
        rows[0].cache_write = 200;
        rows[0].tokens = 1350;
        rows[1].input = 10;
        rows[1].output = 40;
        rows[1].cache_read = 300;
        rows[1].cache_write = 100;
        rows[1].tokens = 450;
        let agg = aggregate(&rows);
        let b = &agg.groups[0].variants[BASELINE];
        assert_eq!(
            (b.fresh_mean, b.cache_read_mean, b.cache_write_mean),
            (150.0, 1000.0, 200.0)
        );
        let l = &agg.summary.by_variant["lean"];
        assert_eq!((l.fresh, l.cache_read, l.cache_write), (50.0, 300.0, 100.0));
        assert_eq!(
            l.baseline_fresh + l.baseline_cache_read + l.baseline_cache_write,
            1350.0
        );
        assert_eq!(agg.variant_order, [BASELINE, "lean"]);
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
        assert!(en.contains("Token change"));
    }
}
