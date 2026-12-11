use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "event", content = "data", rename_all = "camelCase")]
pub enum TerminalEvent {
    Output(String),
    Exit(Option<u32>),
}

type Callback = Arc<dyn Fn(TerminalEvent) + Send + Sync>;

struct Session {
    writer: Box<dyn Write + Send>,
    master: Box<dyn MasterPty + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
}

#[derive(Default)]
pub struct Terminals {
    sessions: Arc<Mutex<HashMap<u32, Session>>>,
    next: AtomicU32,
}

fn lock<T>(m: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, String> {
    m.lock().map_err(|e| e.to_string())
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows: rows.max(1),
        cols: cols.max(1),
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// Convertit les octets en texte UTF-8 ; une séquence coupée en fin de
/// tampon est conservée dans `pending` pour le prochain bloc.
fn decode_chunk(pending: &mut Vec<u8>, new: &[u8]) -> String {
    pending.extend_from_slice(new);
    let mut out = String::new();
    loop {
        match std::str::from_utf8(pending) {
            Ok(s) => {
                out.push_str(s);
                pending.clear();
                return out;
            }
            Err(e) => {
                let valid = e.valid_up_to();
                out.push_str(&String::from_utf8_lossy(&pending[..valid]));
                match e.error_len() {
                    Some(n) => {
                        out.push('\u{FFFD}');
                        pending.drain(..valid + n);
                    }
                    None => {
                        pending.drain(..valid);
                        return out;
                    }
                }
            }
        }
    }
}

/// Sous Windows, les scripts .cmd/.bat doivent passer par l'interpréteur.
fn build_command(program: &Path, cwd: &Path, args: &[String]) -> CommandBuilder {
    let is_script = cfg!(windows)
        && program
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    let mut cmd = if is_script {
        let mut c = CommandBuilder::new(default_shell());
        c.arg("/c");
        c.arg(program);
        c
    } else {
        CommandBuilder::new(program)
    };
    cmd.args(args);
    cmd.cwd(cwd);
    cmd
}

fn default_shell() -> PathBuf {
    if cfg!(windows) {
        std::env::var_os("COMSPEC")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("cmd.exe"))
    } else {
        std::env::var_os("SHELL")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/bin/sh"))
    }
}

impl Terminals {
    /// Lance `program` (ou le shell par défaut) dans `cwd`. Les événements
    /// sont transmis via `on_event`. Retourne l'id de session.
    pub fn spawn(
        &self,
        cwd: &Path,
        program: Option<&Path>,
        args: &[String],
        cols: u16,
        rows: u16,
        on_event: Callback,
    ) -> Result<u32, String> {
        let pair = native_pty_system()
            .openpty(size(cols, rows))
            .map_err(|e| format!("Terminal : {e}"))?;
        let shell = default_shell();
        let cmd = build_command(program.unwrap_or(&shell), cwd, args);
        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("Impossible de lancer la commande : {e}"))?;
        drop(pair.slave);
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| format!("Terminal : {e}"))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| format!("Terminal : {e}"))?;
        let killer = child.clone_killer();
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        lock(&self.sessions)?.insert(
            id,
            Session {
                writer,
                master: pair.master,
                killer,
            },
        );

        let (done_tx, done_rx) = mpsc::channel::<()>();
        let cb = on_event.clone();
        thread::spawn(move || {
            let mut buf = [0u8; 8192];
            let mut pending = Vec::new();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let text = decode_chunk(&mut pending, &buf[..n]);
                        if !text.is_empty() {
                            cb(TerminalEvent::Output(text));
                        }
                    }
                }
            }
            let _ = done_tx.send(());
        });

        let sessions = self.sessions.clone();
        thread::spawn(move || {
            let code = child.wait().ok().map(|s| s.exit_code());
            // Fermer le PTY débloque le lecteur (nécessaire sous ConPTY).
            if let Ok(mut m) = sessions.lock() {
                m.remove(&id);
            }
            let _ = done_rx.recv_timeout(Duration::from_secs(2));
            on_event(TerminalEvent::Exit(code));
        });
        Ok(id)
    }

    pub fn write(&self, id: u32, data: &str) -> Result<(), String> {
        let mut m = lock(&self.sessions)?;
        let s = m.get_mut(&id).ok_or("Session de terminal inconnue")?;
        s.writer
            .write_all(data.as_bytes())
            .and_then(|_| s.writer.flush())
            .map_err(|e| e.to_string())
    }

    pub fn resize(&self, id: u32, cols: u16, rows: u16) -> Result<(), String> {
        let m = lock(&self.sessions)?;
        let s = m.get(&id).ok_or("Session de terminal inconnue")?;
        s.master.resize(size(cols, rows)).map_err(|e| e.to_string())
    }

    pub fn kill(&self, id: u32) -> Result<(), String> {
        if let Some(s) = lock(&self.sessions)?.get_mut(&id) {
            let _ = s.killer.kill();
        }
        Ok(())
    }

    pub fn kill_all(&self) {
        if let Ok(mut m) = self.sessions.lock() {
            for s in m.values_mut() {
                let _ = s.killer.kill();
            }
        }
    }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn spawn_terminal(
    terminals: tauri::State<Terminals>,
    db: tauri::State<crate::projects::Db>,
    project_id: i64,
    cli_id: Option<String>,
    agent_id: Option<i64>,
    cols: u16,
    rows: u16,
    on_output: tauri::ipc::Channel<TerminalEvent>,
) -> Result<u32, String> {
    let (cwd, cli_id) = {
        let conn = lock(&db.inner().0)?;
        match agent_id {
            Some(aid) => {
                let agent = crate::agents::get(&conn, aid)?;
                (PathBuf::from(agent.worktree_path), cli_id.or(agent.cli_id))
            }
            None => {
                let project = crate::projects::list(&conn)?
                    .into_iter()
                    .find(|p| p.id == project_id)
                    .ok_or("Projet introuvable")?;
                (PathBuf::from(project.path), cli_id)
            }
        }
    };
    let program = match cli_id {
        Some(id) => {
            Some(crate::clis::cli_path(&id).ok_or_else(|| format!("CLI introuvable : {id}"))?)
        }
        None => None,
    };
    terminals.spawn(
        &cwd,
        program.as_deref(),
        &[],
        cols,
        rows,
        Arc::new(move |ev| {
            let _ = on_output.send(ev);
        }),
    )
}

#[tauri::command]
pub fn write_terminal(
    terminals: tauri::State<Terminals>,
    id: u32,
    data: String,
) -> Result<(), String> {
    terminals.write(id, &data)
}

#[tauri::command]
pub fn resize_terminal(
    terminals: tauri::State<Terminals>,
    id: u32,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    terminals.resize(id, cols, rows)
}

#[tauri::command]
pub fn kill_terminal(terminals: tauri::State<Terminals>, id: u32) -> Result<(), String> {
    terminals.kill(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_garde_sequence_coupee() {
        let mut p = Vec::new();
        let bytes = "é".as_bytes();
        assert_eq!(decode_chunk(&mut p, &bytes[..1]), "");
        assert_eq!(decode_chunk(&mut p, &bytes[1..]), "é");
        assert!(p.is_empty());
    }

    #[test]
    fn lance_commande_courte() {
        let t = Terminals::default();
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let cb: Callback = Arc::new(move |ev| {
            let _ = tx.lock().unwrap().send(ev);
        });
        let cwd = std::env::temp_dir();
        let (prog, args): (&str, Vec<String>) = if cfg!(windows) {
            ("cmd", vec!["/c".into(), "echo hello".into()])
        } else {
            ("sh", vec!["-c".into(), "echo hello".into()])
        };
        let id = t
            .spawn(&cwd, Some(Path::new(prog)), &args, 80, 24, cb)
            .unwrap();
        let mut out = String::new();
        let mut exit = None;
        while let Ok(ev) = rx.recv_timeout(Duration::from_secs(15)) {
            match ev {
                TerminalEvent::Output(s) => {
                    // ConPTY interroge la position du curseur ; xterm répond en vrai.
                    if s.contains("\x1b[6n") {
                        let _ = t.write(id, "\x1b[1;1R");
                    }
                    out.push_str(&s);
                }
                TerminalEvent::Exit(c) => {
                    exit = Some(c);
                    break;
                }
            }
        }
        assert!(out.contains("hello"), "sortie : {out:?}");
        assert_eq!(exit, Some(Some(0)));
    }
}
