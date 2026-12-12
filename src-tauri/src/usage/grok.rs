//! Journaux Grok Build : `~/.grok/sessions/<cwd encodé>/<id session>/usage.json`
//! (`GROK_HOME` déplace la racine ; le dossier de groupe est le cwd encodé en
//! pourcentage, selon `docs/user-guide/17-sessions.md` de la CLI).
//!
//! `usage.json` n'est pas décrit dans la doc : sa forme a été relevée sur des
//! sessions réelles (clés seulement). Il contient `session` (cumul) et `turns[]` :
//! un tour porte ses propres compteurs (pas un cumul), la somme des tours égale
//! le cumul de session. `inputTokens` inclut `cachedReadTokens` (le total est
//! entrée + sortie) ; `outputTokens` inclut le raisonnement. Les compteurs sont
//! donnés par modèle (`modelUsage`). Le fichier est réécrit en entier : on le
//! relit complètement, la déduplication se fait par (session, tour, modèle).

use super::{UsageEvent, time::parse_iso_ms};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    session_id: Option<String>,
    updated_at: Option<String>,
    #[serde(default)]
    turns: Vec<Turn>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Turn {
    turn_number: Option<i64>,
    ended_at: Option<String>,
    primary_model_id: Option<String>,
    #[serde(flatten)]
    own: Counts,
    #[serde(default)]
    model_usage: BTreeMap<String, Counts>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Counts {
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    cached_read_tokens: Option<i64>,
    cache_creation_tokens: Option<i64>,
}

fn event(sid: &str, cwd: &str, model: &str, turn: i64, ts: i64, c: &Counts) -> Option<UsageEvent> {
    let cached = c.cached_read_tokens.unwrap_or(0).max(0);
    let ev = UsageEvent {
        cli_id: "grok".into(),
        session_id: sid.into(),
        cwd: cwd.into(),
        model: model.into(),
        ts,
        input: (c.input_tokens.unwrap_or(0) - cached).max(0),
        output: c.output_tokens.unwrap_or(0).max(0),
        cache_read: cached,
        cache_write: c.cache_creation_tokens.unwrap_or(0).max(0),
        dedup_key: format!("grok:{sid}:{turn}:{model}"),
    };
    (ev.input + ev.output + ev.cache_read + ev.cache_write > 0).then_some(ev)
}

/// `sid_hint` et `cwd` viennent de l'emplacement du fichier.
pub fn parse_usage(json: &str, sid_hint: &str, cwd: &str) -> Vec<UsageEvent> {
    let Ok(f) = serde_json::from_str::<File>(json) else {
        return Vec::new();
    };
    let sid = f.session_id.as_deref().unwrap_or(sid_hint);
    let fallback_ts = f.updated_at.as_deref().and_then(parse_iso_ms);
    let mut out = Vec::new();
    for (i, t) in f.turns.iter().enumerate() {
        let Some(ts) = t.ended_at.as_deref().and_then(parse_iso_ms).or(fallback_ts) else {
            continue;
        };
        let n = t.turn_number.unwrap_or(i as i64 + 1);
        if t.model_usage.is_empty() {
            let m = t.primary_model_id.as_deref().unwrap_or("unknown");
            out.extend(event(sid, cwd, m, n, ts, &t.own));
        } else {
            for (m, c) in &t.model_usage {
                out.extend(event(sid, cwd, m, n, ts, c));
            }
        }
    }
    out
}

/// Décodage pourcentage d'un nom de dossier (`C%3A%5Cp%20q` donne `C:\p q`).
pub fn decode_cwd(name: &str) -> String {
    let b = name.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(h) = name.get(i + 1..i + 3)
            && let Ok(v) = u8::from_str_radix(h, 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// (id de session, cwd) d'après `<groupe>/<session>/usage.json`. Un fichier
/// `.cwd` dans le groupe (noms trop longs) l'emporte sur le nom décodé.
pub fn location(usage_json: &Path) -> (String, String) {
    let dir = usage_json.parent();
    let sid = dir
        .and_then(|d| d.file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let group = dir.and_then(|d| d.parent());
    let cwd = group
        .and_then(|g| std::fs::read_to_string(g.join(".cwd")).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            group
                .and_then(|g| g.file_name())
                .map(|n| decode_cwd(&n.to_string_lossy()))
        })
        .unwrap_or_default();
    (sid, cwd)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"sessionId":"s-1","updatedAt":"2026-12-10T10:09:01.832274800+00:00",
      "session":{"inputTokens":1500,"outputTokens":300,"cachedReadTokens":1000,"cacheCreationTokens":0,"totalTokens":1800},
      "turns":[
        {"turnNumber":1,"endedAt":"2026-12-10T09:25:32.744135700+00:00","inputTokens":1000,"outputTokens":100,"cachedReadTokens":800,"cacheCreationTokens":0,"primaryModelId":"grok-4.7-build",
         "modelUsage":{"grok-4.7-build":{"inputTokens":1000,"outputTokens":100,"cachedReadTokens":800,"cacheCreationTokens":0}}},
        {"turnNumber":2,"endedAt":"2026-12-10T09:54:21.091919200+00:00","inputTokens":500,"outputTokens":200,"cachedReadTokens":200,"cacheCreationTokens":0,"primaryModelId":"grok-4.7-build",
         "modelUsage":{"grok-4.7-build":{"inputTokens":300,"outputTokens":150,"cachedReadTokens":200},"grok-4.7-build-fast":{"inputTokens":200,"outputTokens":50,"cachedReadTokens":0}}}
      ]}"#;

    #[test]
    fn tours_par_modele() {
        let ev = parse_usage(SAMPLE, "dir-id", r"D:\p");
        assert_eq!(ev.len(), 3);
        let a = &ev[0];
        // L'entrée comprend le cache : 1000 - 800 en entrée fraîche.
        assert_eq!((a.input, a.output, a.cache_read), (200, 100, 800));
        assert_eq!(a.session_id, "s-1");
        assert_eq!(a.cwd, r"D:\p");
        assert_eq!(a.dedup_key, "grok:s-1:1:grok-4.7-build");
        let models: Vec<&str> = ev.iter().map(|e| e.model.as_str()).collect();
        assert_eq!(
            models,
            ["grok-4.7-build", "grok-4.7-build", "grok-4.7-build-fast"]
        );
        let total_out: i64 = ev.iter().map(|e| e.output).sum();
        assert_eq!(total_out, 300);
    }

    #[test]
    fn tour_sans_detail_par_modele_et_bruit() {
        let j = r#"{"sessionId":"x","updatedAt":"2026-12-10T10:00:00Z","turns":[
            {"turnNumber":1,"inputTokens":10,"outputTokens":5,"cachedReadTokens":4,"primaryModelId":"grok-4.6-build"},
            {"turnNumber":2,"inputTokens":0,"outputTokens":0}]}"#;
        let ev = parse_usage(j, "d", "c");
        assert_eq!(ev.len(), 1);
        assert_eq!(
            (ev[0].input, ev[0].cache_read, ev[0].model.as_str()),
            (6, 4, "grok-4.6-build")
        );
        assert!(parse_usage("pas du json", "d", "c").is_empty());
        assert!(parse_usage("{}", "d", "c").is_empty());
    }

    #[test]
    fn dossier_encode() {
        assert_eq!(
            decode_cwd("C%3A%5CUsers%5Cx%20y%5Cproj"),
            r"C:\Users\x y\proj"
        );
        assert_eq!(decode_cwd("100%"), "100%");
        let (sid, cwd) = location(Path::new(
            "/h/.grok/sessions/D%3A%5Cp%5Capp/01abc/usage.json",
        ));
        assert_eq!((sid.as_str(), cwd.as_str()), ("01abc", r"D:\p\app"));
    }
}
