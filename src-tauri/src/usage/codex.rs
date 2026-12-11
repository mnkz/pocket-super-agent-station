//! Journaux Codex : `~/.codex/sessions/AAAA/MM/JJ/rollout-*.jsonl`.
//!
//! `session_meta` donne l'id et le cwd, `turn_context` le modèle et le cwd.
//! `token_count` porte un usage CUMULÉ (`total_token_usage`) : on enregistre
//! la différence avec le cumul précédent, mémorisé entre deux lectures.
//! `input_tokens` inclut les tokens en cache (`cached_input_tokens`), retirés
//! ici pour ne pas les compter deux fois. `rate_limits` donne les quotas.

use super::{RateSnapshot, RateWindow, UsageEvent, time::parse_iso_ms};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    timestamp: Option<String>,
    payload: Option<Payload>,
}

#[derive(Deserialize)]
struct Payload {
    #[serde(rename = "type")]
    kind: Option<String>,
    id: Option<String>,
    cwd: Option<String>,
    model: Option<String>,
    info: Option<Info>,
    rate_limits: Option<Rate>,
}

#[derive(Deserialize)]
struct Info {
    total_token_usage: Option<Tok>,
}

#[derive(Deserialize)]
struct Tok {
    input_tokens: Option<i64>,
    cached_input_tokens: Option<i64>,
    cache_write_input_tokens: Option<i64>,
    output_tokens: Option<i64>,
}

#[derive(Deserialize)]
struct Rate {
    primary: Option<Win>,
    secondary: Option<Win>,
}

#[derive(Deserialize)]
struct Win {
    used_percent: Option<f64>,
    window_minutes: Option<i64>,
    resets_at: Option<i64>,
}

impl From<Win> for RateWindow {
    fn from(w: Win) -> Self {
        RateWindow {
            used_percent: w.used_percent.unwrap_or(0.0),
            window_minutes: w.window_minutes.unwrap_or(0),
            resets_at: w.resets_at,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Totals4 {
    pub input: i64,
    pub cached: i64,
    pub cache_write: i64,
    pub output: i64,
}

/// État à conserver entre deux lectures d'un même fichier.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ctx {
    pub sid: String,
    pub cwd: String,
    pub model: String,
    pub prev: Totals4,
}

#[derive(Default)]
pub struct Parsed {
    pub event: Option<UsageEvent>,
    pub rate: Option<RateSnapshot>,
}

pub fn parse_line(line: &str, ctx: &mut Ctx) -> Parsed {
    let mut out = Parsed::default();
    if !(line.contains("session_meta")
        || line.contains("turn_context")
        || line.contains("token_count"))
    {
        return out;
    }
    let Ok(l) = serde_json::from_str::<Line>(line) else {
        return out;
    };
    let Some(p) = l.payload else { return out };
    match (l.kind.as_deref(), p.kind.as_deref()) {
        (Some("session_meta"), _) => {
            if let Some(id) = p.id {
                ctx.sid = id;
            }
            if let Some(c) = p.cwd {
                ctx.cwd = c;
            }
        }
        (Some("turn_context"), _) => {
            if let Some(c) = p.cwd {
                ctx.cwd = c;
            }
            if let Some(m) = p.model {
                ctx.model = m;
            }
        }
        (Some("event_msg"), Some("token_count")) => {
            let ts = l.timestamp.as_deref().and_then(parse_iso_ms);
            if let (Some(r), Some(ts)) = (p.rate_limits, ts) {
                out.rate = Some(RateSnapshot {
                    ts,
                    primary: r.primary.map(Into::into),
                    secondary: r.secondary.map(Into::into),
                });
            }
            let (Some(t), Some(ts)) = (p.info.and_then(|i| i.total_token_usage), ts) else {
                return out;
            };
            let cur = Totals4 {
                input: t.input_tokens.unwrap_or(0),
                cached: t.cached_input_tokens.unwrap_or(0),
                cache_write: t.cache_write_input_tokens.unwrap_or(0),
                output: t.output_tokens.unwrap_or(0),
            };
            let prev = &ctx.prev;
            // Cumul qui recule (reprise de session) : on repart de zéro.
            let d = if cur.input < prev.input || cur.output < prev.output {
                cur.clone()
            } else {
                Totals4 {
                    input: cur.input - prev.input,
                    cached: (cur.cached - prev.cached).max(0),
                    cache_write: (cur.cache_write - prev.cache_write).max(0),
                    output: cur.output - prev.output,
                }
            };
            let key = format!(
                "codex:{}:{}:{}",
                ctx.sid,
                cur.input + cur.cache_write,
                cur.output
            );
            ctx.prev = cur;
            if d.input + d.output + d.cache_write == 0 {
                return out;
            }
            out.event = Some(UsageEvent {
                cli_id: "codex".into(),
                session_id: ctx.sid.clone(),
                cwd: ctx.cwd.clone(),
                model: if ctx.model.is_empty() {
                    "unknown".into()
                } else {
                    ctx.model.clone()
                },
                ts,
                input: (d.input - d.cached).max(0),
                output: d.output,
                cache_read: d.cached,
                cache_write: d.cache_write,
                dedup_key: key,
            });
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tc(ts: &str, input: i64, cached: i64, out: i64, pct: f64) -> String {
        format!(
            r#"{{"timestamp":"{ts}","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":{input},"cached_input_tokens":{cached},"cache_write_input_tokens":0,"output_tokens":{out}}}}},"rate_limits":{{"primary":{{"used_percent":{pct},"window_minutes":300,"resets_at":1800000000}},"secondary":null}}}}}}"#
        )
    }

    #[test]
    fn cumul_en_deltas() {
        let mut ctx = Ctx::default();
        parse_line(
            r#"{"timestamp":"2026-12-06T01:00:00Z","type":"session_meta","payload":{"id":"sess-1","cwd":"D:\\p"}}"#,
            &mut ctx,
        );
        parse_line(
            r#"{"timestamp":"2026-12-06T01:00:01Z","type":"turn_context","payload":{"cwd":"D:\\p\\sub","model":"gpt-5"}}"#,
            &mut ctx,
        );
        let a = parse_line(&tc("2026-12-06T01:01:00Z", 1000, 0, 100, 1.5), &mut ctx);
        let e = a.event.unwrap();
        assert_eq!((e.input, e.output, e.cache_read), (1000, 100, 0));
        assert_eq!(
            (e.session_id.as_str(), e.cwd.as_str()),
            ("sess-1", r"D:\p\sub")
        );
        assert_eq!(a.rate.unwrap().primary.unwrap().window_minutes, 300);
        // Cumul 3000 (dont 1500 en cache) : delta 2000 entrée, 1500 en cache.
        let b = parse_line(&tc("2026-12-06T01:02:00Z", 3000, 1500, 250, 2.0), &mut ctx);
        let e = b.event.unwrap();
        assert_eq!((e.input, e.output, e.cache_read), (500, 150, 1500));
        // Événement répété à l'identique : pas de nouvel usage.
        let c = parse_line(&tc("2026-12-06T01:02:01Z", 3000, 1500, 250, 2.0), &mut ctx);
        assert!(c.event.is_none());
        assert!(c.rate.is_some());
    }

    #[test]
    fn info_nulle_et_bruit() {
        let mut ctx = Ctx::default();
        let l = r#"{"timestamp":"2026-12-06T01:00:00Z","type":"event_msg","payload":{"type":"token_count","info":null,"rate_limits":null}}"#;
        let p = parse_line(l, &mut ctx);
        assert!(p.event.is_none() && p.rate.is_none());
        assert!(
            parse_line("{pas du json token_count", &mut ctx)
                .event
                .is_none()
        );
    }
}
