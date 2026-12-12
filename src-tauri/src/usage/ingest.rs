//! Lecture incrémentale des journaux : offset mémorisé par fichier, seules les
//! lignes complètes sont consommées.

use super::store::{self, FileState};
use super::{RateSnapshot, claude, codex, gemini, grok};
use rusqlite::Connection;
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const DAY_MS: i64 = 86_400_000;
/// Fenêtre du scan initial.
pub const INITIAL_DAYS: i64 = 30;

#[derive(Debug, Clone)]
pub struct Roots {
    pub claude: PathBuf,
    pub codex: PathBuf,
    pub grok: PathBuf,
    pub gemini: PathBuf,
}

impl Roots {
    pub fn from_home(home: &Path) -> Self {
        Self {
            claude: home.join(".claude").join("projects"),
            codex: home.join(".codex").join("sessions"),
            grok: home.join(".grok").join("sessions"),
            gemini: home.join(".gemini").join("tmp"),
        }
    }

    pub fn all(&self) -> [&PathBuf; 4] {
        [&self.claude, &self.codex, &self.grok, &self.gemini]
    }

    /// CLI propriétaire d'un fichier de journal, `None` pour tout autre fichier.
    fn cli_for(&self, path: &Path) -> Option<&'static str> {
        let ext = path.extension().and_then(|x| x.to_str()).unwrap_or("");
        if path.starts_with(&self.claude) {
            (ext == "jsonl").then_some("claude")
        } else if path.starts_with(&self.codex) {
            (ext == "jsonl").then_some("codex")
        } else if path.starts_with(&self.grok) {
            path.file_name()
                .is_some_and(|n| n == "usage.json")
                .then_some("grok")
        } else if path.starts_with(&self.gemini) {
            let in_chats = path
                .ancestors()
                .skip(1)
                .any(|a| a.file_name().is_some_and(|n| n == "chats"));
            (in_chats && (ext == "jsonl" || ext == "json")).then_some("gemini")
        } else {
            None
        }
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn mtime_ms(md: &std::fs::Metadata) -> i64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn walk(
    dir: &Path,
    depth: u32,
    min_mtime: i64,
    keep: &dyn Fn(&Path) -> bool,
    out: &mut Vec<PathBuf>,
) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(md) = e.metadata() else { continue };
        if md.is_dir() {
            if depth > 0 {
                walk(&p, depth - 1, min_mtime, keep, out);
            }
        } else if mtime_ms(&md) >= min_mtime && keep(&p) {
            out.push(p);
        }
    }
}

/// Fichiers journaux modifiés depuis `min_mtime` (ms).
pub fn collect_files(roots: &Roots, min_mtime: i64) -> Vec<PathBuf> {
    let mut v = Vec::new();
    let keep = |p: &Path| roots.cli_for(p).is_some();
    walk(&roots.claude, 4, min_mtime, &keep, &mut v);
    walk(&roots.codex, 5, min_mtime, &keep, &mut v);
    walk(&roots.grok, 3, min_mtime, &keep, &mut v);
    walk(&roots.gemini, 4, min_mtime, &keep, &mut v);
    v
}

/// Ingère les lignes nouvelles d'un fichier. Renvoie le nombre de lignes de la base modifiées.
pub fn ingest_file(conn: &mut Connection, cli: &str, path: &Path) -> Result<usize, String> {
    let md = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let (size, mtime) = (md.len() as i64, mtime_ms(&md));
    let key = path.to_string_lossy().into_owned();
    let prev = store::file_state(conn, &key)?;
    if matches!(&prev, Some(p) if p.size == size && p.mtime == mtime) {
        return Ok(0);
    }
    let whole = cli == "grok" || (cli == "gemini" && path.extension().is_some_and(|x| x == "json"));
    if whole {
        return ingest_whole(conn, cli, path, &key, (size, mtime));
    }
    let mut offset = match &prev {
        Some(p) if size >= p.read_offset => p.read_offset,
        _ => 0, // nouveau fichier ou fichier tronqué
    };
    let mut ctx: codex::Ctx = match (&prev, offset) {
        (Some(p), o) if o > 0 => p
            .ctx
            .as_deref()
            .and_then(|c| serde_json::from_str(c).ok())
            .unwrap_or_default(),
        _ => codex::Ctx::default(),
    };
    if (cli == "codex" || cli == "gemini") && ctx.sid.is_empty() {
        ctx.sid = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
    }
    if cli == "gemini" && ctx.cwd.is_empty() {
        ctx.cwd = gemini::project_root(path).unwrap_or_default();
    }

    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    file.seek(SeekFrom::Start(offset as u64))
        .map_err(|e| e.to_string())?;
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let tx = conn.transaction().map_err(store::db_err)?;
    let mut changed = 0;
    let mut rate: Option<RateSnapshot> = None;
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = reader
            .read_until(b'\n', &mut buf)
            .map_err(|e| e.to_string())?;
        if n == 0 || buf.last() != Some(&b'\n') {
            break; // fin de fichier ou ligne encore en cours d'écriture
        }
        offset += n as i64;
        let line = String::from_utf8_lossy(&buf);
        let line = line.trim_end();
        match cli {
            "claude" => {
                if let Some(e) = claude::parse_line(line) {
                    changed += store::upsert_event(&tx, &e)?;
                }
            }
            "codex" => {
                let p = codex::parse_line(line, &mut ctx);
                if let Some(e) = p.event {
                    changed += store::upsert_event(&tx, &e)?;
                }
                if let Some(r) = p.rate
                    && rate.as_ref().is_none_or(|x| r.ts >= x.ts)
                {
                    rate = Some(r);
                }
            }
            "gemini" => {
                if let Some(e) = gemini::parse_line(line, &mut ctx) {
                    changed += store::upsert_event(&tx, &e)?;
                }
            }
            _ => {}
        }
    }
    if let Some(r) = rate {
        store::save_rate(&tx, cli, &r)?;
    }
    let ctx_json = (cli == "codex" || cli == "gemini")
        .then(|| serde_json::to_string(&ctx).ok())
        .flatten();
    store::save_file_state(
        &tx,
        &key,
        cli,
        &FileState {
            read_offset: offset,
            size,
            mtime,
            ctx: ctx_json,
        },
    )?;
    tx.commit().map_err(store::db_err)?;
    Ok(changed)
}

/// Fichiers réécrits en entier (Grok `usage.json`, ancien `session-*.json` de
/// Gemini) : relus complètement, la déduplication évite les doublons.
fn ingest_whole(
    conn: &mut Connection,
    cli: &str,
    path: &Path,
    key: &str,
    (size, mtime): (i64, i64),
) -> Result<usize, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let events = if cli == "grok" {
        let (sid, cwd) = grok::location(path);
        grok::parse_usage(&text, &sid, &cwd)
    } else {
        let mut ctx = codex::Ctx {
            sid: path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            cwd: gemini::project_root(path).unwrap_or_default(),
            ..codex::Ctx::default()
        };
        gemini::parse_conversation(&text, &mut ctx)
    };
    let tx = conn.transaction().map_err(store::db_err)?;
    let mut changed = 0;
    for e in &events {
        changed += store::upsert_event(&tx, e)?;
    }
    store::save_file_state(
        &tx,
        key,
        cli,
        &FileState {
            read_offset: size,
            size,
            mtime,
            ctx: None,
        },
    )?;
    tx.commit().map_err(store::db_err)?;
    Ok(changed)
}

/// Scan de tous les journaux récents. Renvoie le nombre de lignes modifiées.
pub fn scan(conn: &mut Connection, roots: &Roots, min_mtime: i64) -> Result<usize, String> {
    let mut total = 0;
    for p in collect_files(roots, min_mtime) {
        if let Some(cli) = roots.cli_for(&p) {
            // Un fichier illisible n'arrête pas le reste.
            total += ingest_file(conn, cli, &p).unwrap_or(0);
        }
    }
    Ok(total)
}

fn ingest_paths(conn: &mut Connection, roots: &Roots, paths: &HashSet<PathBuf>) -> usize {
    paths
        .iter()
        .filter(|p| p.is_file())
        .filter_map(|p| roots.cli_for(p).map(|c| (c, p)))
        .map(|(c, p)| ingest_file(conn, c, p).unwrap_or(0))
        .sum()
}

/// Bloquant : scan initial, puis surveillance débouncée (~1 s) avec `notify`.
/// `on_change` est appelé après chaque lot qui a modifié la base.
pub fn run(db_path: &Path, roots: &Roots, on_change: impl Fn()) {
    let Ok(mut conn) = crate::open_db(db_path) else {
        return;
    };
    let (tx, rx) = mpsc::channel();
    // Le watcher est créé avant le scan pour ne rien perdre entre les deux.
    let watcher = {
        use notify::{RecursiveMode, Watcher};
        notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
            let _ = tx.send(ev);
        })
        .ok()
        .map(|mut w| {
            for r in roots.all() {
                if r.is_dir() {
                    let _ = w.watch(r, RecursiveMode::Recursive);
                }
            }
            w
        })
    };
    let Some(_watcher) = watcher else {
        return;
    };
    let min = now_ms() - INITIAL_DAYS * DAY_MS;
    if scan(&mut conn, roots, min).unwrap_or(0) > 0 {
        on_change();
    }
    while let Ok(first) = rx.recv() {
        let mut paths = HashSet::new();
        let mut add = |ev: notify::Result<notify::Event>| {
            if let Ok(ev) = ev
                && matches!(
                    ev.kind,
                    notify::EventKind::Create(_) | notify::EventKind::Modify(_)
                )
            {
                paths.extend(ev.paths.into_iter().filter(|p| roots.cli_for(p).is_some()));
            }
        };
        add(first);
        // Débounce : 1 s de calme, mais au plus 5 s d'attente au total.
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            match rx.recv_timeout(Duration::from_secs(1)) {
                Ok(ev) => add(ev),
                Err(_) => break,
            }
        }
        if ingest_paths(&mut conn, roots, &paths) > 0 {
            on_change();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("psas-usage-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn msg(id: &str, req: &str, out: i64) -> String {
        format!(
            r#"{{"type":"assistant","timestamp":"2026-12-09T09:30:22.425Z","cwd":"D:\\p","sessionId":"s1","requestId":"{req}","message":{{"id":"{id}","model":"claude-sonnet-4-5","usage":{{"input_tokens":1,"output_tokens":{out},"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}}}}"#
        )
    }

    fn sums(conn: &Connection) -> (i64, i64) {
        conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(output),0) FROM usage_events",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    }

    #[test]
    fn lecture_incrementale_et_dedoublonnage() {
        let d = dir("inc");
        let f = d.join("a.jsonl");
        let mut conn = Connection::open_in_memory().unwrap();
        store::init(&conn).unwrap();
        let mut w = std::fs::File::create(&f).unwrap();
        // Même réponse sur deux lignes (sortie 5 puis 9), plus une réponse distincte.
        writeln!(w, "{}", msg("m1", "r1", 5)).unwrap();
        writeln!(w, "{}", msg("m1", "r1", 9)).unwrap();
        writeln!(w, "{}", msg("m2", "r2", 3)).unwrap();
        w.flush().unwrap();
        ingest_file(&mut conn, "claude", &f).unwrap();
        assert_eq!(sums(&conn), (2, 12));
        // Relecture sans changement : rien.
        assert_eq!(ingest_file(&mut conn, "claude", &f).unwrap(), 0);
        // Ajout d'une ligne complète puis d'une ligne partielle.
        writeln!(w, "{}", msg("m3", "r3", 1)).unwrap();
        let partial = msg("m4", "r4", 100);
        write!(w, "{}", &partial[..40]).unwrap();
        w.flush().unwrap();
        ingest_file(&mut conn, "claude", &f).unwrap();
        assert_eq!(sums(&conn), (3, 13));
        // La ligne partielle est terminée : elle est lue, sans relire le reste.
        writeln!(w, "{}", &partial[40..]).unwrap();
        w.flush().unwrap();
        ingest_file(&mut conn, "claude", &f).unwrap();
        assert_eq!(sums(&conn), (4, 113));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn codex_etat_conserve_entre_lectures() {
        let d = dir("cdx");
        let f = d.join("rollout-x.jsonl");
        let mut conn = Connection::open_in_memory().unwrap();
        store::init(&conn).unwrap();
        let tc = |ts: &str, i: i64, o: i64| {
            format!(
                r#"{{"timestamp":"{ts}","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":{i},"cached_input_tokens":0,"output_tokens":{o}}}}},"rate_limits":{{"primary":{{"used_percent":{o}.0,"window_minutes":300,"resets_at":1800000000}}}}}}}}"#
            )
        };
        let mut w = std::fs::File::create(&f).unwrap();
        writeln!(w, r#"{{"timestamp":"2026-12-06T01:00:00Z","type":"session_meta","payload":{{"id":"S","cwd":"D:\\p"}}}}"#).unwrap();
        writeln!(w, "{}", tc("2026-12-06T01:01:00Z", 100, 10)).unwrap();
        w.flush().unwrap();
        ingest_file(&mut conn, "codex", &f).unwrap();
        writeln!(w, "{}", tc("2026-12-06T01:02:00Z", 300, 40)).unwrap();
        w.flush().unwrap();
        ingest_file(&mut conn, "codex", &f).unwrap();
        let (n, out): (i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), SUM(output) FROM usage_events WHERE cwd = 'D:\\p' AND cli_session_id = 'S'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((n, out), (2, 40));
        let r = store::load_rate(&conn, "codex").unwrap().unwrap();
        assert_eq!(r.primary.unwrap().used_percent, 40.0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn grok_fichier_reecrit_sans_doublon() {
        let d = dir("grok");
        let roots = Roots::from_home(&d);
        let sess = roots.grok.join("D%3A%5Cp%5Capp").join("01abc");
        std::fs::create_dir_all(&sess).unwrap();
        let f = sess.join("usage.json");
        let usage = |out: i64, extra: &str| {
            format!(
                r#"{{"sessionId":"01abc","updatedAt":"2026-12-10T10:00:00Z","turns":[{{"turnNumber":1,"endedAt":"2026-12-10T09:00:00Z","inputTokens":100,"outputTokens":{out},"cachedReadTokens":40,"primaryModelId":"grok-4.7-build"}}{extra}]}}"#
            )
        };
        let mut conn = Connection::open_in_memory().unwrap();
        store::init(&conn).unwrap();
        // Les autres fichiers du dossier de session ne sont pas des journaux.
        assert_eq!(roots.cli_for(&f), Some("grok"));
        assert_eq!(roots.cli_for(&sess.join("events.jsonl")), None);
        assert_eq!(roots.cli_for(&sess.join("usage.json.lock")), None);
        std::fs::write(&f, usage(10, "")).unwrap();
        assert_eq!(ingest_file(&mut conn, "grok", &f).unwrap(), 1);
        assert_eq!(ingest_file(&mut conn, "grok", &f).unwrap(), 0);
        // Fichier réécrit avec un tour de plus : le premier n'est pas recompté.
        let t2 = r#",{"turnNumber":2,"endedAt":"2026-12-10T10:00:00Z","inputTokens":50,"outputTokens":5,"cachedReadTokens":0,"primaryModelId":"grok-4.7-build"}"#;
        std::fs::write(&f, usage(10, t2)).unwrap();
        ingest_file(&mut conn, "grok", &f).unwrap();
        let (n, out, cwd): (i64, i64, String) = conn
            .query_row(
                "SELECT COUNT(*), SUM(output), MIN(cwd) FROM usage_events WHERE cli_id = 'grok'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((n, out, cwd.as_str()), (2, 15, r"D:\p\app"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn gemini_jsonl_incremental_et_cwd() {
        let d = dir("gem");
        let roots = Roots::from_home(&d);
        let proj = roots.gemini.join("monprojet");
        let chats = proj.join("chats");
        std::fs::create_dir_all(&chats).unwrap();
        std::fs::write(proj.join(".project_root"), "D:\\p\\app").unwrap();
        let f = chats.join("session-2026-12-01T10-00-abcd.jsonl");
        assert_eq!(roots.cli_for(&f), Some("gemini"));
        assert_eq!(roots.cli_for(&proj.join("logs.json")), None);
        let reply = |id: &str, out: i64| {
            format!(
                r#"{{"id":"{id}","timestamp":"2026-12-01T10:00:05.000Z","type":"gemini","content":"x","model":"gemini-3.6-flash","tokens":{{"input":100,"output":{out},"cached":0,"thoughts":0,"tool":0,"total":0}}}}"#
            )
        };
        let mut conn = Connection::open_in_memory().unwrap();
        store::init(&conn).unwrap();
        let mut w = std::fs::File::create(&f).unwrap();
        writeln!(w, r#"{{"sessionId":"sg","projectHash":"h","kind":"main"}}"#).unwrap();
        writeln!(w, "{}", reply("m1", 7)).unwrap();
        w.flush().unwrap();
        ingest_file(&mut conn, "gemini", &f).unwrap();
        // Le message est réécrit à l'identique, puis un deuxième arrive.
        writeln!(w, "{}", reply("m1", 7)).unwrap();
        writeln!(w, "{}", reply("m2", 3)).unwrap();
        w.flush().unwrap();
        ingest_file(&mut conn, "gemini", &f).unwrap();
        let (n, out, sid, cwd): (i64, i64, String, String) = conn
            .query_row(
                "SELECT COUNT(*), SUM(output), MIN(cli_session_id), MIN(cwd) FROM usage_events WHERE cli_id = 'gemini'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            (n, out, sid.as_str(), cwd.as_str()),
            (2, 10, "sg", r"D:\p\app")
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
