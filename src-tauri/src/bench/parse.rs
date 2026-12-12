//! Lecture de la sortie JSON des CLI en mode non interactif : tokens, coût,
//! texte de la réponse.

use serde_json::Value;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tokens {
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
}

impl Tokens {
    pub fn total(&self) -> i64 {
        self.input + self.output + self.cache_read + self.cache_write
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parsed {
    /// `None` si la sortie ne donne pas les tokens (repli sur les journaux).
    pub tokens: Option<Tokens>,
    pub cost_usd: Option<f64>,
    pub text: String,
    pub is_error: bool,
    /// Modèle principal de la réponse, s'il figure dans la sortie.
    pub model: Option<String>,
}

fn num(v: &Value, key: &str) -> Option<i64> {
    v.get(key).and_then(Value::as_i64)
}

fn first_num(v: &Value, keys: &[&str]) -> Option<i64> {
    keys.iter().find_map(|k| num(v, k))
}

/// Première valeur JSON exploitable : la sortie entière, sinon la dernière
/// ligne qui en est une.
fn whole_json(stdout: &str) -> Option<Value> {
    serde_json::from_str(stdout.trim()).ok().or_else(|| {
        stdout
            .lines()
            .rev()
            .find_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
    })
}

/// Claude Code : `{"type":"result","result":…,"usage":{…},"total_cost_usd":…}`
/// (ou un tableau d'événements dont le dernier est ce résultat).
fn claude(stdout: &str) -> Parsed {
    let Some(v) = whole_json(stdout) else {
        return Parsed::default();
    };
    let res = match &v {
        Value::Array(a) => a
            .iter()
            .rev()
            .find(|e| e.get("type").and_then(Value::as_str) == Some("result"))
            .cloned()
            .unwrap_or(Value::Null),
        other => other.clone(),
    };
    let tokens = res.get("usage").map(|u| Tokens {
        input: num(u, "input_tokens").unwrap_or(0),
        output: num(u, "output_tokens").unwrap_or(0),
        cache_read: num(u, "cache_read_input_tokens").unwrap_or(0),
        cache_write: num(u, "cache_creation_input_tokens").unwrap_or(0),
    });
    Parsed {
        tokens,
        model: main_model(&res),
        cost_usd: res.get("total_cost_usd").and_then(Value::as_f64),
        text: res
            .get("result")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        is_error: res
            .get("is_error")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }
}

/// Modèle principal d'un résultat Claude Code : `modelUsage` liste chaque
/// modèle utilisé (le petit modèle d'arrière-plan aussi) ; on prend celui qui
/// a coûté le plus, à défaut celui qui a le plus de tokens.
fn main_model(res: &Value) -> Option<String> {
    let usage = res.get("modelUsage")?.as_object()?;
    let weight = |v: &Value| {
        v.get("costUSD").and_then(Value::as_f64).unwrap_or(0.0) * 1e6
            + [
                "inputTokens",
                "outputTokens",
                "cacheReadInputTokens",
                "cacheCreationInputTokens",
            ]
            .iter()
            .filter_map(|k| v.get(k).and_then(Value::as_f64))
            .sum::<f64>()
    };
    usage
        .iter()
        .max_by(|a, b| weight(a.1).total_cmp(&weight(b.1)))
        .map(|(k, _)| k.clone())
}

/// Codex `exec --json` : un événement par ligne ; `turn.completed` porte
/// `usage` (l'entrée inclut le cache lu, qu'on en sépare).
fn codex(stdout: &str) -> Parsed {
    let mut t = Tokens::default();
    let mut seen = false;
    let mut text = String::new();
    let mut is_error = false;
    for line in stdout.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        match v.get("type").and_then(Value::as_str) {
            Some("turn.completed") => {
                if let Some(u) = v.get("usage") {
                    seen = true;
                    let cached = num(u, "cached_input_tokens").unwrap_or(0);
                    t.input += (num(u, "input_tokens").unwrap_or(0) - cached).max(0);
                    t.cache_read += cached;
                    t.output += num(u, "output_tokens").unwrap_or(0);
                }
            }
            Some("item.completed") => {
                if let Some(s) = v
                    .get("item")
                    .and_then(|i| i.get("text"))
                    .and_then(Value::as_str)
                {
                    text.push_str(s);
                    text.push('\n');
                }
            }
            Some("turn.failed" | "error") => is_error = true,
            _ => {}
        }
    }
    Parsed {
        tokens: seen.then_some(t),
        cost_usd: None,
        text,
        is_error,
        model: None,
    }
}

/// Cherche un objet de compteurs de tokens, où qu'il soit (grok, agy).
fn find_usage(v: &Value) -> Option<Tokens> {
    match v {
        Value::Object(m) => {
            let input = first_num(
                v,
                &[
                    "input_tokens",
                    "prompt_tokens",
                    "inputTokens",
                    "promptTokenCount",
                    "prompt",
                ],
            );
            let output = first_num(
                v,
                &[
                    "output_tokens",
                    "completion_tokens",
                    "outputTokens",
                    "candidatesTokenCount",
                    "candidates",
                ],
            );
            if input.is_some() || output.is_some() {
                return Some(Tokens {
                    input: input.unwrap_or(0),
                    output: output.unwrap_or(0),
                    cache_read: first_num(
                        v,
                        &["cache_read_input_tokens", "cached_input_tokens", "cached"],
                    )
                    .unwrap_or(0),
                    cache_write: first_num(v, &["cache_creation_input_tokens"]).unwrap_or(0),
                });
            }
            m.values().find_map(find_usage)
        }
        Value::Array(a) => a.iter().find_map(find_usage),
        _ => None,
    }
}

fn generic(stdout: &str) -> Parsed {
    let Some(v) = whole_json(stdout) else {
        return Parsed::default();
    };
    let text = ["result", "response", "text", "output"]
        .iter()
        .find_map(|k| v.get(k).and_then(Value::as_str))
        .unwrap_or_default()
        .to_string();
    Parsed {
        tokens: find_usage(&v),
        cost_usd: v.get("total_cost_usd").and_then(Value::as_f64),
        text,
        is_error: false,
        model: first_model(&v),
    }
}

/// Premier champ `model` (texte) trouvé dans la sortie, où qu'il soit.
fn first_model(v: &Value) -> Option<String> {
    match v {
        Value::Object(m) => m
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| m.values().find_map(first_model)),
        Value::Array(a) => a.iter().find_map(first_model),
        _ => None,
    }
}

pub fn parse(cli: &str, stdout: &str) -> Parsed {
    use crate::adapters::Output;
    let id = if cli == "fake" { "claude" } else { cli };
    let out = crate::adapters::get(id)
        .and_then(|a| a.headless.as_ref())
        .map_or(Output::Generic, |h| h.output);
    match out {
        Output::Claude => claude(stdout),
        Output::Codex => codex(stdout),
        Output::Generic => generic(stdout),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_objet_et_tableau() {
        let o = r#"{"type":"result","is_error":false,"result":"ok","total_cost_usd":0.05,
            "usage":{"input_tokens":10,"output_tokens":20,"cache_read_input_tokens":300,"cache_creation_input_tokens":4}}"#;
        let p = parse("claude", o);
        assert_eq!(
            p.tokens,
            Some(Tokens {
                input: 10,
                output: 20,
                cache_read: 300,
                cache_write: 4
            })
        );
        assert_eq!(p.cost_usd, Some(0.05));
        assert_eq!(p.text, "ok");
        assert_eq!(p.tokens.unwrap().total(), 334);
        let a = format!(r#"[{{"type":"system"}},{o}]"#);
        assert_eq!(parse("claude", &a).tokens, p.tokens);
    }

    #[test]
    fn claude_modele_principal() {
        let o = r#"{"type":"result","result":"ok","usage":{"input_tokens":1,"output_tokens":1},
            "modelUsage":{"claude-haiku-4-5":{"inputTokens":50,"outputTokens":5,"costUSD":0.001},
            "claude-sonnet-5-5":{"inputTokens":900,"outputTokens":80,"costUSD":0.02}}}"#;
        assert_eq!(
            parse("claude", o).model.as_deref(),
            Some("claude-sonnet-5-5")
        );
        let none = r#"{"type":"result","result":"ok","usage":{"input_tokens":1}}"#;
        assert_eq!(parse("claude", none).model, None);
        let g = r#"{"response":"yo","stats":{"models":{"m":{"tokens":{"prompt":1}}}},"model":"gemini-x"}"#;
        assert_eq!(parse("agy", g).model.as_deref(), Some("gemini-x"));
    }

    #[test]
    fn codex_somme_les_tours_et_separe_le_cache() {
        let out = concat!(
            r#"{"type":"thread.started","thread_id":"x"}"#,
            "\n",
            r#"{"type":"item.completed","item":{"type":"agent_message","text":"salut"}}"#,
            "\n",
            r#"{"type":"turn.completed","usage":{"input_tokens":100,"cached_input_tokens":60,"output_tokens":5}}"#,
            "\n",
            r#"{"type":"turn.completed","usage":{"input_tokens":50,"cached_input_tokens":10,"output_tokens":7}}"#,
            "\n"
        );
        let p = parse("codex", out);
        let t = p.tokens.unwrap();
        assert_eq!((t.input, t.cache_read, t.output), (80, 70, 12));
        assert!(p.text.contains("salut"));
    }

    #[test]
    fn generique_trouve_les_compteurs_imbriques() {
        let g =
            r#"{"response":"yo","stats":{"models":{"m":{"tokens":{"prompt":12,"candidates":3}}}}}"#;
        let p = parse("agy", g);
        let t = p.tokens.unwrap();
        assert_eq!((t.input, t.output), (12, 3));
        assert_eq!(p.text, "yo");
    }

    #[test]
    fn sortie_illisible_sans_tokens() {
        assert_eq!(parse("claude", "boom").tokens, None);
        assert_eq!(parse("codex", "boom").tokens, None);
        assert_eq!(parse("grok", "").tokens, None);
    }
}
