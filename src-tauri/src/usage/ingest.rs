//! Lecture incrémentale des journaux : offset mémorisé par fichier, seules les
//! lignes complètes sont consommées.

use super::store::{self, FileState};
use super::{RateSnapshot, claude, codex};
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
}

impl Roots {
    pub fn from_home(home: &Path) -> Self {
        Self {
            claude: home.join(".claude").join("projects"),
            codex: home.join(".codex").join("sessions"),
        }
    }

    fn cli_for(&self, path: &Path) -> Option<&'static str> {
        if path.starts_with(&self.claude) {
            Some("claude")
        } else if path.starts_with(&self.codex) {
            Some("codex")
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

fn walk(dir: &Path, depth: u32, min_mtime: i64, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(md) = e.metadata() else { continue };
        if md.is_dir() {
            if depth > 0 {
                walk(&p, depth - 1, min_mtime, out);
            }
        } else if p.extension().is_some_and(|x| x == "jsonl") && mtime_ms(&md) >= min_mtime {
            out.push(p);
        }
    }
}

/// Fichiers journaux modifiés depuis `min_mtime` (ms).
pub fn collect_files(roots: &Roots, min_mtime: i64) -> Vec<PathBuf> {
    let mut v = Vec::new();
    walk(&roots.claude, 4, min_mtime, &mut v);
    walk(&roots.codex, 5, min_mtime, &mut v);
    v
}

/// Ingère les lignes nouvelles d'un fichier. Renvoie le nombre de lignes de la base modifiées.
pub fn ingest_file(conn: &mut Connection, cli: &str, path: &Path) -> Result<usize, String> {
    let md = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let (size, mtime) = (md.len() as i64, mtime_ms(&md));
    let key = path.to_string_lossy().into_owned();
    let prev = store::file_state(conn, &key)?;
    let mut offset = match &prev {
        Some(p) if p.size == size && p.mtime == mtime => return Ok(0),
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
    if cli == "codex" && ctx.sid.is_empty() {
        ctx.sid = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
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
            _ => {}
        }
    }
    if let Some(r) = rate {
        store::save_rate(&tx, cli, &r)?;
    }
    let ctx_json = (cli == "codex")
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
            for r in [&roots.claude, &roots.codex] {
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
                paths.extend(
                    ev.paths
                        .into_iter()
                        .filter(|p| p.extension().is_some_and(|x| x == "jsonl")),
                );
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
}
