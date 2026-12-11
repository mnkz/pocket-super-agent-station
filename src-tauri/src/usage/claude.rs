//! Journaux Claude Code : `~/.claude/projects/<cwd encodé>/*.jsonl`.
//!
//! Les lignes `type: "assistant"` portent `message.usage`. Une même réponse
//! apparaît sur plusieurs lignes (un bloc de contenu chacune) : la clé de
//! dédoublonnage est `message.id` + `requestId`, la base garde le maximum.

use super::{UsageEvent, time::parse_iso_ms};
use serde::Deserialize;

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    timestamp: Option<String>,
    cwd: Option<String>,
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    #[serde(rename = "requestId")]
    request_id: Option<String>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    id: Option<String>,
    model: Option<String>,
    usage: Option<Usage>,
}

#[derive(Deserialize)]
struct Usage {
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    cache_creation_input_tokens: Option<i64>,
    cache_read_input_tokens: Option<i64>,
}

pub fn parse_line(line: &str) -> Option<UsageEvent> {
    if !line.contains("\"usage\"") {
        return None;
    }
    let l: Line = serde_json::from_str(line).ok()?;
    if l.kind.as_deref() != Some("assistant") {
        return None;
    }
    let m = l.message?;
    let u = m.usage?;
    let model = m.model?;
    if model.starts_with('<') {
        return None; // « <synthetic> » : messages locaux, pas d'appel API
    }
    let ev = UsageEvent {
        cli_id: "claude".into(),
        session_id: l.session_id.unwrap_or_default(),
        cwd: l.cwd.unwrap_or_default(),
        model,
        ts: parse_iso_ms(&l.timestamp?)?,
        input: u.input_tokens.unwrap_or(0),
        output: u.output_tokens.unwrap_or(0),
        cache_read: u.cache_read_input_tokens.unwrap_or(0),
        cache_write: u.cache_creation_input_tokens.unwrap_or(0),
        dedup_key: format!("claude:{}:{}", m.id?, l.request_id.unwrap_or_default()),
    };
    (ev.input + ev.output + ev.cache_read + ev.cache_write > 0).then_some(ev)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = r#"{"type":"assistant","timestamp":"2026-12-09T09:30:22.425Z","cwd":"D:\\p\\app","sessionId":"s1","requestId":"req_1","message":{"id":"msg_1","model":"claude-sonnet-4-5","usage":{"input_tokens":2,"output_tokens":10,"cache_creation_input_tokens":100,"cache_read_input_tokens":50}}}"#;

    #[test]
    fn ligne_assistant() {
        let e = parse_line(A).unwrap();
        assert_eq!(e.session_id, "s1");
        assert_eq!(e.cwd, r"D:\p\app");
        assert_eq!(
            (e.input, e.output, e.cache_read, e.cache_write),
            (2, 10, 50, 100)
        );
        assert_eq!(e.dedup_key, "claude:msg_1:req_1");
    }

    #[test]
    fn lignes_ignorees() {
        assert!(parse_line(r#"{"type":"user","message":{"usage":{}}}"#).is_none());
        assert!(parse_line("pas du json \"usage\"").is_none());
        let synth = A.replace("claude-sonnet-4-5", "<synthetic>");
        assert!(parse_line(&synth).is_none());
        assert!(parse_line(r#"{"type":"system"}"#).is_none());
    }

    #[test]
    fn meme_reponse_meme_cle() {
        let b = A.replace("\"output_tokens\":10", "\"output_tokens\":42");
        assert_eq!(
            parse_line(A).unwrap().dedup_key,
            parse_line(&b).unwrap().dedup_key
        );
    }
}
