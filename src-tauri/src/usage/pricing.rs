//! Prix publics par million de tokens, en USD.
//!
//! Source : prix officiels Anthropic (skill claude-api, cache du 2026-11-03) ;
//! entrées OpenAI conservées ; Grok et Gemini relevés le 2026-12-12 (détail
//! en commentaire de chaque bloc). Les modèles absents de la table (dont
//! `gpt-6-luna`) donnent un coût `None` : on ne devine pas de prix. Les
//! premières entrées gagnent (les plus précises d'abord).

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Price {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
}

const fn p(input: f64, output: f64, cache_read: f64, cache_write: f64) -> Price {
    Price {
        input,
        output,
        cache_read,
        cache_write,
    }
}

/// (fragment du nom de modèle en minuscules, prix)
const TABLE: &[(&str, Price)] = &[
    ("fable-5-2", p(8.0, 40.0, 0.20, 10.0)),
    ("fable-5-1", p(10.0, 50.0, 1.0, 12.5)),
    ("fable-5", p(10.0, 50.0, 1.0, 12.5)),
    ("opus-5-5", p(4.0, 20.0, 0.20, 5.0)),
    ("opus-5", p(5.0, 25.0, 0.5, 6.25)),
    ("opus-4-8", p(5.0, 25.0, 0.5, 6.25)),
    ("opus-4-7", p(5.0, 25.0, 0.5, 6.25)),
    ("opus-4-6", p(5.0, 25.0, 0.5, 6.25)),
    ("opus-4-5", p(5.0, 25.0, 0.5, 6.25)),
    ("opus-4-1", p(15.0, 75.0, 1.5, 18.75)),
    ("opus-4", p(15.0, 75.0, 1.5, 18.75)),
    ("sonnet-5-5", p(2.0, 10.0, 0.10, 2.5)),
    ("sonnet-5", p(2.0, 10.0, 0.2, 2.5)),
    ("sonnet-4-6", p(3.0, 15.0, 0.3, 3.75)),
    ("sonnet-4-5", p(3.0, 15.0, 0.3, 3.75)),
    ("sonnet-4", p(3.0, 15.0, 0.3, 3.75)),
    ("haiku-5-5", p(0.10, 0.50, 0.01, 0.125)),
    ("haiku-4-5", p(1.0, 5.0, 0.1, 1.25)),
    ("gpt-5-mini", p(0.25, 2.0, 0.025, 0.0)),
    ("gpt-5-nano", p(0.05, 0.4, 0.005, 0.0)),
    ("gpt-5", p(1.25, 10.0, 0.125, 0.0)),
    // Grok (xAI / SpaceXSI), relevé le 2026-12-12.
    // Sources : https://docs.grok.com/build/agents-window/models-and-pricing
    // (modèles « Grok Build », dont `-build` et `-build-fast`, ce dernier étant
    // la variante « Fast ») et https://docs.x.ai/developers/models (API).
    // Tarif de base, sous 200k tokens de prompt : au-delà, l'API facture le
    // double pour toute la requête, ce qui n'est pas modélisé (le coût
    // affiché peut être sous-estimé sur de longs contextes). Pas de tarif
    // d'écriture de cache publié : 0.
    ("grok-4.7-build-fast", p(4.0, 12.0, 1.0, 0.0)),
    ("grok-4.7-fast", p(4.0, 12.0, 1.0, 0.0)),
    ("grok-4.7", p(2.0, 6.0, 0.5, 0.0)),
    ("grok-4.6-build-fast", p(4.0, 12.0, 1.0, 0.0)),
    ("grok-4.6-fast", p(4.0, 12.0, 1.0, 0.0)),
    ("grok-4.6", p(2.0, 6.0, 0.5, 0.0)),
    ("grok-4.5-build-fast", p(4.0, 18.0, 1.0, 0.0)),
    ("grok-4.5-fast", p(4.0, 18.0, 1.0, 0.0)),
    ("grok-4.5", p(2.0, 6.0, 0.5, 0.0)), // API : lecture de cache à 0,30
    ("grok-4.3", p(1.25, 2.5, 0.2, 0.0)),
    ("grok-4.20", p(1.25, 2.5, 0.2, 0.0)),
    // Gemini (API payante, palier standard), relevé le 2026-12-12 sur
    // https://ai.google.dev/gemini-api/docs/pricing (cache : « context caching
    // price », implicite seulement donc écriture 0). Gemini 3.8 et 3.6 Flash :
    // tarif valable jusqu'au 2026-12-31, puis 1,50 / 7,50 / 0,15. Gemini 3.1 Pro :
    // tarif des prompts <= 200k tokens (4 / 18 / 0,40 au-delà, non modélisé).
    // Gemini 2.5 Pro et Flash, 3 Pro : absents de la page, donc `None`.
    ("gemini-4-carbon", p(4.0, 20.0, 0.20, 0.0)),
    ("gemini-4-argon", p(4.0, 20.0, 0.20, 0.0)),
    ("gemini-4-neon", p(3.0, 15.0, 0.15, 0.0)),
    ("gemini-4-hydrogen", p(1.5, 7.5, 0.075, 0.0)),
    ("gemini-3.8-flash", p(0.75, 3.75, 0.075, 0.0)),
    ("gemini-3.6-flash", p(0.75, 3.75, 0.075, 0.0)),
    ("gemini-3.5-flash-lite", p(0.30, 2.5, 0.03, 0.0)),
    ("gemini-3.1-flash-lite", p(0.25, 1.5, 0.025, 0.0)),
    ("gemini-3.1-pro", p(2.0, 12.0, 0.20, 0.0)),
    ("gemini-3-flash", p(0.50, 3.0, 0.05, 0.0)),
    ("gemini-2.5-flash-lite", p(0.10, 0.40, 0.01, 0.0)),
];

/// Nom complet probable d'un alias de modèle de CLI (`haiku`, `sonnet`, `opus`,
/// `fable` : dernière version connue de la table). Les autres noms sont rendus tels quels.
pub fn resolve_alias(model: &str) -> String {
    match model.trim().to_lowercase().as_str() {
        "haiku" => "claude-haiku-5-5".into(),
        "sonnet" => "claude-sonnet-5-5".into(),
        "opus" => "claude-opus-5-5".into(),
        "fable" => "claude-fable-5-2".into(),
        _ => model.trim().to_string(),
    }
}

pub fn price_for(model: &str) -> Option<Price> {
    let m = model.to_lowercase();
    TABLE.iter().find(|(k, _)| m.contains(k)).map(|(_, p)| *p)
}

/// Coût en USD, ou `None` si le modèle est inconnu.
pub fn cost(
    model: &str,
    input: i64,
    output: i64,
    cache_read: i64,
    cache_write: i64,
) -> Option<f64> {
    let pr = price_for(model)?;
    let t = |n: i64, per_m: f64| n as f64 * per_m / 1_000_000.0;
    Some(
        t(input, pr.input)
            + t(output, pr.output)
            + t(cache_read, pr.cache_read)
            + t(cache_write, pr.cache_write),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calcul_du_cout() {
        // 1 M entrée + 1 M sortie + 1 M lecture cache + 1 M écriture cache
        let c = cost(
            "claude-sonnet-4-5",
            1_000_000,
            1_000_000,
            1_000_000,
            1_000_000,
        )
        .unwrap();
        assert!((c - (3.0 + 15.0 + 0.3 + 3.75)).abs() < 1e-9);
        let c = cost("claude-opus-4-5-20251101", 2_000_000, 0, 0, 0).unwrap();
        assert!((c - 10.0).abs() < 1e-9);
        assert_eq!(price_for("claude-opus-5-5-x").unwrap().input, 4.0);
        assert_eq!(price_for("claude-opus-5-1").unwrap().input, 5.0);
        assert_eq!(price_for("fable-5-2").unwrap().output, 40.0);
        assert_eq!(price_for("claude-haiku-5-5").unwrap().cache_write, 0.125);
        assert!(price_for("gpt-5-mini").unwrap().input < price_for("gpt-5").unwrap().input);
    }

    #[test]
    fn alias_de_cli() {
        assert_eq!(price_for(&resolve_alias("haiku")).unwrap().input, 0.10);
        assert_eq!(price_for(&resolve_alias(" Sonnet ")).unwrap().input, 2.0);
        assert_eq!(price_for(&resolve_alias("opus")).unwrap().input, 4.0);
        assert_eq!(resolve_alias("gpt-6-luna"), "gpt-6-luna");
    }

    #[test]
    fn grok_et_gemini() {
        // Les variantes « Fast » passent avant le modèle de base.
        assert_eq!(price_for("grok-4.7-build").unwrap().output, 6.0);
        assert_eq!(price_for("grok-4.7-build-fast").unwrap().output, 12.0);
        assert_eq!(price_for("grok-4.5-build-fast").unwrap().output, 18.0);
        assert_eq!(price_for("grok-4.20-0309-reasoning").unwrap().input, 1.25);
        assert_eq!(price_for("gemini-3.5-flash-lite").unwrap().input, 0.30);
        assert_eq!(price_for("gemini-3.6-flash").unwrap().cache_read, 0.075);
        let c = cost("grok-4.7-build", 1_000_000, 1_000_000, 1_000_000, 0).unwrap();
        assert!((c - 8.5).abs() < 1e-9);
        // Absents de la page de prix : coût non estimé.
        assert_eq!(cost("gemini-2.5-pro", 10, 10, 0, 0), None);
        assert_eq!(cost("grok-5", 10, 10, 0, 0), None);
    }

    #[test]
    fn modele_inconnu() {
        assert_eq!(cost("modele-inconnu", 10, 10, 10, 10), None);
        assert_eq!(cost("gpt-6-luna", 10, 10, 10, 10), None);
    }
}
