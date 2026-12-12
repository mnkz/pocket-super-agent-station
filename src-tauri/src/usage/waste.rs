//! Détecteur de gaspillage (M6.4) : analyse les journaux Claude Code et Codex,
//! session par session, et repère les habitudes qui coûtent des tokens pour rien.
//!
//! Vie privée : seules des MÉTADONNÉES sont lues : noms d'outils, chemins passés
//! aux outils de lecture, empreinte (hachage) des arguments, compteurs de tokens
//! et horodatages. Le texte des messages n'est jamais copié dans une structure,
//! stocké, affiché ni journalisé.
//!
//! Toutes les estimations de tokens sont APPROXIMATIVES (constantes ci-dessous) :
//! l'interface les étiquette comme telles.

use super::codex;
use super::ingest::{Roots, collect_files};
use super::paths::Resolver;
use super::query::{Attributed, Group, load_groups, with_conn};
use super::time::parse_iso_ms;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// Tokens estimés pour relire un fichier ou refaire un appel d'outil identique.
const READ_TOKENS: i64 = 2_000;
const CALL_TOKENS: i64 = 1_500;
/// Lectures d'un même fichier à partir desquelles on signale.
const REREAD_MIN: usize = 3;
/// Répétitions d'un même appel à partir desquelles on signale.
const REPEAT_MIN: usize = 3;
/// Répétitions consécutives d'une séquence (2 à 6 appels) pour parler de boucle.
const LOOP_MIN_REPS: usize = 3;
const LOOP_MAX_LEN: usize = 6;
/// Cache froid : tokens non servis par le cache (entrée fraîche + écriture) au
/// moins égaux à ce seuil et supérieurs au double de la lecture, 3 tours d'affilée.
const COLD_MIN_TOKENS: i64 = 5_000;
const COLD_RUN: usize = 3;
/// Contexte qui gonfle : taille du prompt au-delà de laquelle chaque tour coûte cher.
const BLOAT_TOKENS: i64 = 150_000;
const BLOAT_MIN_TURNS: usize = 8;
/// Une lecture de cache coûte environ 10 % d'une entrée normale.
const CACHE_READ_WEIGHT: f64 = 0.10;
/// Session très longue sans compaction : nombre de tours.
const LONG_TURNS: usize = 150;
/// Outils qui répètent légitimement le même appel (attente, sondage, tâches).
const IGNORED_TOOLS: [&str; 7] = [
    "wait",
    "sleep",
    "wait_agent",
    "taskoutput",
    "todowrite",
    "taskupdate",
    "tasklist",
];
const TOP_SESSIONS: usize = 50;
const DEFAULT_DAYS: i64 = 30;
const DAY_MS: i64 = 86_400_000;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Turn {
    pub ts: i64,
    pub fresh: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    pub output: i64,
}

impl Turn {
    fn prompt(&self) -> i64 {
        self.fresh + self.cache_read + self.cache_write
    }
    fn total(&self) -> i64 {
        self.prompt() + self.output
    }
    /// Tokens d'entrée non servis par le cache.
    fn uncached(&self) -> i64 {
        self.fresh + self.cache_write
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub name: String,
    /// Empreinte du nom et des arguments (jamais les arguments eux-mêmes).
    pub hash: u64,
    /// Chemin passé à un outil de lecture.
    pub path: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Trace {
    pub session_id: String,
    pub cwd: String,
    pub turns: Vec<Turn>,
    pub calls: Vec<Call>,
    pub compactions: usize,
}

fn fnv(parts: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in parts {
        for b in *p {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn norm_path(p: &str) -> String {
    let s = p.trim().replace('\\', "/");
    if cfg!(windows) { s.to_lowercase() } else { s }
}

// ---------------------------------------------------------------- Claude Code

#[derive(Deserialize)]
struct CLine {
    timestamp: Option<String>,
    cwd: Option<String>,
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    #[serde(rename = "requestId")]
    request_id: Option<String>,
    message: Option<CMessage>,
}

#[derive(Deserialize)]
struct CMessage {
    id: Option<String>,
    model: Option<String>,
    usage: Option<CUsage>,
    content: Option<Vec<CBlock>>,
}

#[derive(Deserialize)]
struct CUsage {
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    cache_creation_input_tokens: Option<i64>,
    cache_read_input_tokens: Option<i64>,
}

#[derive(Deserialize)]
struct CBlock {
    #[serde(rename = "type")]
    kind: Option<String>,
    name: Option<String>,
    input: Option<serde_json::Value>,
}

fn is_read_tool(name: &str) -> bool {
    matches!(
        name.to_lowercase().as_str(),
        "read" | "notebookread" | "view" | "read_file" | "view_file" | "readfile"
    )
}

fn path_arg(v: &serde_json::Value) -> Option<String> {
    ["file_path", "notebook_path", "path", "filepath", "file"]
        .iter()
        .find_map(|k| v.get(k).and_then(|x| x.as_str()))
        .filter(|s| !s.trim().is_empty())
        .map(norm_path)
}

/// Lit un journal Claude Code (une réponse = un tour, dédoublonnée par id).
pub fn parse_claude(reader: impl BufRead) -> Trace {
    let mut t = Trace::default();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let (mut boundaries, mut summaries) = (0usize, 0usize);
    for line in lines(reader) {
        if line.contains("\"subtype\":\"compact_boundary\"") {
            boundaries += 1;
        } else if line.contains("\"isCompactSummary\":true") {
            summaries += 1;
        }
        if !line.contains("\"type\":\"assistant\"") {
            continue;
        }
        let Ok(l) = serde_json::from_str::<CLine>(&line) else {
            continue;
        };
        if t.session_id.is_empty() {
            t.session_id = l.session_id.clone().unwrap_or_default();
        }
        if t.cwd.is_empty() {
            t.cwd = l.cwd.clone().unwrap_or_default();
        }
        let Some(m) = l.message else { continue };
        if m.model.as_deref().is_some_and(|x| x.starts_with('<')) {
            continue;
        }
        if let Some(blocks) = &m.content {
            for b in blocks {
                if b.kind.as_deref() != Some("tool_use") {
                    continue;
                }
                let name = b.name.clone().unwrap_or_default();
                let null = serde_json::Value::Null;
                let input = b.input.as_ref().unwrap_or(&null);
                let args = input.to_string();
                t.calls.push(Call {
                    hash: fnv(&[name.as_bytes(), args.as_bytes()]),
                    path: is_read_tool(&name).then(|| path_arg(input)).flatten(),
                    name,
                });
            }
        }
        let (Some(u), Some(ts)) = (m.usage, l.timestamp.as_deref().and_then(parse_iso_ms)) else {
            continue;
        };
        let turn = Turn {
            ts,
            fresh: u.input_tokens.unwrap_or(0),
            cache_read: u.cache_read_input_tokens.unwrap_or(0),
            cache_write: u.cache_creation_input_tokens.unwrap_or(0),
            output: u.output_tokens.unwrap_or(0),
        };
        if turn.total() == 0 {
            continue;
        }
        let key = format!(
            "{}:{}",
            m.id.unwrap_or_default(),
            l.request_id.unwrap_or_default()
        );
        match seen.get(&key).copied() {
            Some(i) => {
                let o = &mut t.turns[i];
                o.fresh = o.fresh.max(turn.fresh);
                o.cache_read = o.cache_read.max(turn.cache_read);
                o.cache_write = o.cache_write.max(turn.cache_write);
                o.output = o.output.max(turn.output);
            }
            _ => {
                seen.insert(key, t.turns.len());
                t.turns.push(turn);
            }
        }
    }
    t.compactions = boundaries.max(summaries);
    t
}

/// Lignes du journal, sans jamais échouer sur de l'UTF-8 invalide.
fn lines(mut reader: impl BufRead) -> impl Iterator<Item = String> {
    let mut buf = Vec::new();
    std::iter::from_fn(move || {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(String::from_utf8_lossy(&buf).into_owned()),
        }
    })
}

// ---------------------------------------------------------------------- Codex

#[derive(Deserialize)]
struct XLine {
    #[serde(rename = "type")]
    kind: Option<String>,
    payload: Option<XPayload>,
}

#[derive(Deserialize)]
struct XPayload {
    #[serde(rename = "type")]
    kind: Option<String>,
    name: Option<String>,
    arguments: Option<serde_json::Value>,
    input: Option<serde_json::Value>,
}

const SHELLS: [&str; 8] = [
    "bash",
    "sh",
    "zsh",
    "powershell",
    "pwsh",
    "cmd",
    "powershell.exe",
    "cmd.exe",
];

/// Fichier lu par une commande de shell simple (`cat f`, `sed -n 1,80p f`…).
pub fn read_path_from_command(cmd: &str) -> Option<String> {
    let end = cmd.find(['|', ';', '>', '&']).unwrap_or(cmd.len());
    let toks: Vec<&str> = cmd[..end].split_whitespace().collect();
    let prog = toks.first()?.rsplit(['/', '\\']).next()?.to_lowercase();
    let prog = prog.trim_end_matches(".exe");
    let reads = [
        "cat",
        "type",
        "head",
        "tail",
        "less",
        "more",
        "bat",
        "nl",
        "get-content",
        "gc",
    ];
    if !(reads.contains(&prog) || (prog == "sed" && toks.contains(&"-n"))) {
        return None;
    }
    let last = toks.iter().skip(1).rev().find(|t| {
        let t = t.trim_matches(['\'', '"']);
        !t.starts_with('-')
            && !t.is_empty()
            && !t
                .chars()
                .all(|c| c.is_ascii_digit() || c == ',' || c == 'p')
    })?;
    let p = last.trim_matches(['\'', '"']);
    (p.contains('.') || p.contains('/') || p.contains('\\')).then(|| norm_path(p))
}

fn command_text(args: &serde_json::Value) -> Option<String> {
    match args.get("command").or_else(|| args.get("cmd"))? {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Array(a) => {
            let v: Vec<&str> = a.iter().filter_map(|x| x.as_str()).collect();
            let first = v.first()?.to_lowercase();
            if SHELLS.contains(&first.as_str()) && v.len() > 1 {
                v.last().map(|s| (*s).to_string())
            } else {
                Some(v.join(" "))
            }
        }
        _ => None,
    }
}

/// Lit un journal Codex : tours d'après les `token_count`, appels d'outils.
pub fn parse_codex(reader: impl BufRead) -> Trace {
    let mut t = Trace::default();
    let mut ctx = codex::Ctx::default();
    for line in lines(reader) {
        if line.contains("\"type\":\"compacted\"") {
            t.compactions += 1;
        }
        if line.contains("session_meta")
            || line.contains("turn_context")
            || line.contains("token_count")
        {
            if let Some(e) = codex::parse_line(&line, &mut ctx).event {
                t.turns.push(Turn {
                    ts: e.ts,
                    fresh: e.input,
                    cache_read: e.cache_read,
                    cache_write: e.cache_write,
                    output: e.output,
                });
            }
            continue;
        }
        if !(line.contains("\"function_call\"") || line.contains("\"custom_tool_call\"")) {
            continue;
        }
        let Ok(l) = serde_json::from_str::<XLine>(&line) else {
            continue;
        };
        if l.kind.as_deref() != Some("response_item") {
            continue;
        }
        let Some(p) = l.payload else { continue };
        if !matches!(
            p.kind.as_deref(),
            Some("function_call" | "custom_tool_call")
        ) {
            continue;
        }
        let name = p.name.unwrap_or_default();
        let raw = p.arguments.or(p.input);
        let (text, parsed) = match &raw {
            Some(serde_json::Value::String(s)) => {
                (s.clone(), serde_json::from_str::<serde_json::Value>(s).ok())
            }
            Some(v) => (v.to_string(), Some(v.clone())),
            None => (String::new(), None),
        };
        let path = parsed.as_ref().and_then(|a| {
            if is_read_tool(&name) {
                path_arg(a)
            } else {
                command_text(a).and_then(|c| read_path_from_command(&c))
            }
        });
        t.calls.push(Call {
            hash: fnv(&[name.as_bytes(), text.as_bytes()]),
            name,
            path,
        });
    }
    t.session_id = ctx.sid;
    t.cwd = ctx.cwd;
    t
}

// ------------------------------------------------------------------- Analyse

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Signal {
    /// `reread`, `repeat`, `loop`, `coldCache`, `bloat`, `longNoCompact`.
    pub kind: &'static str,
    /// Nombre d'éléments en cause (fichiers, appels, tours…).
    pub count: usize,
    /// Précision courte : chemin, nom d'outil ou séquence (jamais du texte de message).
    pub detail: Option<String>,
    /// Estimation APPROXIMATIVE de tokens gaspillés.
    pub wasted_tokens: i64,
    pub advice_fr: &'static str,
    pub advice_en: &'static str,
}

fn signal(kind: &'static str, count: usize, detail: Option<String>, wasted: i64) -> Signal {
    let (advice_fr, advice_en) = match kind {
        "reread" => (
            "Ajoute ce fichier à la carte du projet (AGENTS.md ou règles) pour éviter de le relire.",
            "Add this file to the project map (AGENTS.md or rules) so it is not read again.",
        ),
        "repeat" => (
            "Le même appel est refait : garde son résultat dans une note ou précise la consigne.",
            "The same call is repeated: keep its result in a note or sharpen the instructions.",
        ),
        "loop" => (
            "L'agent tourne en boucle : interromps-le, reformule le problème ou découpe la tâche.",
            "The agent is looping: interrupt it, rephrase the problem or split the task.",
        ),
        "coldCache" => (
            "Le cache ne sert pas : stabilise le début du prompt (consignes et règles d'abord, sans éléments qui changent).",
            "The cache is not helping: stabilize the start of the prompt (instructions and rules first, nothing that changes).",
        ),
        "bloat" => (
            "Le contexte gonfle : découpe la tâche ou démarre une nouvelle session avec un résumé.",
            "The context keeps growing: split the task or start a new session with a summary.",
        ),
        _ => (
            "Session très longue sans compaction : compacte ou découpe la tâche en sessions plus courtes.",
            "Very long session without compaction: compact it or split the task into shorter sessions.",
        ),
    };
    Signal {
        kind,
        count,
        detail,
        wasted_tokens: wasted.max(0),
        advice_fr,
        advice_en,
    }
}

fn ignored(name: &str) -> bool {
    IGNORED_TOOLS.contains(&name.to_lowercase().as_str())
}

/// Boucles : une séquence de 2 à 6 appels (au moins 2 distincts) répétée au
/// moins 3 fois de suite. Renvoie les indices couverts et (longueur, répétitions, début).
fn find_loops(calls: &[Call]) -> (Vec<bool>, Vec<(usize, usize, usize)>) {
    let n = calls.len();
    let key = |i: usize| (calls[i].hash, ignored(&calls[i].name));
    let mut covered = vec![false; n];
    let mut found = Vec::new();
    let mut i = 0;
    while i < n {
        let mut best: Option<(usize, usize)> = None; // (longueur, répétitions)
        for len in 2..=LOOP_MAX_LEN {
            if i + len * LOOP_MIN_REPS > n {
                break;
            }
            let distinct: HashSet<u64> = (i..i + len).map(|k| calls[k].hash).collect();
            if distinct.len() < 2 || (i..i + len).all(|k| key(k).1) {
                continue;
            }
            let mut reps = 1;
            while i + (reps + 1) * len <= n
                && (0..len).all(|k| calls[i + k].hash == calls[i + reps * len + k].hash)
            {
                reps += 1;
            }
            if reps >= LOOP_MIN_REPS && best.is_none_or(|(l, r)| reps * len > r * l) {
                best = Some((len, reps));
            }
        }
        match best {
            Some((len, reps)) => {
                for c in covered.iter_mut().skip(i).take(len * reps) {
                    *c = true;
                }
                found.push((len, reps, i));
                i += len * reps;
            }
            None => i += 1,
        }
    }
    (covered, found)
}

fn short_path(p: &str) -> String {
    let parts: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
    let n = parts.len();
    if n <= 2 {
        p.to_string()
    } else {
        parts[n - 2..].join("/")
    }
}

/// Signaux d'une session, du plus coûteux au moins coûteux.
pub fn analyze(t: &Trace) -> Vec<Signal> {
    let mut out = Vec::new();
    let (covered, loops) = find_loops(&t.calls);

    if !loops.is_empty() {
        let wasted: i64 = loops
            .iter()
            .map(|(len, reps, _)| ((reps - 1) * len) as i64 * CALL_TOKENS)
            .sum();
        let (len, reps, at) = loops.iter().max_by_key(|(l, r, _)| l * r).copied().unwrap();
        let names: Vec<&str> = t.calls[at..at + len]
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        out.push(signal(
            "loop",
            loops.len(),
            Some(format!("{} ×{reps}", names.join(" → "))),
            wasted,
        ));
    }

    // Relectures : appels hors boucle qui portent un chemin.
    let mut reads: HashMap<&str, usize> = HashMap::new();
    for (i, c) in t.calls.iter().enumerate() {
        if let (false, Some(p)) = (covered[i], c.path.as_deref()) {
            *reads.entry(p).or_default() += 1;
        }
    }
    let mut multi: Vec<(&str, usize)> = reads
        .into_iter()
        .filter(|(_, n)| *n >= REREAD_MIN)
        .collect();
    multi.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    if let Some((p, _)) = multi.first() {
        let wasted: i64 = multi
            .iter()
            .map(|(_, n)| (*n as i64 - 1) * READ_TOKENS)
            .sum();
        out.push(signal("reread", multi.len(), Some(short_path(p)), wasted));
    }

    // Appels identiques répétés : hors boucle, hors lectures de fichiers, hors attentes.
    let mut same: HashMap<u64, (usize, &str)> = HashMap::new();
    for (i, c) in t.calls.iter().enumerate() {
        if covered[i] || c.path.is_some() || ignored(&c.name) || is_read_tool(&c.name) {
            continue;
        }
        same.entry(c.hash).or_insert((0, c.name.as_str())).0 += 1;
    }
    let mut rep: Vec<(usize, &str)> = same
        .into_values()
        .filter(|(n, _)| *n >= REPEAT_MIN)
        .collect();
    rep.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    if let Some((_, name)) = rep.first() {
        let wasted: i64 = rep.iter().map(|(n, _)| (*n as i64 - 1) * CALL_TOKENS).sum();
        out.push(signal(
            "repeat",
            rep.len(),
            Some((*name).to_string()),
            wasted,
        ));
    }

    // Cache froid : 3 tours d'affilée (hors premier tour) où l'entrée n'est pas servie par le cache.
    let cold = |x: &Turn| x.uncached() >= COLD_MIN_TOKENS && x.uncached() > 2 * x.cache_read;
    let (mut run, mut cold_turns, mut cold_tokens) = (0usize, 0usize, 0i64);
    let flush = |run: usize, from: usize, turns: &[Turn], ct: &mut usize, tk: &mut i64| {
        if run >= COLD_RUN {
            *ct += run;
            *tk += turns[from - run..from]
                .iter()
                .map(Turn::uncached)
                .sum::<i64>();
        }
    };
    for (i, x) in t.turns.iter().enumerate().skip(1) {
        if cold(x) {
            run += 1;
        } else {
            flush(run, i, &t.turns, &mut cold_turns, &mut cold_tokens);
            run = 0;
        }
    }
    flush(
        run,
        t.turns.len(),
        &t.turns,
        &mut cold_turns,
        &mut cold_tokens,
    );
    if cold_turns > 0 {
        out.push(signal("coldCache", cold_turns, None, cold_tokens));
    }

    // Contexte qui gonfle : séries de tours où le prompt grandit, au-delà du seuil.
    let (mut bloat_turns, mut bloat_excess) = (0usize, 0i64);
    let mut start = 0;
    for i in 1..=t.turns.len() {
        let drop = i < t.turns.len() && t.turns[i].prompt() * 5 < t.turns[i - 1].prompt() * 4; // chute de plus de 20 %
        if i == t.turns.len() || drop {
            let seg = &t.turns[start..i];
            let first = seg.first().map_or(0, Turn::prompt);
            let last = seg.last().map_or(0, Turn::prompt);
            if seg.len() >= BLOAT_MIN_TURNS && last >= BLOAT_TOKENS && last > first * 3 / 2 {
                bloat_turns += seg.iter().filter(|x| x.prompt() > BLOAT_TOKENS).count();
                bloat_excess += seg
                    .iter()
                    .map(|x| (x.prompt() - BLOAT_TOKENS).max(0))
                    .sum::<i64>();
            }
            start = i;
        }
    }
    if bloat_turns > 0 {
        out.push(signal(
            "bloat",
            bloat_turns,
            None,
            (bloat_excess as f64 * CACHE_READ_WEIGHT) as i64,
        ));
    }

    // Très longue session sans compaction : au plus la moitié du contexte des tours au-delà du seuil.
    if t.turns.len() >= LONG_TURNS && t.compactions == 0 {
        let tail: i64 = t.turns[LONG_TURNS..].iter().map(Turn::prompt).sum();
        out.push(signal(
            "longNoCompact",
            t.turns.len(),
            None,
            (tail as f64 * CACHE_READ_WEIGHT * 0.5) as i64,
        ));
    }

    out.sort_by_key(|s| std::cmp::Reverse(s.wasted_tokens));
    out
}

// -------------------------------------------------------------------- Rapport

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WasteFilter {
    pub project_id: Option<i64>,
    pub agent_id: Option<i64>,
    pub cli_id: Option<String>,
    pub session_id: Option<String>,
    /// Fenêtre d'analyse en jours (30 par défaut).
    pub days: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWaste {
    pub cli_id: String,
    pub session_id: String,
    pub cwd: String,
    pub agent_id: Option<i64>,
    pub project_id: Option<i64>,
    pub started_at: i64,
    pub ended_at: i64,
    pub turns: usize,
    pub tool_calls: usize,
    pub total_tokens: i64,
    /// Estimation approximative, plafonnée aux tokens de la session.
    pub wasted_tokens: i64,
    /// `low`, `medium` ou `high`.
    pub severity: &'static str,
    pub signals: Vec<Signal>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentWaste {
    pub agent_id: i64,
    pub wasted_tokens: i64,
    pub severity: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KindTotal {
    pub kind: &'static str,
    pub sessions: usize,
    pub wasted_tokens: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WasteReport {
    /// Sessions analysées (journaux Claude Code et Codex).
    pub analyzed: usize,
    pub total_tokens: i64,
    pub wasted_tokens: i64,
    /// Les sessions les plus gaspilleuses (50 au plus).
    pub sessions: Vec<SessionWaste>,
    pub by_kind: Vec<KindTotal>,
    /// Gaspillage par agent de la station (toutes les sessions, pas seulement le top).
    pub agents: Vec<AgentWaste>,
}

/// Fort : au moins 2 M de tokens gaspillés, ou 10 % de la session (100 000 au moins).
/// Moyen : au moins 300 000, ou 5 % de la session (20 000 au moins).
fn severity(wasted: i64, total: i64) -> &'static str {
    if wasted >= 2_000_000 || (wasted >= 100_000 && wasted * 10 >= total) {
        "high"
    } else if wasted >= 300_000 || (wasted >= 20_000 && wasted * 20 >= total) {
        "medium"
    } else {
        "low"
    }
}

fn rank(sev: &str) -> u8 {
    match sev {
        "high" => 2,
        "medium" => 1,
        _ => 0,
    }
}

type CacheMap = HashMap<PathBuf, (i64, u64, Arc<Trace>)>;
static CACHE: OnceLock<Mutex<CacheMap>> = OnceLock::new();

fn parse_file(path: &Path, cli: &str) -> Option<Arc<Trace>> {
    let md = std::fs::metadata(path).ok()?;
    let mtime = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64);
    let cache = CACHE.get_or_init(Default::default);
    if let Ok(c) = cache.lock()
        && let Some((m, s, t)) = c.get(path)
        && *m == mtime
        && *s == md.len()
    {
        return Some(t.clone());
    }
    let f = std::fs::File::open(path).ok()?;
    let r = BufReader::with_capacity(1 << 20, f);
    let t = Arc::new(if cli == "claude" {
        parse_claude(r)
    } else {
        parse_codex(r)
    });
    if let Ok(mut c) = cache.lock() {
        c.insert(path.to_path_buf(), (mtime, md.len(), t.clone()));
    }
    Some(t)
}

/// Identifiant de session déduit du nom du fichier (pour ne lire que les bons).
fn sid_of(cli: &str, path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    if cli == "claude" {
        let parent = path.parent()?;
        if parent.file_name().is_some_and(|n| n == "subagents") {
            return parent.parent()?.file_name()?.to_str().map(String::from);
        }
        Some(stem.to_string())
    } else {
        // rollout-AAAA-MM-JJTHH-MM-SS-<uuid de 36 caractères>
        stem.get(stem.len().checked_sub(36)?..).map(String::from)
    }
}

/// Construit le rapport à partir des groupes de la base (qui donne session,
/// cwd et rattachement) et des journaux (qui donnent les appels d'outils).
pub fn build_report(
    groups: &[Group],
    resolver: &Resolver,
    roots: &Roots,
    f: &WasteFilter,
    now: i64,
) -> WasteReport {
    let since = now - f.days.unwrap_or(DEFAULT_DAYS).max(1) * DAY_MS;
    let mut at = Attributed::new(resolver);
    let mut wanted: HashMap<(String, String), crate::usage::Owner> = HashMap::new();
    for g in groups {
        if !matches!(g.cli_id.as_str(), "claude" | "codex")
            || g.last_ts < since
            || f.cli_id.as_ref().is_some_and(|c| *c != g.cli_id)
            || f.session_id.as_ref().is_some_and(|s| *s != g.session_id)
        {
            continue;
        }
        let o = at.owner(&g.cwd);
        if f.agent_id.is_some_and(|a| o.agent_id != Some(a))
            || f.project_id.is_some_and(|p| o.project_id != Some(p))
        {
            continue;
        }
        wanted.insert((g.cli_id.clone(), g.session_id.clone()), o);
    }
    let files = collect_files(roots, since);
    let mut sessions: Vec<SessionWaste> = Vec::new();
    let mut analyzed = HashSet::new();
    for path in files {
        let cli = if path.starts_with(&roots.claude) {
            "claude"
        } else if path.starts_with(&roots.codex) {
            "codex"
        } else {
            continue;
        };
        if path.extension().is_none_or(|e| e != "jsonl") {
            continue;
        }
        let Some(sid) = sid_of(cli, &path) else {
            continue;
        };
        let Some(&owner) = wanted.get(&(cli.to_string(), sid.clone())) else {
            continue;
        };
        let Some(t) = parse_file(&path, cli) else {
            continue;
        };
        if t.turns.is_empty() {
            continue;
        }
        analyzed.insert((cli, path.clone()));
        let total: i64 = t.turns.iter().map(Turn::total).sum();
        let signals = analyze(&t);
        let wasted = signals
            .iter()
            .map(|s| s.wasted_tokens)
            .sum::<i64>()
            .min(total);
        sessions.push(SessionWaste {
            cli_id: cli.into(),
            session_id: if t.session_id.is_empty() {
                sid
            } else {
                t.session_id.clone()
            },
            cwd: t.cwd.clone(),
            agent_id: owner.agent_id,
            project_id: owner.project_id,
            started_at: t.turns.first().map_or(0, |x| x.ts),
            ended_at: t.turns.last().map_or(0, |x| x.ts),
            turns: t.turns.len(),
            tool_calls: t.calls.len(),
            total_tokens: total,
            wasted_tokens: wasted,
            severity: severity(wasted, total),
            signals,
        });
    }
    let total_tokens = sessions.iter().map(|s| s.total_tokens).sum();
    let wasted_tokens = sessions.iter().map(|s| s.wasted_tokens).sum();
    let mut agents: HashMap<i64, AgentWaste> = HashMap::new();
    let mut kinds: HashMap<&'static str, (usize, i64)> = HashMap::new();
    for s in &sessions {
        for g in &s.signals {
            let e = kinds.entry(g.kind).or_default();
            e.0 += 1;
            e.1 += g.wasted_tokens;
        }
        if let Some(a) = s.agent_id {
            let e = agents.entry(a).or_insert(AgentWaste {
                agent_id: a,
                wasted_tokens: 0,
                severity: "low",
            });
            e.wasted_tokens += s.wasted_tokens;
            if rank(s.severity) > rank(e.severity) {
                e.severity = s.severity;
            }
        }
    }
    let mut by_kind: Vec<KindTotal> = kinds
        .into_iter()
        .map(|(kind, (sessions, wasted_tokens))| KindTotal {
            kind,
            sessions,
            wasted_tokens,
        })
        .collect();
    by_kind.sort_by_key(|k| std::cmp::Reverse(k.sessions));
    let mut agents: Vec<AgentWaste> = agents.into_values().collect();
    agents.sort_by_key(|a| a.agent_id);
    let n = analyzed.len();
    sessions.retain(|s| !s.signals.is_empty());
    sessions.sort_by_key(|s| std::cmp::Reverse(s.wasted_tokens));
    sessions.truncate(TOP_SESSIONS);
    WasteReport {
        analyzed: n,
        total_tokens,
        wasted_tokens,
        sessions,
        by_kind,
        agents,
    }
}

/// Rapport de gaspillage par projet, agent ou session (métadonnées seules).
#[tauri::command]
pub async fn waste_report(
    app: tauri::AppHandle,
    filter: Option<WasteFilter>,
) -> Result<WasteReport, String> {
    use tauri::Manager;
    let f = filter.unwrap_or_default();
    let home = app.path().home_dir().map_err(|e| e.to_string())?;
    let roots = Roots::from_home(&home);
    with_conn(app, move |c| {
        let now = super::ingest::now_ms();
        let days = f.days.unwrap_or(DEFAULT_DAYS).max(1);
        let groups = load_groups(c, Some(now - days * DAY_MS))?;
        let resolver = Resolver::load(c)?;
        Ok(build_report(&groups, &resolver, &roots, &f, now))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn call(name: &str, args: &str, path: Option<&str>) -> Call {
        Call {
            name: name.into(),
            hash: fnv(&[name.as_bytes(), args.as_bytes()]),
            path: path.map(String::from),
        }
    }

    fn turn(fresh: i64, cr: i64, cw: i64) -> Turn {
        Turn {
            ts: 0,
            fresh,
            cache_read: cr,
            cache_write: cw,
            output: 100,
        }
    }

    fn kinds(t: &Trace) -> Vec<&'static str> {
        let mut k: Vec<_> = analyze(t).iter().map(|s| s.kind).collect();
        k.sort_unstable();
        k
    }

    #[test]
    fn fichier_relu_trois_fois() {
        let mut t = Trace::default();
        for _ in 0..3 {
            t.calls
                .push(call("Read", "{\"file_path\":\"a\"}", Some("src/a.rs")));
            t.calls.push(call("Bash", "{\"command\":\"ls\"}", None));
            t.calls.push(call("Edit", "{\"n\":1}", None));
        }
        // Deux lectures seulement d'un autre fichier : pas de signal.
        t.calls.push(call("Read", "x", Some("src/b.rs")));
        t.calls.push(call("Read", "y", Some("src/b.rs")));
        let k = kinds(&t);
        // La séquence Read, Bash, Edit répétée 3 fois est une boucle : les lectures
        // ne sont pas comptées une seconde fois.
        assert_eq!(k, ["loop"]);
        let mut t2 = Trace::default();
        for i in 0..3 {
            t2.calls.push(call("Read", "{}", Some("src/a.rs")));
            t2.calls.push(call("Edit", &format!("{{\"n\":{i}}}"), None));
            t2.calls
                .push(call("Grep", &format!("{{\"q\":{}}}", i * 7), None));
        }
        let s = analyze(&t2);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].kind, "reread");
        assert_eq!(s[0].count, 1);
        assert_eq!(s[0].wasted_tokens, 2 * READ_TOKENS);
        assert_eq!(s[0].detail.as_deref(), Some("src/a.rs"));
        assert!(!s[0].advice_fr.is_empty() && !s[0].advice_en.is_empty());
    }

    #[test]
    fn deux_lectures_ne_signalent_rien() {
        let mut t = Trace::default();
        t.calls.push(call("Read", "a", Some("a.rs")));
        t.calls.push(call("Read", "a", Some("a.rs")));
        assert!(analyze(&t).is_empty());
    }

    #[test]
    fn appel_identique_repete() {
        let mut t = Trace::default();
        for _ in 0..4 {
            t.calls
                .push(call("Bash", "{\"command\":\"cargo test\"}", None));
            t.calls.push(call("Edit", "{}", None));
            // Les attentes ne comptent pas.
            t.calls.push(call("sleep", "{\"ms\":1}", None));
            t.calls
                .push(call("Grep", &format!("{}", t.calls.len()), None));
        }
        let s = analyze(&t);
        assert!(
            s.iter()
                .any(|x| x.kind == "repeat" && x.detail.as_deref() == Some("Bash"))
        );
        assert!(!s.iter().any(|x| x.detail.as_deref() == Some("sleep")));
    }

    #[test]
    fn boucle_de_sequence() {
        let mut t = Trace::default();
        t.calls.push(call("Read", "z", None));
        for _ in 0..4 {
            t.calls.push(call("Edit", "{\"a\":1}", None));
            t.calls.push(call("Bash", "{\"command\":\"test\"}", None));
        }
        let s = analyze(&t);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].kind, "loop");
        assert_eq!(s[0].detail.as_deref(), Some("Edit → Bash ×4"));
        assert_eq!(s[0].wasted_tokens, 3 * 2 * CALL_TOKENS);
    }

    #[test]
    fn cache_froid() {
        let mut t = Trace::default();
        t.turns.push(turn(10, 0, 40_000)); // premier tour : normal
        for _ in 0..3 {
            t.turns.push(turn(10, 1_000, 30_000));
        }
        t.turns.push(turn(10, 30_000, 100));
        let s = analyze(&t);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].kind, "coldCache");
        assert_eq!(s[0].count, 3);
        assert_eq!(s[0].wasted_tokens, 3 * 30_010);
        // Deux tours froids seulement : rien.
        let mut u = Trace::default();
        u.turns.push(turn(0, 0, 40_000));
        u.turns.push(turn(0, 100, 30_000));
        u.turns.push(turn(0, 100, 30_000));
        u.turns.push(turn(0, 30_000, 0));
        assert!(analyze(&u).is_empty());
    }

    #[test]
    fn contexte_qui_gonfle() {
        let mut t = Trace::default();
        for i in 0..12 {
            t.turns.push(turn(100, 40_000 + i * 15_000, 500));
        }
        let s = analyze(&t);
        assert_eq!(s.len(), 1, "{s:?}");
        assert_eq!(s[0].kind, "bloat");
        assert!(s[0].count >= 4 && s[0].wasted_tokens > 0);
        // Même taille mais stable : pas de signal.
        let mut u = Trace::default();
        for _ in 0..12 {
            u.turns.push(turn(100, 200_000, 500));
        }
        assert!(analyze(&u).is_empty());
        // Gonfle puis compacte (chute) : la série suivante est courte, rien.
        let mut v = Trace::default();
        for i in 0..5 {
            v.turns.push(turn(100, 60_000 + i * 20_000, 0));
        }
        v.turns.push(turn(100, 20_000, 0));
        assert!(analyze(&v).is_empty());
    }

    #[test]
    fn session_tres_longue() {
        let mut t = Trace::default();
        for _ in 0..160 {
            t.turns.push(turn(10, 50_000, 10));
        }
        assert_eq!(kinds(&t), ["longNoCompact"]);
        t.compactions = 1;
        assert!(analyze(&t).is_empty());
        let mut short = Trace::default();
        for _ in 0..149 {
            short.turns.push(turn(10, 50_000, 10));
        }
        assert!(analyze(&short).is_empty());
    }

    #[test]
    fn severite() {
        assert_eq!(severity(3_000_000, 1_000_000_000), "high");
        assert_eq!(severity(150_000, 1_000_000), "high");
        assert_eq!(severity(30_000, 100_000), "medium");
        assert_eq!(severity(400_000, 1_000_000_000), "medium");
        assert_eq!(severity(50_000, 1_000_000_000), "low");
        assert_eq!(severity(500, 10_000), "low");
    }

    const CL_A: &str = r#"{"type":"assistant","timestamp":"2026-12-09T09:30:22.425Z","cwd":"D:\\p","sessionId":"s1","requestId":"r1","message":{"id":"m1","model":"claude-sonnet-5-5","content":[{"type":"text","text":"SECRET-TEXT"},{"type":"tool_use","name":"Read","input":{"file_path":"D:\\p\\Src\\a.rs"}}],"usage":{"input_tokens":2,"output_tokens":10,"cache_creation_input_tokens":100,"cache_read_input_tokens":50}}}"#;
    const CL_B: &str = r#"{"type":"assistant","timestamp":"2026-12-09T09:30:23.425Z","cwd":"D:\\p","sessionId":"s1","requestId":"r1","message":{"id":"m1","model":"claude-sonnet-5-5","content":[{"type":"tool_use","name":"Bash","input":{"command":"echo SECRET-CMD"}}],"usage":{"input_tokens":2,"output_tokens":42,"cache_creation_input_tokens":100,"cache_read_input_tokens":50}}}"#;

    #[test]
    fn lecture_journal_claude() {
        let compact = r#"{"type":"system","subtype":"compact_boundary"}"#;
        let data = format!("{CL_A}\n{CL_B}\n{compact}\nnot json \"type\":\"assistant\"\n");
        let t = parse_claude(Cursor::new(data));
        assert_eq!((t.session_id.as_str(), t.cwd.as_str()), ("s1", "D:\\p"));
        // Même réponse sur deux lignes : un seul tour, maximum de chaque compteur.
        assert_eq!(t.turns.len(), 1);
        assert_eq!((t.turns[0].output, t.turns[0].cache_write), (42, 100));
        assert_eq!(t.calls.len(), 2);
        assert_eq!(t.calls[0].name, "Read");
        assert!(t.calls[0].path.as_deref().unwrap().ends_with("src/a.rs") || cfg!(not(windows)));
        assert!(t.calls[1].path.is_none());
        assert_eq!(t.compactions, 1);
        // Aucun texte de message ne se retrouve dans la structure.
        assert!(!format!("{t:?}").contains("SECRET"));
    }

    const CX: &str = concat!(
        r#"{"timestamp":"2026-12-09T09:00:00.000Z","type":"session_meta","payload":{"id":"sess-x","cwd":"D:\\p"}}"#,
        "\n",
        r#"{"timestamp":"2026-12-09T09:00:01.000Z","type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"sed -n 1,80p src/main.rs\"]}"}}"#,
        "\n",
        r#"{"timestamp":"2026-12-09T09:00:02.000Z","type":"response_item","payload":{"type":"function_call_output","output":"SECRET-OUT"}}"#,
        "\n",
        r#"{"timestamp":"2026-12-09T09:00:03.000Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1000,"cached_input_tokens":400,"output_tokens":50}}}}"#,
        "\n",
        r#"{"timestamp":"2026-12-09T09:00:04.000Z","type":"compacted","payload":{"message":"x"}}"#,
        "\n"
    );

    #[test]
    fn lecture_journal_codex() {
        let t = parse_codex(Cursor::new(CX));
        assert_eq!((t.session_id.as_str(), t.cwd.as_str()), ("sess-x", "D:\\p"));
        assert_eq!(t.turns.len(), 1);
        assert_eq!((t.turns[0].fresh, t.turns[0].cache_read), (600, 400));
        assert_eq!(t.calls.len(), 1);
        assert_eq!(t.calls[0].path.as_deref(), Some("src/main.rs"));
        assert_eq!(t.compactions, 1);
        assert!(!format!("{t:?}").contains("SECRET"));
    }

    #[test]
    fn fichiers_lus_par_commande() {
        let r = read_path_from_command;
        assert_eq!(r("cat src/a.rs").as_deref(), Some("src/a.rs"));
        assert_eq!(
            r("sed -n '1,200p' src/b.rs | head").as_deref(),
            Some("src/b.rs")
        );
        assert_eq!(
            r("Get-Content -Raw README.md")
                .map(|p| p.to_lowercase())
                .as_deref(),
            Some("readme.md")
        );
        assert_eq!(r("git status"), None);
        assert_eq!(r("cargo test"), None);
        assert_eq!(r("cat"), None);
    }

    #[test]
    fn identifiant_de_session_par_nom() {
        let p = Path::new("x/projects/enc/abc-123.jsonl");
        assert_eq!(sid_of("claude", p).as_deref(), Some("abc-123"));
        let p = Path::new("x/projects/enc/abc-123/subagents/agent-1.jsonl");
        assert_eq!(sid_of("claude", p).as_deref(), Some("abc-123"));
        let p = Path::new(
            "s/2026/12/09/rollout-2026-12-09T09-00-00-01a1693d-7b72-7220-9558-7da9b457cead.jsonl",
        );
        assert_eq!(
            sid_of("codex", p).as_deref(),
            Some("01a1693d-7b72-7220-9558-7da9b457cead")
        );
    }

    #[test]
    fn rapport_filtre_par_projet_et_agent() {
        let dir = std::env::temp_dir().join(format!("psas-waste-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let roots = Roots::from_home(&dir);
        let enc = roots.claude.join("enc");
        std::fs::create_dir_all(&enc).unwrap();
        // Une session « s1 » : le même fichier Read trois fois (3 tours distincts).
        let mut body = String::new();
        for i in 0..3 {
            body.push_str(&format!(
                r#"{{"type":"assistant","timestamp":"2026-12-09T09:3{i}:00.000Z","cwd":"D:\\p","sessionId":"s1","requestId":"r{i}","message":{{"id":"m{i}","model":"claude-sonnet-5-5","content":[{{"type":"tool_use","name":"Read","input":{{"file_path":"a.rs"}}}}],"usage":{{"input_tokens":1,"output_tokens":1,"cache_read_input_tokens":10}}}}}}"#
            ));
            body.push('\n');
        }
        std::fs::write(enc.join("s1.jsonl"), body).unwrap();
        let g = |sid: &str, cwd: &str| Group {
            cli_id: "claude".into(),
            session_id: sid.into(),
            cwd: cwd.into(),
            model: "claude-sonnet-5-5".into(),
            first_ts: 1_000,
            last_ts: i64::MAX / 4,
            input: 3,
            output: 3,
            cache_read: 30,
            cache_write: 0,
        };
        let resolver = Resolver::new(
            true,
            [("D:/p/wt".to_string(), 9, 1)],
            [("D:/p".to_string(), 1), ("D:/q".to_string(), 2)],
        );
        let groups = [g("s1", "D:/p/wt"), g("s2", "D:/q")];
        let now = crate::usage::ingest::now_ms();
        let f = |p: Option<i64>, a: Option<i64>| WasteFilter {
            project_id: p,
            agent_id: a,
            days: Some(100_000),
            ..Default::default()
        };
        let rep = build_report(&groups, &resolver, &roots, &f(Some(1), None), now);
        assert_eq!(rep.sessions.len(), 1);
        assert_eq!(rep.sessions[0].signals[0].kind, "reread");
        assert_eq!(rep.agents.len(), 1);
        assert_eq!(rep.agents[0].agent_id, 9);
        let none = build_report(&groups, &resolver, &roots, &f(Some(2), None), now);
        assert!(none.sessions.is_empty());
        let other = build_report(&groups, &resolver, &roots, &f(None, Some(5)), now);
        assert_eq!(other.analyzed, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
