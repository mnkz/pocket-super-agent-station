//! Compacteur de sorties : les grosses sorties d'outils (tests, logs, `git log`,
//! gros fichiers) n'entrent plus entières dans le contexte de l'agent.
//!
//! - Une sortie au-dessus du seuil est gardée en entier dans SQLite (FTS5, base
//!   à part de celle de l'utilisateur) sous un id ; l'agent reçoit le code de
//!   sortie, la taille brute, les lignes d'erreur détectées et la fin de la sortie.
//! - Outils MCP (`run_compact`, `search_output`, `read_compact`) : voir `mcp/tools.rs`.
//! - Hook Claude Code `PostToolUse` sur `Bash` : `psas.exe --hook post-bash ...`
//!   remplace la sortie par sa version compacte via `updatedToolOutput`
//!   (https://code.claude.com/docs/en/hooks, « PostToolUse decision control »).
//!   Limite documentée : ce hook ne se déclenche que pour les commandes qui
//!   réussissent ; `PostToolUseFailure` ne sait pas remplacer la sortie.
//!   Les hooks sont passés par lancement (`--settings`), jamais dans `~/.claude`.

use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Seuil par défaut : en dessous, la sortie est renvoyée telle quelle.
pub const DEFAULT_THRESHOLD: usize = 8 * 1024;
const MIN_THRESHOLD: usize = 512;
const TAIL_LINES: usize = 25;
const MAX_ERROR_LINES: usize = 30;
const MAX_LINE_CHARS: usize = 240;
/// Au-delà, la sortie gardée est tronquée.
const MAX_STORED_BYTES: usize = 2 * 1024 * 1024;
const MAX_STORED_LINE: usize = 2000;
/// Nombre de sorties gardées (les plus anciennes sont purgées).
const KEEP_OUTPUTS: i64 = 40;
const DEFAULT_TIMEOUT_S: u64 = 120;
const MAX_TIMEOUT_S: u64 = 600;
const MAX_CAPTURE: usize = 8 * 1024 * 1024;
const MAX_HOOK_STDIN: u64 = 16 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
const OUTLINE_MAX: usize = 120;
const EXTRACT_MAX_LINES: usize = 400;
const SEARCH_DEFAULT: usize = 8;
const SEARCH_MAX: usize = 30;

/// Le seuil effectif (borné) d'un réglage.
pub fn threshold(bytes: usize) -> usize {
    bytes.max(MIN_THRESHOLD)
}

/// Réglage utilisateur : le compacteur est-il activé ? (pour le pack Recommandé
/// et le lancement des agents). Défaut : non.
pub fn enabled(conn: &Connection) -> bool {
    crate::settings::load(conn).is_ok_and(|s| s.compact.enabled)
}

/// Seuil (octets) du réglage utilisateur.
pub fn configured_threshold(conn: &Connection) -> usize {
    threshold(
        crate::settings::load(conn)
            .map(|s| s.compact.threshold_bytes)
            .unwrap_or(DEFAULT_THRESHOLD),
    )
}

/// Base des sorties gardées, sous le dossier de données de l'application.
pub fn db_path(data_dir: &Path) -> PathBuf {
    data_dir.join("compact").join("outputs.db")
}

fn db_err(e: rusqlite::Error) -> String {
    format!("Sorties compactées : {e}")
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push('…');
    out
}

// ---------------------------------------------------------------------------
// Résumé

/// Ligne qui ressemble à une erreur ou à un échec (hors lignes `... ok`).
fn is_error_line(l: &str) -> bool {
    let t = l.trim_end();
    if t.ends_with("... ok") || t.ends_with("... ignored") || t.ends_with("... bench") {
        return false;
    }
    let low = t.to_lowercase();
    [
        "error",
        "fail",
        "panicked",
        "assertion",
        "traceback",
        "exception",
        "fatal",
    ]
    .iter()
    .any(|k| low.contains(k))
        || t.starts_with("---- ")
        || low.starts_with("test result")
}

/// Version compacte d'une sortie déjà gardée sous `id` : en-tête, lignes
/// d'erreur détectées (numérotées), fin de la sortie.
pub fn summarize(raw: &str, id: i64, exit_code: Option<i32>) -> String {
    let lines: Vec<&str> = raw.lines().collect();
    let code = exit_code.map_or(String::new(), |c| format!(", code {c}"));
    let mut out = format!(
        "[sortie compactée : {} octets, {} lignes{code} ; complète sous id={id}, \
         `search_output` {{id, query}} pour y chercher ou {{id, from, to}} pour lire des lignes]\n",
        raw.len(),
        lines.len()
    );
    let errors: Vec<(usize, &str)> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| is_error_line(l))
        .map(|(i, l)| (i + 1, *l))
        .collect();
    if !errors.is_empty() {
        out.push_str(&format!("Lignes d'erreur détectées ({}) :\n", errors.len()));
        for (n, l) in errors.iter().take(MAX_ERROR_LINES) {
            out.push_str(&format!("L{n}: {}\n", clip(l.trim_end(), MAX_LINE_CHARS)));
        }
        if errors.len() > MAX_ERROR_LINES {
            out.push_str(&format!("… +{} autres\n", errors.len() - MAX_ERROR_LINES));
        }
    }
    let tail: Vec<(usize, &str)> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
        .map(|(i, l)| (i + 1, *l))
        .collect();
    let from = tail.len().saturating_sub(TAIL_LINES);
    out.push_str(&format!(
        "Fin de la sortie ({} dernières lignes non vides) :\n",
        tail.len() - from
    ));
    for (n, l) in &tail[from..] {
        out.push_str(&format!("L{n}: {}\n", clip(l.trim_end(), MAX_LINE_CHARS)));
    }
    out
}

// ---------------------------------------------------------------------------
// Stockage SQLite FTS5

pub struct Store {
    conn: Connection,
}

/// Extrait trouvé par `search`.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub line: i64,
    pub text: String,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Sorties compactées : {e}"))?;
        }
        let conn = Connection::open(path).map_err(db_err)?;
        conn.busy_timeout(Duration::from_secs(5)).map_err(db_err)?;
        Self::init(conn)
    }

    #[cfg(test)]
    pub fn open_memory() -> Result<Self, String> {
        Self::init(Connection::open_in_memory().map_err(db_err)?)
    }

    fn init(conn: Connection) -> Result<Self, String> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS outputs (
                id INTEGER PRIMARY KEY,
                agent_id INTEGER NOT NULL,
                label TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                raw_bytes INTEGER NOT NULL,
                line_count INTEGER NOT NULL,
                exit_code INTEGER
            );
            CREATE TABLE IF NOT EXISTS raw_lines (
                out_id INTEGER NOT NULL,
                n INTEGER NOT NULL,
                text TEXT NOT NULL,
                PRIMARY KEY (out_id, n)
            ) WITHOUT ROWID;
            CREATE VIRTUAL TABLE IF NOT EXISTS lines
                USING fts5(text, out_id UNINDEXED, n UNINDEXED);",
        )
        .map_err(db_err)?;
        Ok(Self { conn })
    }

    /// Garde la sortie complète (tronquée à `MAX_STORED_BYTES`) et renvoie son id.
    pub fn save(
        &mut self,
        agent_id: i64,
        label: &str,
        exit_code: Option<i32>,
        raw: &str,
    ) -> Result<i64, String> {
        let mut end = raw.len().min(MAX_STORED_BYTES);
        while !raw.is_char_boundary(end) {
            end -= 1;
        }
        let kept = &raw[..end];
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        let tx = self.conn.transaction().map_err(db_err)?;
        let count = kept.lines().count() as i64;
        tx.execute(
            "INSERT INTO outputs (agent_id, label, created_at, raw_bytes, line_count, exit_code)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                agent_id,
                clip(label, 300),
                now,
                raw.len() as i64,
                count,
                exit_code
            ],
        )
        .map_err(db_err)?;
        let id = tx.last_insert_rowid();
        {
            let mut raw_ins = tx
                .prepare("INSERT INTO raw_lines (out_id, n, text) VALUES (?1, ?2, ?3)")
                .map_err(db_err)?;
            let mut fts_ins = tx
                .prepare("INSERT INTO lines (text, out_id, n) VALUES (?1, ?2, ?3)")
                .map_err(db_err)?;
            for (i, l) in kept.lines().enumerate() {
                let n = (i + 1) as i64;
                let l = clip(l, MAX_STORED_LINE);
                raw_ins.execute(params![id, n, l]).map_err(db_err)?;
                if !l.trim().is_empty() {
                    fts_ins.execute(params![l, id, n]).map_err(db_err)?;
                }
            }
        }
        let old = id - KEEP_OUTPUTS;
        tx.execute("DELETE FROM lines WHERE out_id <= ?1", [old])
            .map_err(db_err)?;
        tx.execute("DELETE FROM raw_lines WHERE out_id <= ?1", [old])
            .map_err(db_err)?;
        tx.execute("DELETE FROM outputs WHERE id <= ?1", [old])
            .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(id)
    }

    fn exists(&self, id: i64) -> Result<bool, String> {
        self.conn
            .query_row("SELECT COUNT(*) FROM outputs WHERE id = ?1", [id], |r| {
                r.get::<_, i64>(0)
            })
            .map(|n| n > 0)
            .map_err(db_err)
    }

    /// Lignes `from..=to` (numérotées à partir de 1) d'une sortie gardée.
    pub fn read_lines(&self, id: i64, from: i64, to: i64) -> Result<Vec<Hit>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT n, text FROM raw_lines WHERE out_id = ?1 AND n BETWEEN ?2 AND ?3 ORDER BY n")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![id, from, to], |r| {
                Ok(Hit {
                    line: r.get(0)?,
                    text: r.get(1)?,
                })
            })
            .map_err(db_err)?;
        rows.collect::<Result<_, _>>().map_err(db_err)
    }

    /// Recherche plein texte dans une sortie gardée : tous les mots, sinon l'un d'eux.
    pub fn search(&self, id: i64, query: &str, limit: usize) -> Result<Vec<Hit>, String> {
        if !self.exists(id)? {
            return Err(format!("Sortie {id} inconnue ou purgée"));
        }
        let words: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|w| !w.is_empty())
            .map(|w| format!("\"{w}\""))
            .collect();
        if words.is_empty() {
            return Err("Requête vide : donne au moins un mot".into());
        }
        let limit = limit.clamp(1, SEARCH_MAX) as i64;
        for joiner in [" ", " OR "] {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT n FROM lines WHERE lines MATCH ?1 AND out_id = ?2
                     ORDER BY CAST(n AS INTEGER) LIMIT ?3",
                )
                .map_err(db_err)?;
            let ns: Vec<i64> = stmt
                .query_map(params![words.join(joiner), id, limit], |r| r.get(0))
                .map_err(db_err)?
                .collect::<Result<_, _>>()
                .map_err(db_err)?;
            if ns.is_empty() {
                continue;
            }
            let mut hits = Vec::new();
            for n in ns {
                // Contexte : une ligne avant et après.
                for h in self.read_lines(id, (n - 1).max(1), n + 1)? {
                    if !hits.iter().any(|x: &Hit| x.line == h.line) {
                        hits.push(h);
                    }
                }
            }
            return Ok(hits);
        }
        Ok(Vec::new())
    }

    /// Garde ou compacte : sous le seuil la sortie est rendue telle quelle (rien
    /// n'est gardé), sinon elle est gardée et résumée. Renvoie `(texte, id)`.
    pub fn compact(
        &mut self,
        agent_id: i64,
        label: &str,
        exit_code: Option<i32>,
        raw: &str,
        threshold_bytes: usize,
    ) -> Result<(String, Option<i64>), String> {
        if raw.len() <= threshold(threshold_bytes) {
            return Ok((raw.to_string(), None));
        }
        let id = self.save(agent_id, label, exit_code, raw)?;
        let s = summarize(raw, id, exit_code);
        // Jamais plus gros que l'original.
        if s.len() >= raw.len() {
            return Ok((raw.to_string(), Some(id)));
        }
        Ok((s, Some(id)))
    }
}

fn format_hits(hits: &[Hit]) -> String {
    hits.iter()
        .map(|h| format!("L{}: {}", h.line, clip(&h.text, MAX_LINE_CHARS)))
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------------------------------------------------------------------------
// Exécution d'une commande (run_compact)

pub struct RunOutput {
    pub exit_code: Option<i32>,
    pub text: String,
    pub timed_out: bool,
}

fn drain<R: Read + Send + 'static>(mut r: R) -> (Arc<Mutex<Vec<u8>>>, std::thread::JoinHandle<()>) {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let b = Arc::clone(&buf);
    let h = std::thread::spawn(move || {
        let mut chunk = [0u8; 16 * 1024];
        while let Ok(n) = r.read(&mut chunk) {
            if n == 0 {
                break;
            }
            if let Ok(mut v) = b.lock()
                && v.len() < MAX_CAPTURE
            {
                v.extend_from_slice(&chunk[..n]);
            }
        }
    });
    (buf, h)
}

/// Lance `command` dans `dir` (shell du système), avec délai. Sortie standard
/// puis erreur standard, concaténées.
pub fn run_shell(dir: &Path, command: &str, timeout: Duration) -> Result<RunOutput, String> {
    use std::process::{Command, Stdio};
    let mut cmd;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd = Command::new("cmd");
        cmd.arg("/C").raw_arg(command);
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    {
        cmd = Command::new("sh");
        cmd.arg("-c").arg(command);
    }
    let mut child = cmd
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Lancement impossible : {e}"))?;
    let (out, h_out) = drain(child.stdout.take().ok_or("stdout indisponible")?);
    let (err, h_err) = drain(child.stderr.take().ok_or("stderr indisponible")?);
    let start = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break Some(s),
            None if start.elapsed() >= timeout => {
                timed_out = true;
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    // Un petit-fils peut garder les tubes ouverts : on n'attend pas indéfiniment.
    let wait = Instant::now();
    for h in [&h_out, &h_err] {
        while !h.is_finished() && wait.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let text = |b: &Arc<Mutex<Vec<u8>>>| {
        b.lock()
            .map(|v| String::from_utf8_lossy(&v).into_owned())
            .unwrap_or_default()
    };
    let (o, e) = (text(&out), text(&err));
    let mut all = o;
    if !e.trim().is_empty() {
        if !all.is_empty() && !all.ends_with('\n') {
            all.push('\n');
        }
        all.push_str(&e);
    }
    if timed_out {
        all.push_str(&format!(
            "\n[délai de {} s dépassé : commande arrêtée]\n",
            timeout.as_secs()
        ));
    }
    Ok(RunOutput {
        exit_code: status.and_then(|s| s.code()),
        text: all,
        timed_out,
    })
}

// ---------------------------------------------------------------------------
// Outils MCP (appelés par `mcp/tools.rs`)

/// `run_compact` : `{command, timeoutSeconds?}` dans le dossier de l'agent.
pub fn tool_run_compact(
    store: &mut Store,
    dir: &Path,
    agent_id: i64,
    threshold_bytes: usize,
    args: &Value,
) -> Result<Value, String> {
    let command = args
        .get("command")
        .and_then(Value::as_str)
        .filter(|c| !c.trim().is_empty())
        .ok_or("Paramètre `command` manquant (texte attendu)")?;
    let secs = args
        .get("timeoutSeconds")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_TIMEOUT_S)
        .clamp(1, MAX_TIMEOUT_S);
    let run = run_shell(dir, command, Duration::from_secs(secs))?;
    let (text, id) = store.compact(agent_id, command, run.exit_code, &run.text, threshold_bytes)?;
    Ok(json!({
        "exitCode": run.exit_code,
        "timedOut": run.timed_out,
        "rawBytes": run.text.len(),
        "outputId": id,
        "output": text,
    }))
}

/// `search_output` : `{id, query}` (recherche) ou `{id, from, to}` (lecture de lignes).
pub fn tool_search_output(store: &Store, args: &Value) -> Result<Value, String> {
    let id = args
        .get("id")
        .and_then(Value::as_i64)
        .ok_or("Paramètre `id` manquant (entier attendu)")?;
    if let Some(q) = args.get("query").and_then(Value::as_str) {
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .map_or(SEARCH_DEFAULT, |n| n as usize);
        let hits = store.search(id, q, limit)?;
        return Ok(json!({"id": id, "matches": hits.len(), "excerpts": format_hits(&hits)}));
    }
    let from = args.get("from").and_then(Value::as_i64).unwrap_or(1).max(1);
    let to = args
        .get("to")
        .and_then(Value::as_i64)
        .unwrap_or(from + 59)
        .min(from + 199);
    if !store.exists(id)? {
        return Err(format!("Sortie {id} inconnue ou purgée"));
    }
    let lines = store.read_lines(id, from, to)?;
    Ok(json!({"id": id, "from": from, "to": to, "excerpts": format_hits(&lines)}))
}

/// Ligne qui ouvre un bloc (fonction, type, titre) : sert de plan.
fn is_outline_line(l: &str) -> bool {
    // Méthodes d'un `impl` : au plus 4 espaces d'indentation.
    if l.len() - l.trim_start().len() > 4 {
        return false;
    }
    let t = l.trim_start();
    if t.starts_with("#[") || t.starts_with("#!") {
        return false;
    }
    const KEYS: [&str; 22] = [
        "fn ",
        "pub fn ",
        "pub(crate) fn ",
        "async fn ",
        "pub async fn ",
        "struct ",
        "pub struct ",
        "enum ",
        "pub enum ",
        "impl",
        "trait ",
        "pub trait ",
        "mod ",
        "pub mod ",
        "class ",
        "def ",
        "function ",
        "export ",
        "interface ",
        "type ",
        "pub type ",
        "# ",
    ];
    KEYS.iter().any(|k| t.starts_with(k)) || t.starts_with("## ") || t.starts_with("### ")
}

/// `read_compact` : `{path, ranges?, query?}`. Petit fichier : contenu entier ;
/// sinon plan, plus les extraits demandés (plages de lignes, mot cherché).
pub fn tool_read_compact(
    dir: &Path,
    threshold_bytes: usize,
    args: &Value,
) -> Result<Value, String> {
    let rel = args
        .get("path")
        .and_then(Value::as_str)
        .ok_or("Paramètre `path` manquant (texte attendu)")?;
    let root = dir
        .canonicalize()
        .map_err(|e| format!("Dossier de l'agent : {e}"))?;
    let file = root
        .join(rel)
        .canonicalize()
        .map_err(|e| format!("Fichier illisible : {e}"))?;
    if !file.starts_with(&root) {
        return Err("Le fichier doit être dans le dossier de l'agent".into());
    }
    let meta = std::fs::metadata(&file).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return Err("Fichier introuvable ou trop gros (8 Mo au plus)".into());
    }
    let text = std::fs::read_to_string(&file)
        .map_err(|_| "Fichier non textuel (UTF-8 attendu)".to_string())?;
    let ranges: Vec<(usize, usize)> = args
        .get("ranges")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|r| {
                    let r = r.as_array()?;
                    Some((r.first()?.as_u64()? as usize, r.get(1)?.as_u64()? as usize))
                })
                .collect()
        })
        .unwrap_or_default();
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .filter(|q| !q.is_empty());
    if text.len() <= threshold(threshold_bytes) && ranges.is_empty() && query.is_none() {
        return Ok(json!({"path": rel, "bytes": text.len(), "content": text}));
    }
    let lines: Vec<&str> = text.lines().collect();
    let outline: Vec<String> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| is_outline_line(l))
        .take(OUTLINE_MAX)
        .map(|(i, l)| format!("L{}: {}", i + 1, clip(l.trim_end(), 120)))
        .collect();
    let mut extracts = Vec::new();
    let mut budget = EXTRACT_MAX_LINES;
    for (a, b) in ranges {
        let (a, b) = (a.max(1), b.max(a).min(lines.len()));
        for n in a..=b {
            if budget == 0 || n > lines.len() {
                break;
            }
            extracts.push(format!("L{n}: {}", clip(lines[n - 1], MAX_LINE_CHARS)));
            budget -= 1;
        }
    }
    if let Some(q) = query {
        let q = q.to_lowercase();
        let mut shown = 0;
        for (i, l) in lines.iter().enumerate() {
            if shown >= 40 || budget == 0 {
                break;
            }
            if l.to_lowercase().contains(&q) {
                extracts.push(format!("L{}: {}", i + 1, clip(l, MAX_LINE_CHARS)));
                shown += 1;
                budget -= 1;
            }
        }
    }
    Ok(json!({
        "path": rel,
        "bytes": text.len(),
        "lines": lines.len(),
        "outline": outline.join("\n"),
        "extracts": extracts.join("\n"),
        "hint": "Redemande avec `ranges` ([[début, fin]]) ou `query` pour lire des passages."
    }))
}

// ---------------------------------------------------------------------------
// Hook Claude Code (`psas.exe --hook post-bash <base> <agentId> <seuil>`)

/// Contenu du fichier `--settings` ajoutant le hook `PostToolUse` sur `Bash`.
pub fn hooks_json(command: &str) -> Value {
    json!({"PostToolUse": [{
        "matcher": "Bash",
        "hooks": [{"type": "command", "command": command}]
    }]})
}

/// Commande du hook ; chemins entre guillemets, avec des `/` (bash comme cmd).
pub fn hook_command(exe: &Path, db: &Path, agent_id: i64, threshold_bytes: usize) -> String {
    let norm = |p: &Path| {
        let s = p.to_string_lossy();
        s.strip_prefix(r"\\?\").unwrap_or(&s).replace('\\', "/")
    };
    format!(
        "\"{}\" --hook post-bash \"{}\" {agent_id} {threshold_bytes}",
        norm(exe),
        norm(db)
    )
}

/// Réponse du hook `PostToolUse` pour une entrée donnée ; `None` : ne rien changer
/// (autre outil, sortie sous le seuil, forme inattendue, erreur).
pub fn post_bash_output(
    store: &mut Store,
    input: &str,
    agent_id: i64,
    threshold_bytes: usize,
) -> Option<String> {
    let v: Value = serde_json::from_str(input).ok()?;
    if v.get("tool_name")?.as_str()? != "Bash" {
        return None;
    }
    let resp = v.get("tool_response")?;
    let label = v
        .pointer("/tool_input/command")
        .and_then(Value::as_str)
        .unwrap_or("Bash");
    let updated = match resp {
        Value::Object(o) => {
            if o.get("isImage").and_then(Value::as_bool) == Some(true) {
                return None;
            }
            let out = o.get("stdout").and_then(Value::as_str).unwrap_or("");
            let err = o.get("stderr").and_then(Value::as_str).unwrap_or("");
            let mut all = out.to_string();
            if !err.trim().is_empty() {
                all.push_str("\n[stderr]\n");
                all.push_str(err);
            }
            let (text, id) = store
                .compact(agent_id, label, Some(0), &all, threshold_bytes)
                .ok()?;
            id?;
            let mut n = o.clone();
            n.insert("stdout".into(), Value::String(text));
            n.insert("stderr".into(), Value::String(String::new()));
            Value::Object(n)
        }
        Value::String(s) => {
            let (text, id) = store
                .compact(agent_id, label, Some(0), s, threshold_bytes)
                .ok()?;
            id?;
            Value::String(text)
        }
        _ => return None,
    };
    Some(
        json!({"hookSpecificOutput": {
            "hookEventName": "PostToolUse",
            "updatedToolOutput": updated
        }})
        .to_string(),
    )
}

/// Vrai si le processus est un hook (`--hook post-bash ...`) : il a alors tout
/// fait. Jamais bloquant : sur erreur, il ne change rien et sort sans bruit.
pub fn hook_main() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("--hook") {
        return false;
    }
    if args.get(1).map(String::as_str) == Some("post-bash")
        && let (Some(db), Some(agent), Some(th)) = (args.get(2), args.get(3), args.get(4))
    {
        let mut input = String::new();
        let _ = std::io::stdin()
            .take(MAX_HOOK_STDIN)
            .read_to_string(&mut input);
        if let Ok(mut store) = Store::open(Path::new(db))
            && let Some(out) = post_bash_output(
                &mut store,
                &input,
                agent.parse().unwrap_or(0),
                th.parse().unwrap_or(DEFAULT_THRESHOLD),
            )
        {
            use std::io::Write;
            let mut so = std::io::stdout();
            let _ = so.write_all(out.as_bytes());
            let _ = so.flush();
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARGO: &str = include_str!("../tests/fixtures/compact/cargo_test_verbose.txt");
    const GIT_LOG: &str = include_str!("../tests/fixtures/compact/git_log_stat.txt");
    const BIG_FILE: &str = include_str!("../tests/fixtures/compact/gros_fichier.rs.txt");

    fn run(label: &str, raw: &str, code: Option<i32>) -> (String, Store, i64) {
        let mut st = Store::open_memory().unwrap();
        let (text, id) = st.compact(1, label, code, raw, DEFAULT_THRESHOLD).unwrap();
        (text, st, id.expect("sortie gardée"))
    }

    #[test]
    fn sous_le_seuil_la_sortie_est_rendue_telle_quelle() {
        let mut st = Store::open_memory().unwrap();
        let (t, id) = st
            .compact(1, "echo", Some(0), "ok\n", DEFAULT_THRESHOLD)
            .unwrap();
        assert_eq!(t, "ok\n");
        assert!(id.is_none());
    }

    #[test]
    fn cargo_test_verbeux_garde_les_echecs() {
        let (text, st, id) = run("cargo test", CARGO, Some(101));
        println!(
            "cargo test : {} octets bruts -> {} octets renvoyés ({:.1} %)",
            CARGO.len(),
            text.len(),
            100.0 * text.len() as f64 / CARGO.len() as f64
        );
        assert!(text.len() * 3 < CARGO.len(), "au moins 3x plus petit");
        for needle in [
            "tests::rejects_empty_config",
            "tests::totals_match",
            "panicked at",
            "test result: FAILED. 121 passed; 2 failed",
            "somme inattendue",
        ] {
            assert!(text.contains(needle), "manque : {needle}\n{text}");
        }
        // La sortie complète reste cherchable.
        let hits = st.search(id, "somme inattendue", 5).unwrap();
        assert!(hits.iter().any(|h| h.text.contains("left")) || !hits.is_empty());
        let l = st.search(id, "left 820", 5).unwrap();
        assert!(l.iter().any(|h| h.text.contains("820")));
    }

    #[test]
    fn git_log_stat_est_reduit_et_cherchable() {
        let (text, st, id) = run("git log --stat", GIT_LOG, Some(0));
        println!(
            "git log --stat : {} octets bruts -> {} octets renvoyés",
            GIT_LOG.len(),
            text.len()
        );
        assert!(text.len() * 4 < GIT_LOG.len());
        let hits = st.search(id, "Paramètres barre latérale", 5).unwrap();
        assert!(!hits.is_empty());
        assert!(hits.iter().any(|h| h.text.contains("Paramètres")));
    }

    #[test]
    fn gros_fichier_plan_et_extraits() {
        let dir = std::env::temp_dir().join(format!("psas-compact-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("gros.rs"), BIG_FILE).unwrap();
        let v = tool_read_compact(&dir, DEFAULT_THRESHOLD, &json!({"path": "gros.rs"})).unwrap();
        let plan = v.to_string();
        println!(
            "gros fichier : {} octets bruts -> {} octets renvoyés (plan seul)",
            BIG_FILE.len(),
            plan.len()
        );
        assert!(plan.len() * 4 < BIG_FILE.len());
        assert!(plan.contains("pub fn variants"));
        // Extrait demandé : la fonction `concise` en entier.
        let v = tool_read_compact(
            &dir,
            DEFAULT_THRESHOLD,
            &json!({"path": "gros.rs", "query": "fn project_map"}),
        )
        .unwrap();
        assert!(v["extracts"].as_str().unwrap().contains("fn project_map"));
        // Hors du dossier : refusé.
        assert!(tool_read_compact(&dir, DEFAULT_THRESHOLD, &json!({"path": "../x"})).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_compact_execute_et_resume() {
        let dir = std::env::temp_dir();
        let mut st = Store::open_memory().unwrap();
        #[cfg(windows)]
        let cmd = "for /L %i in (1,1,600) do @echo ligne numero %i avec du texte de remplissage";
        #[cfg(not(windows))]
        let cmd = "i=1; while [ $i -le 600 ]; do echo ligne numero $i avec du texte de remplissage; i=$((i+1)); done";
        let v = tool_run_compact(
            &mut st,
            &dir,
            1,
            DEFAULT_THRESHOLD,
            &json!({"command": cmd}),
        )
        .unwrap();
        assert_eq!(v["exitCode"], 0);
        let id = v["outputId"].as_i64().expect("gardée");
        assert!(v["rawBytes"].as_u64().unwrap() > 20_000);
        assert!(v["output"].as_str().unwrap().len() < 6_000);
        let r = tool_search_output(&st, &json!({"id": id, "query": "numero 300"})).unwrap();
        assert!(r["excerpts"].as_str().unwrap().contains("numero 300"));
        let r = tool_search_output(&st, &json!({"id": id, "from": 5, "to": 6})).unwrap();
        assert!(r["excerpts"].as_str().unwrap().contains("L5:"));
    }

    #[test]
    fn delai_depasse_arrete_la_commande() {
        #[cfg(windows)]
        let cmd = "ping -n 20 127.0.0.1 > nul";
        #[cfg(not(windows))]
        let cmd = "sleep 20";
        let t = Instant::now();
        let r = run_shell(&std::env::temp_dir(), cmd, Duration::from_millis(300)).unwrap();
        assert!(r.timed_out);
        assert!(t.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn hook_post_bash_remplace_la_sortie() {
        let mut st = Store::open_memory().unwrap();
        let input = json!({
            "hook_event_name": "PostToolUse",
            "tool_name": "Bash",
            "tool_input": {"command": "cargo test"},
            "tool_response": {"stdout": CARGO, "stderr": "", "interrupted": false, "isImage": false}
        })
        .to_string();
        let out = post_bash_output(&mut st, &input, 3, DEFAULT_THRESHOLD).unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        let h = &v["hookSpecificOutput"];
        assert_eq!(h["hookEventName"], "PostToolUse");
        let stdout = h["updatedToolOutput"]["stdout"].as_str().unwrap();
        assert!(stdout.contains("test result: FAILED"));
        assert!(stdout.len() < CARGO.len() / 3);
        assert_eq!(h["updatedToolOutput"]["interrupted"], false);
        // Petite sortie ou autre outil : rien à changer.
        let small_in = json!({"tool_name": "Bash", "tool_input": {},
            "tool_response": {"stdout": "ok", "stderr": ""}})
        .to_string();
        assert!(post_bash_output(&mut st, &small_in, 3, DEFAULT_THRESHOLD).is_none());
        let other = input.replace("\"Bash\"", "\"Read\"");
        assert!(post_bash_output(&mut st, &other, 3, DEFAULT_THRESHOLD).is_none());
    }

    #[test]
    fn commande_du_hook_et_json_de_reglages() {
        let c = hook_command(
            Path::new(r"C:\a b\psas.exe"),
            Path::new(r"C:\d d\compact\outputs.db"),
            7,
            8192,
        );
        assert_eq!(
            c,
            "\"C:/a b/psas.exe\" --hook post-bash \"C:/d d/compact/outputs.db\" 7 8192"
        );
        let h = hooks_json(&c);
        assert_eq!(h["PostToolUse"][0]["matcher"], "Bash");
        assert_eq!(h["PostToolUse"][0]["hooks"][0]["type"], "command");
    }

    #[test]
    fn reglage_desactive_par_defaut() {
        let c = Connection::open_in_memory().unwrap();
        crate::settings::init(&c).unwrap();
        assert!(!enabled(&c));
        assert_eq!(configured_threshold(&c), DEFAULT_THRESHOLD);
        crate::settings::update(&c, &json!({"compact": {"enabled": true}})).unwrap();
        assert!(enabled(&c));
    }
}
