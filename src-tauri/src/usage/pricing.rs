//! Prix publics par million de tokens, en USD.
//!
//! Source : pages de tarification publiques d'Anthropic et d'OpenAI, relevées de
//! mémoire le 2026-12-11 : à vérifier et à compléter. Les modèles absents de
//! la table (ex. les familles les plus récentes) donnent un coût `None` plutôt
//! qu'une valeur inventée. Les premières entrées gagnent (les plus précises d'abord).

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
    ("opus-4-5", p(5.0, 25.0, 0.5, 6.25)),
    ("opus-4-1", p(15.0, 75.0, 1.5, 18.75)),
    ("opus-4", p(15.0, 75.0, 1.5, 18.75)),
    ("sonnet-4", p(3.0, 15.0, 0.3, 3.75)),
    ("haiku-4-5", p(1.0, 5.0, 0.1, 1.25)),
    ("haiku-3-5", p(0.8, 4.0, 0.08, 1.0)),
    ("gpt-5-mini", p(0.25, 2.0, 0.025, 0.0)),
    ("gpt-5-nano", p(0.05, 0.4, 0.005, 0.0)),
    ("gpt-5", p(1.25, 10.0, 0.125, 0.0)),
];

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
        assert!(price_for("gpt-5-mini").unwrap().input < price_for("gpt-5").unwrap().input);
    }

    #[test]
    fn modele_inconnu() {
        assert_eq!(cost("modele-inconnu", 10, 10, 10, 10), None);
    }
}
