//! Commentaires sur le diff et revue croisée (M7.1). L'utilisateur commente des
//! lignes du diff d'un agent ; « Envoyer à l'agent » écrit les retours dans son
//! terminal. Un agent relecteur (autre CLI de préférence) dépose les siens par
//! l'outil MCP `submit_review`. Tout est stocké dans `diff_comments`.

use crate::agents::{self, Agent};
use crate::git;
use crate::profiles::Role;
use crate::projects::Db;
use crate::terminal::{Status, Terminals};
use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::json;
use std::path::Path;
use tauri::{Emitter, Manager};

pub const STATUS_OPEN: &str = "open";
const MAX_TEXT: usize = 2_000;
const MAX_FILES_IN_BRIEF: usize = 50;
/// Gravités acceptées par `submit_review`.
pub const SEVERITIES: [&str; 3] = ["blocking", "important", "minor"];

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiffComment {
    pub id: i64,
    pub agent_id: i64,
    pub file: String,
    pub line: i64,
    /// Dernière ligne d'une sélection (égale à `line` pour une seule ligne).
    pub end_line: i64,
    pub text: String,
    /// `open` ou `sent`.
    pub status: String,
    /// CLI du relecteur (vide pour un commentaire de l'utilisateur).
    pub source: String,
    /// `blocking|important|minor` pour une remarque de relecteur, sinon vide.
    pub severity: String,
    pub created_at: i64,
}

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

/// À appeler après `agents::init` (clé étrangère vers `agents`).
pub fn init(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS diff_comments (
            id INTEGER PRIMARY KEY,
            agent_id INTEGER NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
            file TEXT NOT NULL,
            line INTEGER NOT NULL,
            end_line INTEGER NOT NULL,
            text TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'open',
            source TEXT NOT NULL DEFAULT '',
            severity TEXT NOT NULL DEFAULT '',
            created_at INTEGER NOT NULL
        )",
        [],
    )
    .map(|_| ())
    .map_err(db_err)
}

const COLS: &str = "id, agent_id, file, line, end_line, text, status, source, severity, created_at";

fn row(r: &rusqlite::Row) -> rusqlite::Result<DiffComment> {
    Ok(DiffComment {
        id: r.get(0)?,
        agent_id: r.get(1)?,
        file: r.get(2)?,
        line: r.get(3)?,
        end_line: r.get(4)?,
        text: r.get(5)?,
        status: r.get(6)?,
        source: r.get(7)?,
        severity: r.get(8)?,
        created_at: r.get(9)?,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn add(
    conn: &Connection,
    agent_id: i64,
    file: &str,
    line: i64,
    end_line: i64,
    text: &str,
    source: &str,
    severity: &str,
) -> Result<DiffComment, String> {
    let text = text.trim();
    let file = file.trim();
    if text.is_empty() {
        return Err("Le commentaire est vide".into());
    }
    if text.chars().count() > MAX_TEXT {
        return Err(format!("Commentaire trop long (max {MAX_TEXT} caractères)"));
    }
    if file.is_empty() {
        return Err("Fichier manquant".into());
    }
    if line < 1 || end_line < line {
        return Err("Numéro de ligne invalide".into());
    }
    let now = crate::usage::ingest::now_ms();
    conn.execute(
        "INSERT INTO diff_comments (agent_id, file, line, end_line, text, status, source, severity, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 'open', ?6, ?7, ?8)",
        params![agent_id, file, line, end_line, text, source, severity, now],
    )
    .map_err(db_err)?;
    Ok(DiffComment {
        id: conn.last_insert_rowid(),
        agent_id,
        file: file.to_string(),
        line,
        end_line,
        text: text.to_string(),
        status: STATUS_OPEN.into(),
        source: source.to_string(),
        severity: severity.to_string(),
        created_at: now,
    })
}

pub fn list(conn: &Connection, agent_id: i64) -> Result<Vec<DiffComment>, String> {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {COLS} FROM diff_comments WHERE agent_id = ?1 ORDER BY file, line, id"
        ))
        .map_err(db_err)?;
    let rows = stmt.query_map(params![agent_id], row).map_err(db_err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(db_err)
}

pub fn delete(conn: &Connection, id: i64) -> Result<(), String> {
    conn.execute("DELETE FROM diff_comments WHERE id = ?1", params![id])
        .map(|_| ())
        .map_err(db_err)
}

pub fn mark_sent(conn: &Connection, ids: &[i64]) -> Result<(), String> {
    for id in ids {
        conn.execute(
            "UPDATE diff_comments SET status = 'sent' WHERE id = ?1",
            params![id],
        )
        .map_err(db_err)?;
    }
    Ok(())
}

/// Message compact : une ligne par commentaire.
pub fn compose_message(list: &[DiffComment]) -> String {
    let mut out = String::from("Retours de revue :");
    for c in list {
        let place = if c.end_line > c.line {
            format!("{}:{}-{}", c.file, c.line, c.end_line)
        } else {
            format!("{}:{}", c.file, c.line)
        };
        let text = c.text.split_whitespace().collect::<Vec<_>>().join(" ");
        let sev = if c.severity.is_empty() {
            String::new()
        } else {
            format!("[{}] ", c.severity)
        };
        out.push_str(&format!("\n{place} — {sev}{text}"));
    }
    out
}

/// Vrai si le programme du terminal a activé le « bracketed paste » (dernier
/// `?2004h` plus récent que le dernier `?2004l`).
pub(crate) fn bracketed_paste_on(buf: &str) -> bool {
    match (buf.rfind("\x1b[?2004h"), buf.rfind("\x1b[?2004l")) {
        (Some(h), Some(l)) => h > l,
        (Some(_), None) => true,
        _ => false,
    }
}

/// Octets écrits dans le terminal : un collage balisé (les retours à la ligne
/// ne valident pas la saisie), Entrée étant écrite à part ; sans « bracketed paste » (un
/// shell), une ligne par commande.
pub(crate) fn terminal_payload(msg: &str, bracketed: bool) -> String {
    if bracketed {
        format!("\x1b[200~{msg}\x1b[201~")
    } else {
        msg.replace('\n', "\r")
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendOutcome {
    /// `terminal` (écrit dans la session en cours), `relaunched` (agent relancé
    /// avec le message) ou `needsRelaunch` (rien d'envoyé, à confirmer).
    pub mode: &'static str,
    pub count: usize,
}

fn lock(db: &Db) -> Result<std::sync::MutexGuard<'_, Connection>, String> {
    db.0.lock().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn list_diff_comments(
    app: tauri::AppHandle,
    agent_id: i64,
) -> Result<Vec<DiffComment>, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = lock(&db)?;
        list(&conn, agent_id)
    })
    .await
}

#[tauri::command]
pub async fn add_diff_comment(
    app: tauri::AppHandle,
    agent_id: i64,
    file: String,
    line: i64,
    end_line: Option<i64>,
    text: String,
) -> Result<DiffComment, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let c = {
            let conn = lock(&db)?;
            agents::get(&conn, agent_id)?;
            add(
                &conn,
                agent_id,
                &file,
                line,
                end_line.unwrap_or(line),
                &text,
                "",
                "",
            )?
        };
        let _ = app.emit("diff-comments-changed", agent_id);
        Ok(c)
    })
    .await
}

#[tauri::command]
pub async fn delete_diff_comment(
    app: tauri::AppHandle,
    id: i64,
    agent_id: i64,
) -> Result<(), String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        delete(&*lock(&db)?, id)?;
        let _ = app.emit("diff-comments-changed", agent_id);
        Ok(())
    })
    .await
}

/// Envoie les commentaires ouverts à l'agent : dans son terminal s'il tourne ;
/// sinon, avec `relaunch`, il est relancé avec le message comme tâche.
#[tauri::command]
pub async fn send_diff_comments(
    app: tauri::AppHandle,
    agent_id: i64,
    relaunch: bool,
) -> Result<SendOutcome, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let (agent, open) = {
            let conn = lock(&db)?;
            let agent = agents::get(&conn, agent_id)?;
            let open: Vec<DiffComment> = list(&conn, agent_id)?
                .into_iter()
                .filter(|c| c.status == STATUS_OPEN)
                .collect();
            (agent, open)
        };
        if open.is_empty() {
            return Err("Aucun commentaire à envoyer".into());
        }
        let msg = compose_message(&open);
        let terminals = app.state::<Terminals>();
        let running = terminals
            .session_for_agent(agent_id)
            .filter(|s| s.status == Status::Running);
        let mode = match running {
            Some(s) => {
                let on = terminals
                    .buffer(s.session_id)
                    .is_some_and(|b| bracketed_paste_on(&b));
                terminals.submit_line(s.session_id, &terminal_payload(&msg, on))?;
                "terminal"
            }
            None if relaunch => {
                crate::terminal::launch(
                    &app,
                    agent.project_id,
                    agent.cli_id.clone(),
                    Some(agent.id),
                    120,
                    32,
                    Some(&msg),
                )?;
                "relaunched"
            }
            None => {
                return Ok(SendOutcome {
                    mode: "needsRelaunch",
                    count: open.len(),
                });
            }
        };
        let ids: Vec<i64> = open.iter().map(|c| c.id).collect();
        {
            let conn = lock(&db)?;
            mark_sent(&conn, &ids)?;
            let meta = json!({"name": agent.name, "count": open.len(), "direction": "sent"});
            let _ = crate::chat::add(
                &conn,
                agent.project_id,
                crate::chat::ROLE_EVENT,
                &msg,
                Some(agent.id),
                crate::chat::KIND_REVIEW,
                Some(&meta),
            );
        }
        let _ = app.emit("diff-comments-changed", agent_id);
        let _ = app.emit("chat-changed", agent.project_id);
        Ok(SendOutcome {
            mode,
            count: open.len(),
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Revue croisée

/// CLI du relecteur : la première disponible autre que celle de l'auteur,
/// sinon celle de l'auteur.
pub fn pick_review_cli(author: Option<&str>, available: &[String]) -> Option<String> {
    available
        .iter()
        .find(|c| Some(c.as_str()) != author)
        .or_else(|| available.iter().find(|c| Some(c.as_str()) == author))
        .cloned()
}

/// Brief fermé du relecteur : diff stat, fichiers, consigne.
pub fn review_brief(author: &Agent, stats: &git::DiffStats, files: &[git::FileDiff]) -> String {
    let mut out = format!(
        "Relecture de l'agent « {} » (id {}, branche {}, base {}). Ton worktree contient son travail à cet instant, y compris les changements non commités.\n\
Diff : {} fichier(s), +{} −{}.\nFichiers :\n",
        author.name,
        author.id,
        author.branch,
        author.base_branch,
        stats.files_changed,
        stats.insertions,
        stats.deletions
    );
    for f in files.iter().take(MAX_FILES_IN_BRIEF) {
        let letter = match f.status {
            git::FileStatus::Added => 'A',
            git::FileStatus::Modified => 'M',
            git::FileStatus::Deleted => 'D',
            git::FileStatus::Renamed => 'R',
        };
        out.push_str(&format!(
            "- {letter} {} (+{} −{})\n",
            f.path, f.insertions, f.deletions
        ));
    }
    if files.len() > MAX_FILES_IN_BRIEF {
        out.push_str(&format!(
            "- … et {} autres fichiers\n",
            files.len() - MAX_FILES_IN_BRIEF
        ));
    }
    out.push_str(&format!(
        "Consigne : lis le diff avec `git diff {}...HEAD`, puis seulement les fichiers utiles. Ne modifie aucun fichier et ne commite pas. \
Rends tes remarques avec l'outil MCP psas submit_review (agentId {}, comments : liste de {{file, line, text, severity}} ; line = numéro de ligne dans la nouvelle version du fichier ; severity = blocking, important ou minor), en un seul appel, puis termine par un verdict d'une ligne.",
        author.base_branch, author.id
    ));
    out
}

fn author_running(app: &tauri::AppHandle, author_id: i64) -> bool {
    app.state::<Terminals>()
        .list()
        .iter()
        .any(|s| s.agent_id == Some(author_id) && matches!(s.status, Status::Running))
}

/// Code de sortie et arrêt volontaire de la dernière session terminée de l'agent.
fn last_exit(app: &tauri::AppHandle, author_id: i64) -> Option<(Option<u32>, bool)> {
    app.state::<Terminals>()
        .list()
        .iter()
        .filter(|s| s.agent_id == Some(author_id) && matches!(s.status, Status::Exited))
        .max_by_key(|s| s.ended_at.unwrap_or(0))
        .map(|s| (s.exit_code, s.stopped))
}

/// Une session de l'auteur vient de se terminer : lance ou annule ses relecteurs
/// en attente (hors du thread appelant, git est lent).
pub fn on_author_ended(app: &tauri::AppHandle, author_id: i64, code: Option<u32>, stopped: bool) {
    let app = app.clone();
    std::thread::spawn(move || resolve_waiting(&app, author_id, code, stopped));
}

fn resolve_waiting(app: &tauri::AppHandle, author_id: i64, code: Option<u32>, stopped: bool) {
    // Une autre session de l'auteur tourne encore : on attend la dernière.
    if author_running(app, author_id) {
        return;
    }
    let db = app.state::<Db>();
    let found = match lock(&db) {
        Ok(c) => agents::waiting_reviewers(&c, author_id)
            .and_then(|w| agents::get(&c, author_id).map(|a| (w, a))),
        Err(_) => return,
    };
    let Ok((waiting, author)) = found else { return };
    let Ok(data_dir) = app.path().app_data_dir() else {
        return;
    };
    let root = data_dir.join("worktrees");
    for reviewer in waiting {
        let outcome = match agents::review_action(code, stopped) {
            agents::ReviewAction::Launch => launch_waiting(app, &root, &reviewer, &author),
            agents::ReviewAction::Cancel => {
                Err((if stopped { "stopped" } else { "failed" }, String::new()))
            }
        };
        if let Err((reason, detail)) = outcome {
            cancel_review(app, &reviewer, &author, reason, &detail, code);
        }
        let _ = app.emit("sessions-changed", ());
    }
}

/// Crée le worktree du relecteur sur l'état actuel de l'auteur et lance sa CLI.
/// `Err` = (raison courte, détail).
fn launch_waiting(
    app: &tauri::AppHandle,
    root: &Path,
    reviewer: &Agent,
    author: &Agent,
) -> Result<(), (&'static str, String)> {
    let err = |e: String| ("error", e);
    let wt = Path::new(&author.worktree_path);
    let files = git::diff_files(wt, &author.base_branch).map_err(err)?;
    if files.is_empty() {
        return Err(("noChanges", String::new()));
    }
    let stats = git::diff_stats(wt, &author.base_branch).map_err(err)?;
    let snapshot = git::snapshot_commit(wt).map_err(err)?;
    let db = app.state::<Db>();
    let reviewer = agents::activate_waiting(&db.0, root, reviewer.id, &snapshot).map_err(err)?;
    let mut brief = review_brief(author, &stats, &files);
    if let Ok(conn) = lock(&db) {
        brief.push_str(&crate::spec::review_addendum(&conn, author.project_id));
    }
    app.state::<Terminals>().mark_auto(reviewer.id);
    if let Err(e) = crate::terminal::launch(
        app,
        reviewer.project_id,
        reviewer.cli_id.clone(),
        Some(reviewer.id),
        120,
        32,
        Some(&brief),
    ) {
        let _ = agents::remove(&db.0, reviewer.id, true);
        return Err(("error", e));
    }
    Ok(())
}

/// Annule un relecteur en attente : on garde la ligne (statut « annulé », sans
/// worktree ni branche : il n'y a rien à nettoyer et la carte explique ce qui
/// s'est passé) et un événement du chat l'indique.
fn cancel_review(
    app: &tauri::AppHandle,
    reviewer: &Agent,
    author: &Agent,
    reason: &str,
    detail: &str,
    code: Option<u32>,
) {
    let db = app.state::<Db>();
    let Ok(conn) = lock(&db) else { return };
    // Sans effet si le relecteur a été supprimé entre-temps.
    let _ = agents::cancel_waiting(&conn, reviewer.id);
    let meta = serde_json::json!({
        "direction": "cancelled",
        "name": reviewer.name,
        "author": author.name,
        "reason": reason,
        "detail": detail,
        "code": code,
    });
    let _ = crate::chat::add(
        &conn,
        reviewer.project_id,
        crate::chat::ROLE_EVENT,
        &reviewer.name,
        Some(reviewer.id),
        crate::chat::KIND_REVIEW,
        Some(&meta),
    );
    let _ = app.emit("chat-changed", reviewer.project_id);
}

/// Crée un agent relecteur pour `agent_id` et démarre son terminal.
#[tauri::command]
pub async fn start_review(
    app: tauri::AppHandle,
    agent_id: i64,
    cli_id: Option<String>,
) -> Result<Agent, String> {
    let root = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("worktrees");
    crate::blocking(move || {
        let db = app.state::<Db>();
        let (author, profile, settings) = {
            let conn = lock(&db)?;
            let author = agents::get(&conn, agent_id)?;
            if author.review_of.is_some() {
                return Err("Un relecteur ne peut pas être relu".into());
            }
            let all = crate::profiles::list(&conn)?;
            let profile = all
                .iter()
                .filter(|p| p.role == Role::Reviewer)
                .max_by_key(|p| p.builtin)
                .cloned()
                .ok_or("Aucun profil relecteur : crée-en un dans les paramètres")?;
            (author, profile, crate::settings::load(&conn)?)
        };
        let available: Vec<String> = crate::clis::known_ids()
            .into_iter()
            .filter(|id| {
                settings.clis.get(*id).is_none_or(|s| s.enabled)
                    && crate::clis::cli_path(id, &settings.clis).is_some()
                    && !crate::clis::is_disconnected(id)
            })
            .map(str::to_string)
            .collect();
        let cli = match cli_id {
            Some(c) => c,
            None => pick_review_cli(author.cli_id.as_deref(), &available)
                .ok_or("Aucune CLI disponible pour la relecture")?,
        };
        if crate::clis::cli_path(&cli, &settings.clis).is_none() {
            return Err(format!("CLI introuvable : {cli}"));
        }
        let name = if crate::alerts::is_english(settings.language) {
            format!("Review: {}", author.name)
        } else {
            format!("Relecture : {}", author.name)
        };
        // L'auteur travaille encore : le relecteur attend sa fin (ni worktree ni
        // terminal), le diff sera lu à ce moment-là.
        if author_running(&app, author.id) {
            let mut waiting = agents::create_waiting_review(
                &db.0,
                author.project_id,
                &name,
                Some(&cli),
                Some(profile.id),
                &author,
            )?;
            if crate::routing::is_auto(profile.model.as_deref()) {
                agents::set_tier(&*lock(&db)?, &mut waiting, crate::routing::Tier::Standard)?;
            }
            let _ = app.emit("sessions-changed", ());
            // L'auteur a pu finir entre le test et la création de la ligne.
            if !author_running(&app, author.id)
                && let Some((code, stopped)) = last_exit(&app, author.id)
            {
                resolve_waiting(&app, author.id, code, stopped);
            }
            return Ok(waiting);
        }
        let wt = Path::new(&author.worktree_path);
        let files = git::diff_files(wt, &author.base_branch)?;
        if files.is_empty() {
            return Err("Cet agent n'a aucun changement à relire".into());
        }
        let stats = git::diff_stats(wt, &author.base_branch)?;
        let snapshot = git::snapshot_commit(wt)?;
        let mut reviewer = agents::create_from(
            &db.0,
            &root,
            author.project_id,
            &name,
            Some(&cli),
            Some(profile.id),
            Some(&snapshot),
            Some(&author.base_branch),
        )?;
        {
            let conn = lock(&db)?;
            agents::set_review_of(&conn, &mut reviewer, author.id)?;
            if crate::routing::is_auto(profile.model.as_deref()) {
                agents::set_tier(&conn, &mut reviewer, crate::routing::Tier::Standard)?;
            }
        }
        let brief = review_brief(&author, &stats, &files);
        app.state::<Terminals>().mark_auto(reviewer.id);
        if let Err(e) = crate::terminal::launch(
            &app,
            reviewer.project_id,
            Some(cli),
            Some(reviewer.id),
            120,
            32,
            Some(&brief),
        ) {
            let _ = agents::remove(&db.0, reviewer.id, true);
            return Err(format!("Démarrage du relecteur impossible : {e}"));
        }
        let _ = app.emit("sessions-changed", ());
        Ok(reviewer)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::projects::init(&c).unwrap();
        agents::init(&c).unwrap();
        init(&c).unwrap();
        init(&c).unwrap();
        c.execute(
            "INSERT INTO projects (id, name, path, added_at) VALUES (1, 'p', 'x', 0)",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO agents (id, project_id, name, cli_id, branch, base_branch, worktree_path, created_at)
             VALUES (7, 1, 'dev', 'claude', 'b', 'main', 'w', 0)",
            [],
        )
        .unwrap();
        c
    }

    #[test]
    fn ajoute_liste_envoie_et_supprime() {
        let c = conn();
        let a = add(&c, 7, "src/a.rs", 12, 12, "  Renomme  ça\nvite ", "", "").unwrap();
        add(&c, 7, "a.txt", 3, 5, "plage", "codex", "important").unwrap();
        assert!(add(&c, 7, "a.txt", 0, 0, "x", "", "").is_err());
        assert!(add(&c, 7, "a.txt", 5, 3, "x", "", "").is_err());
        assert!(add(&c, 7, "a.txt", 1, 1, "   ", "", "").is_err());
        let l = list(&c, 7).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].file, "a.txt");
        assert_eq!(
            (l[0].source.as_str(), l[0].severity.as_str()),
            ("codex", "important")
        );
        assert_eq!(
            compose_message(&l),
            "Retours de revue :\na.txt:3-5 — [important] plage\nsrc/a.rs:12 — Renomme ça vite"
        );
        mark_sent(&c, &[a.id]).unwrap();
        let open: Vec<_> = list(&c, 7)
            .unwrap()
            .into_iter()
            .filter(|c| c.status == STATUS_OPEN)
            .collect();
        assert_eq!(open.len(), 1);
        delete(&c, a.id).unwrap();
        assert_eq!(list(&c, 7).unwrap().len(), 1);
        // La suppression de l'agent emporte ses commentaires (clé étrangère).
        c.execute("DELETE FROM agents WHERE id = 7", []).unwrap();
        assert!(list(&c, 7).unwrap().is_empty());
    }

    #[test]
    fn charge_utile_du_terminal() {
        assert_eq!(terminal_payload("a\nb", true), "\x1b[200~a\nb\x1b[201~");
        assert_eq!(terminal_payload("a\nb", false), "a\rb");
        assert!(bracketed_paste_on("x\x1b[?2004h"));
        assert!(!bracketed_paste_on("x\x1b[?2004h y\x1b[?2004l"));
        assert!(bracketed_paste_on("\x1b[?2004l \x1b[?2004h"));
        assert!(!bracketed_paste_on("cmd"));
    }

    #[test]
    fn cli_du_relecteur_differente_de_l_auteur() {
        let all = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            pick_review_cli(Some("claude"), &all(&["claude", "codex", "grok"])),
            Some("codex".into())
        );
        assert_eq!(
            pick_review_cli(Some("codex"), &all(&["claude", "codex"])),
            Some("claude".into())
        );
        assert_eq!(
            pick_review_cli(Some("claude"), &all(&["claude"])),
            Some("claude".into())
        );
        assert_eq!(pick_review_cli(Some("claude"), &[]), None);
    }

    #[test]
    fn brief_ferme_du_relecteur() {
        let author = Agent {
            id: 7,
            project_id: 1,
            name: "dev".into(),
            cli_id: Some("claude".into()),
            branch: "psas/dev-1".into(),
            base_branch: "main".into(),
            worktree_path: "w".into(),
            created_at: 0,
            profile_id: None,
            parent_agent_id: None,
            tier: None,
            review_of: None,
            review_state: None,
            session_state: None,
            resume_native: true,
            start_commit: None,
            session_exit: None,
        };
        let stats = git::DiffStats {
            files_changed: 1,
            insertions: 3,
            deletions: 1,
        };
        let files = vec![git::FileDiff {
            path: "src/a.rs".into(),
            status: git::FileStatus::Modified,
            insertions: 3,
            deletions: 1,
            patch: String::new(),
            truncated: false,
        }];
        let b = review_brief(&author, &stats, &files);
        assert!(b.contains("1 fichier(s), +3 −1"));
        assert!(b.contains("- M src/a.rs (+3 −1)"));
        assert!(b.contains("git diff main...HEAD"));
        assert!(b.contains("submit_review (agentId 7"));
    }
}
