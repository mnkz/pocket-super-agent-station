//! Journaux Gemini CLI : `~/.gemini/tmp/<projet>/chats/session-*.jsonl`
//! (sous-agents : `chats/<id parent>/*.jsonl` ; anciennes versions : un seul
//! `session-*.json`). Source : `packages/core/src/services/chatRecordingService.ts`
//! et `chatRecordingTypes.ts` du dépôt google-gemini/gemini-cli.
//!
//! JSONL : première ligne = métadonnées (`sessionId`, `projectHash`, `startTime`…),
//! puis un enregistrement par message (`id`, `timestamp`, `type`, `content`,
//! et pour `type: "gemini"` : `model` et `tokens {input, output, cached, thoughts,
//! tool, total}`) ; `$set`, `$patch` et `$rewindTo` sont des mises à jour sans `type`.
//! Un message est réécrit en entier quand ses `tokens` arrivent : la clé de
//! déduplication est (session, id de message), la base garde le maximum.
//! Les `tokens` sont ceux d'un seul appel (pas un cumul). `input` est le
//! `promptTokenCount` (cache compris), `output` le `candidatesTokenCount`,
//! `thoughts` est facturé comme de la sortie, `tool` comme de l'entrée.
//! Le dossier du projet est dans `tmp/<projet>/.project_root` (absent des
//! anciennes versions : le dossier est alors un hash et le cwd reste inconnu).

use super::{UsageEvent, codex::Ctx, time::parse_iso_ms};
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize)]
struct Rec {
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    id: Option<String>,
    timestamp: Option<String>,
    model: Option<String>,
    tokens: Option<Tokens>,
}

#[derive(Deserialize)]
struct Tokens {
    input: Option<i64>,
    output: Option<i64>,
    cached: Option<i64>,
    thoughts: Option<i64>,
    tool: Option<i64>,
}

#[derive(Deserialize)]
struct Conversation {
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    #[serde(default)]
    messages: Vec<Rec>,
}

fn event(r: &Rec, ctx: &Ctx) -> Option<UsageEvent> {
    if r.kind.as_deref() != Some("gemini") {
        return None;
    }
    let t = r.tokens.as_ref()?;
    let cached = t.cached.unwrap_or(0).max(0);
    let ev = UsageEvent {
        cli_id: "gemini".into(),
        session_id: ctx.sid.clone(),
        cwd: ctx.cwd.clone(),
        model: r
            .model
            .clone()
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "unknown".into()),
        ts: parse_iso_ms(r.timestamp.as_deref()?)?,
        input: (t.input.unwrap_or(0) - cached).max(0) + t.tool.unwrap_or(0).max(0),
        output: t.output.unwrap_or(0).max(0) + t.thoughts.unwrap_or(0).max(0),
        cache_read: cached,
        cache_write: 0,
        dedup_key: format!("gemini:{}:{}", ctx.sid, r.id.as_deref()?),
    };
    (ev.input + ev.output + ev.cache_read > 0).then_some(ev)
}

/// Une ligne d'un fichier `.jsonl`. `ctx.sid` est mis à jour par la ligne de métadonnées.
pub fn parse_line(line: &str, ctx: &mut Ctx) -> Option<UsageEvent> {
    if !(line.contains("\"tokens\"") || line.contains("\"sessionId\"")) {
        return None;
    }
    let r: Rec = serde_json::from_str(line).ok()?;
    if let Some(s) = &r.session_id
        && r.kind.is_none()
    {
        ctx.sid = s.clone();
    }
    event(&r, ctx)
}

/// Ancien format : un seul objet `{sessionId, messages[]}`.
pub fn parse_conversation(json: &str, ctx: &mut Ctx) -> Vec<UsageEvent> {
    let Ok(c) = serde_json::from_str::<Conversation>(json) else {
        return Vec::new();
    };
    if let Some(s) = c.session_id {
        ctx.sid = s;
    }
    c.messages.iter().filter_map(|m| event(m, ctx)).collect()
}

/// Dossier du projet : `.project_root` à côté du dossier `chats` ancêtre du fichier.
pub fn project_root(file: &Path) -> Option<String> {
    let chats = file
        .ancestors()
        .find(|a| a.file_name().is_some_and(|n| n == "chats"))?;
    let s = std::fs::read_to_string(chats.parent()?.join(".project_root")).ok()?;
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const META: &str = r#"{"sessionId":"sess-1","projectHash":"h","startTime":"2026-12-01T10:00:00.000Z","lastUpdated":"2026-12-01T10:00:00.000Z","kind":"main"}"#;
    const USER: &str = r#"{"id":"m1","timestamp":"2026-12-01T10:00:01.000Z","type":"user","content":[{"text":"x"}]}"#;
    const REPLY: &str = r#"{"id":"m2","timestamp":"2026-12-01T10:00:05.000Z","type":"gemini","content":"y","model":"gemini-3.6-flash","tokens":{"input":1000,"output":200,"cached":600,"thoughts":50,"tool":30,"total":1280}}"#;

    #[test]
    fn jsonl_metadonnees_puis_message() {
        let mut ctx = Ctx {
            cwd: r"D:\p".into(),
            ..Ctx::default()
        };
        assert!(parse_line(META, &mut ctx).is_none());
        assert_eq!(ctx.sid, "sess-1");
        assert!(parse_line(USER, &mut ctx).is_none());
        let e = parse_line(REPLY, &mut ctx).unwrap();
        // Entrée fraîche 1000-600 + outils 30 ; sortie 200 + réflexion 50.
        assert_eq!((e.input, e.output, e.cache_read), (430, 250, 600));
        assert_eq!(e.model, "gemini-3.6-flash");
        assert_eq!(e.cwd, r"D:\p");
        assert_eq!(e.dedup_key, "gemini:sess-1:m2");
        // Message sans tokens (encore en cours) puis réécrit avec tokens : même clé.
        let pending = REPLY.replace(
            r#","tokens":{"input":1000,"output":200,"cached":600,"thoughts":50,"tool":30,"total":1280}"#,
            "",
        );
        assert!(parse_line(&pending, &mut ctx).is_none());
        assert!(
            parse_line(
                r#"{"$set":{"lastUpdated":"2026-12-01T10:01:00.000Z"}}"#,
                &mut ctx
            )
            .is_none()
        );
        assert!(parse_line("{pas du json \"tokens\"", &mut ctx).is_none());
    }

    #[test]
    fn ancien_format_json() {
        let j = format!(
            r#"{{"sessionId":"old","projectHash":"h","startTime":"2025-11-20T09:00:00.000Z","lastUpdated":"2025-11-20T09:05:00.000Z","messages":[{USER},{REPLY}]}}"#
        );
        let mut ctx = Ctx::default();
        let ev = parse_conversation(&j, &mut ctx);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].session_id, "old");
        assert!(parse_conversation("[]", &mut ctx).is_empty());
    }

    #[test]
    fn dossier_du_projet() {
        let d = std::env::temp_dir().join(format!("psas-gem-{}", std::process::id()));
        let chats = d.join("proj").join("chats").join("parent");
        std::fs::create_dir_all(&chats).unwrap();
        std::fs::write(d.join("proj").join(".project_root"), "D:\\p\\app\n").unwrap();
        let f = chats.join("sub.jsonl");
        assert_eq!(project_root(&f).as_deref(), Some(r"D:\p\app"));
        assert_eq!(project_root(&d.join("autre.jsonl")), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
