use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;
use tauri::{Emitter, Manager};

const BUFFER_CAP: usize = 256 * 1024;

type OnOutput = Arc<dyn Fn(&str) + Send + Sync>;
pub type OnChange = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Running,
    Exited,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub session_id: u32,
    pub project_id: i64,
    pub agent_id: Option<i64>,
    pub cli_id: Option<String>,
    pub status: Status,
    pub exit_code: Option<u32>,
    pub started_at: u64,
    pub ended_at: Option<u64>,
    /// Arrêtée volontairement (outil `stop_agent` ou bouton de l'utilisateur).
    pub stopped: bool,
    /// Raison de l'arrêt volontaire (`budget`), sinon `None`.
    pub stop_reason: Option<String>,
    /// L'écran de confiance de la CLI attend la décision de l'utilisateur.
    pub trust_pending: bool,
}

/// Terminal du projet qui n'est pas un agent (shell, serveur de dev, script).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTerminal {
    pub session_id: u32,
    /// `shell` (sans CLI) ou `cli` (CLI lancée à la racine du projet).
    pub kind: String,
    pub cli_id: Option<String>,
    pub status: Status,
    pub exit_code: Option<u32>,
    /// En millisecondes.
    pub started_at: u64,
    pub ended_at: Option<u64>,
    /// Premier port local vu dans la sortie (`localhost:5173`).
    pub port: Option<u16>,
    /// Dernière ligne de sortie, sans codes ANSI (le tampon est déjà masqué).
    pub last_line: String,
}

/// Dernière ligne non vide d'une sortie de terminal, tronquée.
pub fn last_line(buffer: &str) -> String {
    let tail: String = {
        let start = buffer.len().saturating_sub(4096);
        let start = (start..=buffer.len())
            .find(|i| buffer.is_char_boundary(*i))
            .unwrap_or(buffer.len());
        buffer[start..].to_string()
    };
    // Une ligne à la fois : `strip_ansi` retire aussi les sauts de ligne, et ConPTY
    // remplace parfois un saut de ligne par un déplacement du curseur (CSI autre que `m`).
    let mut text = String::with_capacity(tail.len());
    let mut it = tail.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\u{1b}' || it.peek() != Some(&'[') {
            text.push(c);
            continue;
        }
        it.next();
        for n in it.by_ref() {
            if ('\u{40}'..='\u{7e}').contains(&n) {
                if n != 'm' {
                    text.push('\n');
                }
                break;
            }
        }
    }
    let lines: Vec<String> = text
        .split(['\r', '\n'])
        .map(|l| crate::mission::strip_ansi(l).trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    // L'invite en cours de saisie (`C:\dépôt>`, `$`) n'apprend rien : la ligne d'avant est plus utile.
    let is_prompt = |l: &str| l.ends_with(['>', '$', '#', '%']);
    let line = match lines.as_slice() {
        [.., prev, last] if is_prompt(last) => prev.as_str(),
        [.., last] => last.as_str(),
        [] => "",
    };
    line.chars().take(160).collect()
}

/// Notification d'un événement de l'écran de confiance (appelée hors verrou).
pub type OnTrust = Arc<dyn Fn(crate::trust::Event) + Send + Sync>;

/// Surveillance de l'écran de confiance d'une session.
struct TrustSlot {
    watch: crate::trust::Watch,
    notify: OnTrust,
    sessions: Arc<Mutex<HashMap<u32, Session>>>,
    id: u32,
}

struct Session {
    info: SessionInfo,
    writer: Option<Box<dyn Write + Send>>,
    master: Option<Box<dyn MasterPty + Send>>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    buffer: String,
    subscriber: Option<OnOutput>,
    silence: crate::alerts::Silence,
    urls: crate::preview::UrlScanner,
    /// Masque les valeurs de secrets de la sortie (M10.1).
    masker: crate::secrets::Masker,
    /// Écran de confiance : surveillance du début de sortie, saisies retenues.
    trust: Option<TrustSlot>,
}

impl Session {
    fn push(&mut self, text: &str) {
        let masked = self.masker.feed(text);
        if !masked.is_empty() {
            self.emit(&masked);
        }
    }

    /// Fin de session : rend le texte retenu par le masqueur (masqué au besoin).
    fn flush_masker(&mut self) {
        let tail = self.masker.flush();
        if !tail.is_empty() {
            self.emit(&tail);
        }
    }

    fn emit(&mut self, text: &str) {
        self.silence.output(crate::usage::ingest::now_ms());
        self.urls.feed(text);
        self.buffer.push_str(text);
        if self.buffer.len() > BUFFER_CAP {
            let mut cut = self.buffer.len() - BUFFER_CAP;
            while !self.buffer.is_char_boundary(cut) {
                cut += 1;
            }
            self.buffer.drain(..cut);
        }
        if let Some(sub) = &self.subscriber {
            sub(text);
        }
        if let Some(slot) = &mut self.trust {
            let out = slot.watch.feed(text, crate::usage::ingest::now_ms());
            self.apply_trust(out);
        }
    }

    /// Exécute ce que `trust::Watch` demande : touches (dans un fil, avec une
    /// pause entre chacune), saisies retenues, notifications (hors verrou).
    fn apply_trust(&mut self, out: crate::trust::Out) {
        let Some(slot) = &self.trust else { return };
        self.info.trust_pending = slot.watch.is_waiting();
        let (notify, sessions, id, delay) = (
            slot.notify.clone(),
            slot.sessions.clone(),
            slot.id,
            slot.watch.key_delay_ms,
        );
        // Saisies retenues : la première tout de suite, les suivantes (Entrée
        // séparée du texte) après une pause, sinon la CLI y voit un collage.
        let mut rest: Vec<String> = Vec::new();
        if !out.flush.is_empty()
            && let Some(w) = self.writer.as_mut()
        {
            let mut it = out.flush.iter();
            if let Some(first) = it.next() {
                let _ = w.write_all(first.as_bytes()).and_then(|_| w.flush());
            }
            rest = it.cloned().collect();
            self.silence.input(crate::usage::ingest::now_ms());
        }
        if out.keys.is_empty() && out.events.is_empty() && rest.is_empty() {
            return;
        }
        let (keys, events) = (out.keys, out.events);
        thread::spawn(move || {
            for data in &rest {
                thread::sleep(Duration::from_millis(delay.max(SUBMIT_DELAY_MS)));
                if let Ok(mut m) = sessions.lock()
                    && let Some(s) = m.get_mut(&id)
                    && let Some(w) = s.writer.as_mut()
                {
                    let _ = w.write_all(data.as_bytes()).and_then(|_| w.flush());
                }
            }
            for (i, key) in keys.iter().enumerate() {
                if i > 0 {
                    thread::sleep(Duration::from_millis(delay));
                }
                if let Ok(mut m) = sessions.lock()
                    && let Some(s) = m.get_mut(&id)
                    && let Some(w) = s.writer.as_mut()
                {
                    let _ = w.write_all(key.as_bytes()).and_then(|_| w.flush());
                }
            }
            for e in events {
                notify(e);
            }
        });
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Session simulée (mode démo) : voir `Terminals::spawn_virtual`.
pub struct VirtualSession {
    pub id: u32,
    /// Saisie de l'utilisateur dans le terminal.
    pub input: mpsc::Receiver<Vec<u8>>,
    /// Levé par `kill` : le simulateur doit s'arrêter.
    pub cancel: Arc<AtomicBool>,
}

struct ChannelWriter(mpsc::Sender<Vec<u8>>);

impl Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .send(buf.to_vec())
            .map_err(|_| std::io::Error::other("session terminée"))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Debug)]
struct FlagKiller(Arc<AtomicBool>);

impl ChildKiller for FlagKiller {
    fn kill(&mut self) -> std::io::Result<()> {
        self.0.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
        Box::new(FlagKiller(self.0.clone()))
    }
}

#[derive(Default)]
pub struct Terminals {
    sessions: Arc<Mutex<HashMap<u32, Session>>>,
    next: AtomicU32,
    /// Agents lancés par l'app (graphe, best-of, `spawn_agent`, relecteurs) : leur
    /// session se ferme à l'appel de l'outil MCP `task_done`. Un agent lancé à la
    /// main n'y est jamais.
    auto: Mutex<std::collections::HashSet<i64>>,
    /// Sessions dont l'agent a signalé la fin : leur sortie compte comme réussie.
    done: Arc<Mutex<std::collections::HashSet<u32>>>,
    /// Sessions dont la fin a déjà été annoncée à l'orchestrateur (une seule fois).
    announced: Mutex<std::collections::HashSet<u32>>,
    /// Sessions d'agents finis fermées automatiquement : leur sortie reste lisible
    /// (`read_result`, carte de l'agent) sans onglet ni PTY.
    archive: Mutex<Vec<(SessionInfo, String)>>,
}

/// Nombre de sorties d'agents finis gardées après fermeture automatique.
const ARCHIVE_MAX: usize = 40;

/// Un agent fini ferme son onglet et sa session ; l'orchestrateur reste ouvert
/// et rien n'est fermé tant que le processus tourne ou si le réglage est coupé.
pub fn should_auto_close(is_orchestrator: bool, status: Status, enabled: bool) -> bool {
    enabled && !is_orchestrator && status == Status::Exited
}

fn lock<T>(m: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, String> {
    m.lock().map_err(|e| e.to_string())
}

/// Délai par défaut entre le texte et Entrée (`submit_delay_ms` de l'adaptateur).
pub const SUBMIT_DELAY_MS: u64 = 300;

/// Temps laissé à une CLI pour quitter seule après `task_done` (modifiable en test).
pub static EXIT_GRACE_MS: AtomicU64 = AtomicU64::new(12_000);

fn write_in(sessions: &Mutex<HashMap<u32, Session>>, id: u32, data: &str) -> Result<(), String> {
    let mut m = lock(sessions)?;
    let s = m.get_mut(&id).ok_or("Session de terminal inconnue")?;
    if s.writer.is_none() {
        return Err("Session terminée".into());
    }
    if let Some(slot) = &mut s.trust
        && slot.watch.hold(data)
    {
        return Ok(());
    }
    let w = s.writer.as_mut().ok_or("Session terminée")?;
    s.silence.input(crate::usage::ingest::now_ms());
    w.write_all(data.as_bytes())
        .and_then(|_| w.flush())
        .map_err(|e| e.to_string())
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
        script_command(program, args)
    } else {
        let mut c = CommandBuilder::new(program);
        c.args(args);
        c
    };
    cmd.cwd(cwd);
    cmd
}

/// Commande cmd.exe pour un script .cmd/.bat. cmd.exe n'interprète pas les
/// guillemets échappés par `\"` que génère CreateProcess, et un retour à la
/// ligne termine la commande. Le chemin et les arguments passent donc par des
/// variables d'environnement (`PSAS_PROG`, `PSAS_ARG<n>`), lues par expansion
/// retardée dans des guillemets : espaces, `&`, `%`, `!`, guillemets (doublés)
/// et retours à la ligne arrivent intacts au script. La ligne `/c` commence par
/// `%`, ce qui évite la règle de cmd qui retire les guillemets extérieurs.
fn script_command(program: &Path, args: &[String]) -> CommandBuilder {
    let mut c = CommandBuilder::new(default_shell());
    c.args(["/d", "/v:on", "/c", "%PSAS_CMDLINE%"]);
    let mut line = String::from("\"!PSAS_PROG!\"");
    c.env("PSAS_PROG", program.as_os_str());
    for (i, a) in args.iter().enumerate() {
        line.push_str(&format!(" \"!PSAS_ARG{i}!\""));
        c.env(format!("PSAS_ARG{i}"), a.replace('"', "\"\""));
    }
    c.env("PSAS_CMDLINE", line);
    c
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
    /// Lance `program` (ou le shell par défaut) dans `cwd`. Si l'agent a déjà
    /// une session en cours, son id est renvoyé. `on_change` est appelé à
    /// chaque création et à chaque fin de session.
    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn spawn(
        &self,
        project_id: i64,
        agent_id: Option<i64>,
        cli_id: Option<String>,
        cwd: &Path,
        program: Option<&Path>,
        args: &[String],
        env: &[(String, String)],
        cols: u16,
        rows: u16,
        on_change: OnChange,
    ) -> Result<u32, String> {
        self.spawn_masked(
            project_id,
            agent_id,
            cli_id,
            cwd,
            program,
            args,
            env,
            &[],
            cols,
            rows,
            on_change,
        )
    }

    /// Comme `spawn`, avec des secrets `(nom, valeur)` masqués dans la sortie.
    /// Leur injection dans l'environnement reste à la charge de l'appelant.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_masked(
        &self,
        project_id: i64,
        agent_id: Option<i64>,
        cli_id: Option<String>,
        cwd: &Path,
        program: Option<&Path>,
        args: &[String],
        env: &[(String, String)],
        masks: &[(String, String)],
        cols: u16,
        rows: u16,
        on_change: OnChange,
    ) -> Result<u32, String> {
        if let Some(aid) = agent_id
            && let Some(s) = lock(&self.sessions)?
                .values()
                .find(|s| s.info.agent_id == Some(aid) && s.info.status == Status::Running)
        {
            return Ok(s.info.session_id);
        }
        let pair = native_pty_system()
            .openpty(size(cols, rows))
            .map_err(|e| format!("Terminal : {e}"))?;
        let shell = default_shell();
        let mut cmd = build_command(program.unwrap_or(&shell), cwd, args);
        for (k, v) in env {
            cmd.env(k, v);
        }
        let mut child = pair.slave.spawn_command(cmd).map_err(|e| {
            let msg = format!("Impossible de lancer la commande : {e}");
            crate::applog::error(&msg);
            msg
        })?;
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
        let launched_cli = cli_id.clone().unwrap_or_default();
        let id = {
            let mut m = lock(&self.sessions)?;
            let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
            let started_at = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            m.insert(
                id,
                Session {
                    info: SessionInfo {
                        session_id: id,
                        project_id,
                        agent_id,
                        cli_id,
                        status: Status::Running,
                        exit_code: None,
                        started_at,
                        ended_at: None,
                        stopped: false,
                        stop_reason: None,
                        trust_pending: false,
                    },
                    writer: Some(writer),
                    master: Some(pair.master),
                    killer,
                    buffer: String::new(),
                    subscriber: None,
                    silence: crate::alerts::Silence::default(),
                    urls: crate::preview::UrlScanner::default(),
                    masker: crate::secrets::Masker::new(masks),
                    trust: None,
                },
            );
            id
        };
        if let Some(aid) = agent_id {
            crate::applog::info(format!(
                "Agent {aid} lancé (projet {project_id}, session {id}, CLI {launched_cli})"
            ));
        }

        let (done_tx, done_rx) = mpsc::channel::<()>();
        let sessions = self.sessions.clone();
        thread::spawn(move || {
            let mut buf = [0u8; 8192];
            let mut pending = Vec::new();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let text = decode_chunk(&mut pending, &buf[..n]);
                        if !text.is_empty()
                            && let Ok(mut m) = sessions.lock()
                            && let Some(s) = m.get_mut(&id)
                        {
                            s.push(&text);
                        }
                    }
                }
            }
            let _ = done_tx.send(());
        });

        let sessions = self.sessions.clone();
        let done_set = self.done.clone();
        let notify = on_change.clone();
        thread::spawn(move || {
            let code = child.wait().ok().map(|s| s.exit_code());
            // Fermer le PTY débloque le lecteur (nécessaire sous ConPTY).
            if let Ok(mut m) = sessions.lock()
                && let Some(s) = m.get_mut(&id)
            {
                s.writer = None;
                s.master = None;
            }
            let _ = done_rx.recv_timeout(Duration::from_secs(2));
            if let Ok(mut m) = sessions.lock()
                && let Some(s) = m.get_mut(&id)
            {
                s.flush_masker();
                s.info.status = Status::Exited;
                s.info.exit_code = code;
                // Fin signalée par l'agent (`task_done`) : réussie, même si la
                // session a dû être arrêtée de force.
                if done_set.lock().is_ok_and(|d| d.contains(&id)) {
                    s.info.exit_code = Some(0);
                    s.info.stopped = false;
                    s.info.stop_reason = None;
                }
                s.info.ended_at = Some(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0),
                );
                s.subscriber = None;
            }
            notify();
        });
        on_change();
        Ok(id)
    }

    /// Session sans processus (mode démo) : la sortie vient de `virtual_push`,
    /// la saisie de l'utilisateur arrive sur le canal rendu, et `kill` lève le
    /// drapeau d'annulation que le simulateur surveille.
    pub fn spawn_virtual(
        &self,
        project_id: i64,
        agent_id: Option<i64>,
        cli_id: Option<String>,
        on_change: &OnChange,
    ) -> Result<VirtualSession, String> {
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let cancel = Arc::new(AtomicBool::new(false));
        let id = {
            let mut m = lock(&self.sessions)?;
            let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
            m.insert(
                id,
                Session {
                    info: SessionInfo {
                        session_id: id,
                        project_id,
                        agent_id,
                        cli_id,
                        status: Status::Running,
                        exit_code: None,
                        started_at: now_secs(),
                        ended_at: None,
                        stopped: false,
                        stop_reason: None,
                        trust_pending: false,
                    },
                    writer: Some(Box::new(ChannelWriter(tx))),
                    master: None,
                    killer: Box::new(FlagKiller(cancel.clone())),
                    buffer: String::new(),
                    subscriber: None,
                    silence: crate::alerts::Silence::default(),
                    urls: crate::preview::UrlScanner::default(),
                    masker: crate::secrets::Masker::default(),
                    trust: None,
                },
            );
            id
        };
        on_change();
        Ok(VirtualSession {
            id,
            input: rx,
            cancel,
        })
    }

    /// Ajoute de la sortie à une session virtuelle.
    pub fn virtual_push(&self, id: u32, text: &str) {
        if let Ok(mut m) = self.sessions.lock()
            && let Some(s) = m.get_mut(&id)
            && s.info.status == Status::Running
        {
            s.push(text);
        }
    }

    /// Termine une session virtuelle (comme la fin d'un processus).
    pub fn virtual_exit(&self, id: u32, code: u32, on_change: &OnChange) {
        if let Ok(mut m) = self.sessions.lock()
            && let Some(s) = m.get_mut(&id)
        {
            s.flush_masker();
            s.writer = None;
            s.info.status = Status::Exited;
            s.info.exit_code = Some(code);
            s.info.ended_at = Some(now_secs());
            s.subscriber = None;
        }
        on_change();
    }

    pub fn list(&self) -> Vec<SessionInfo> {
        let mut v: Vec<SessionInfo> = self
            .sessions
            .lock()
            .map(|m| m.values().map(|s| s.info.clone()).collect())
            .unwrap_or_default();
        v.sort_by_key(|i| i.session_id);
        v
    }

    /// Sessions du projet qui ne sont pas des agents, avec port local et dernière ligne.
    pub fn project_terminals(&self, project_id: i64) -> Vec<ProjectTerminal> {
        let Ok(map) = self.sessions.lock() else {
            return Vec::new();
        };
        let mut v: Vec<ProjectTerminal> = map
            .values()
            .filter(|s| s.info.project_id == project_id && s.info.agent_id.is_none())
            .map(|s| ProjectTerminal {
                session_id: s.info.session_id,
                kind: if s.info.cli_id.is_none() {
                    "shell"
                } else {
                    "cli"
                }
                .to_string(),
                cli_id: s.info.cli_id.clone(),
                status: s.info.status,
                exit_code: s.info.exit_code,
                started_at: s.info.started_at * 1000,
                ended_at: s.info.ended_at.map(|t| t * 1000),
                port: s.urls.ports().first().copied(),
                last_line: last_line(&s.buffer),
            })
            .collect();
        v.sort_by_key(|t| t.session_id);
        v
    }

    /// Session la plus récente d'un agent (une en cours est préférée).
    pub fn session_for_agent(&self, agent_id: i64) -> Option<SessionInfo> {
        let list = self.list();
        let of_agent = |s: &&SessionInfo| s.agent_id == Some(agent_id);
        list.iter()
            .rev()
            .filter(of_agent)
            .find(|s| s.status == Status::Running)
            .or_else(|| list.iter().rev().find(of_agent))
            .cloned()
            .or_else(|| {
                let a = self.archive.lock().ok()?;
                a.iter()
                    .rev()
                    .find(|(i, _)| i.agent_id == Some(agent_id))
                    .map(|(i, _)| i.clone())
            })
    }

    /// Ferme la session d'un agent fini (onglet et PTY) en gardant sa sortie.
    /// Sans effet si la session tourne encore ou n'existe plus.
    pub fn close_finished(&self, id: u32, on_change: &OnChange) {
        let removed = {
            let Ok(mut m) = self.sessions.lock() else {
                return;
            };
            if m.get(&id).is_none_or(|s| s.info.status != Status::Exited) {
                return;
            }
            m.remove(&id)
        };
        if let Some(s) = removed {
            if let Ok(mut a) = self.archive.lock() {
                a.push((s.info.clone(), s.buffer.clone()));
                let extra = a.len().saturating_sub(ARCHIVE_MAX);
                a.drain(..extra);
            }
            on_change();
        }
    }

    /// Ports d'URLs locales vues dans la sortie du terminal en cours de l'agent.
    pub fn detected_ports(&self, agent_id: i64) -> Vec<u16> {
        self.sessions
            .lock()
            .ok()
            .and_then(|m| {
                m.values()
                    .find(|s| s.info.agent_id == Some(agent_id) && s.info.status == Status::Running)
                    .map(|s| s.urls.ports())
            })
            .unwrap_or_default()
    }

    /// Copie du tampon de sortie (brut, avec codes ANSI).
    pub fn buffer(&self, id: u32) -> Option<String> {
        self.sessions
            .lock()
            .ok()
            .and_then(|m| m.get(&id).map(|s| s.buffer.clone()))
            .or_else(|| {
                let a = self.archive.lock().ok()?;
                a.iter()
                    .find(|(i, _)| i.session_id == id)
                    .map(|(_, b)| b.clone())
            })
    }

    /// Vrai si la CLI de la session affiche un écran de permission (motifs de
    /// l'adaptateur dans la fin de la sortie) et attend en silence.
    pub fn permission_pending(&self, id: u32, now: i64) -> bool {
        let Ok(m) = self.sessions.lock() else {
            return false;
        };
        let Some(s) = m.get(&id).filter(|s| s.info.status == Status::Running) else {
            return false;
        };
        let Some(cfg) = s
            .info
            .cli_id
            .as_deref()
            .and_then(crate::adapters::get)
            .and_then(|a| a.permission_screen.as_ref())
        else {
            return false;
        };
        if !s.silence.idle_ms(now).is_some_and(|i| i >= cfg.quiet_ms) {
            return false;
        }
        let mut from = s.buffer.len().saturating_sub(cfg.tail_chars);
        while !s.buffer.is_char_boundary(from) {
            from += 1;
        }
        let patterns: Vec<String> = cfg
            .detect
            .iter()
            .map(|p| crate::trust::normalize(p))
            .collect();
        crate::trust::screen_matches(&patterns, &s.buffer[from..])
    }

    /// Millisecondes sans sortie ni saisie (None tant que rien n'a été affiché).
    pub fn idle_ms(&self, id: u32, now: i64) -> Option<i64> {
        self.sessions
            .lock()
            .ok()
            .and_then(|m| m.get(&id).and_then(|s| s.silence.idle_ms(now)))
    }

    /// Rejoue le tampon puis branche le flux en direct (remplace l'abonné précédent).
    pub fn attach(&self, id: u32, on_output: OnOutput) -> Result<(), String> {
        let mut m = lock(&self.sessions)?;
        let s = m.get_mut(&id).ok_or("Session de terminal inconnue")?;
        if !s.buffer.is_empty() {
            on_output(&s.buffer);
        }
        if s.info.status == Status::Running {
            s.subscriber = Some(on_output);
        }
        Ok(())
    }

    /// Écrit une saisie de l'app (brief, chat, retours de revue, `send_input`).
    /// Tant que l'écran de confiance de la CLI n'est pas réglé, la saisie est
    /// retenue puis envoyée quand la CLI est prête : un Entrée sur cet écran
    /// choisirait « Non » et fermerait la session.
    pub fn write(&self, id: u32, data: &str) -> Result<(), String> {
        write_in(&self.sessions, id, data)
    }

    /// Saisie suivie d'Entrée : le texte, puis Entrée dans une écriture
    /// séparée après `delay_ms` (une seule écriture `texte\r` est prise pour un
    /// collage par Claude Code, qui ne valide pas). Retourne dès le texte écrit.
    pub fn submit(&self, id: u32, text: &str, delay_ms: u64) -> Result<(), String> {
        self.write(id, text)?;
        let sessions = self.sessions.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(delay_ms));
            let _ = write_in(&sessions, id, "\r");
        });
        Ok(())
    }

    /// Marque un agent comme lancé par l'app (fermable par `task_done`).
    pub fn mark_auto(&self, agent_id: i64) {
        if let Ok(mut a) = self.auto.lock() {
            a.insert(agent_id);
        }
    }

    pub fn is_auto(&self, agent_id: i64) -> bool {
        self.auto.lock().is_ok_and(|a| a.contains(&agent_id))
    }

    /// Vrai la première fois seulement pour cette session : la fin d'un agent
    /// n'est annoncée qu'une fois à son orchestrateur.
    pub fn first_announce(&self, session_id: u32) -> bool {
        self.announced
            .lock()
            .is_ok_and(|mut a| a.insert(session_id))
    }

    /// L'agent a signalé la fin de sa tâche : la session est fermée proprement
    /// (commande de sortie de l'adaptateur, sinon arrêt) et comptée comme réussie,
    /// donc les traitements de fin de session s'enchaînent comme d'habitude.
    pub fn signal_done(&self, session_id: u32) {
        if let Ok(mut d) = self.done.lock() {
            d.insert(session_id);
        }
        let sessions = self.sessions.clone();
        let (exit_cmd, delay) = {
            let cli = sessions
                .lock()
                .ok()
                .and_then(|m| m.get(&session_id).and_then(|s| s.info.cli_id.clone()));
            let a = cli.and_then(|c| crate::adapters::get(&c));
            (
                a.and_then(|a| a.exit_command.clone()),
                a.map_or(SUBMIT_DELAY_MS, |a| a.submit_delay_ms),
            )
        };
        let grace = EXIT_GRACE_MS.load(Ordering::Relaxed);
        thread::spawn(move || {
            // Laisse la réponse de l'outil MCP arriver à la CLI.
            thread::sleep(Duration::from_millis(grace / 4));
            let running = |sessions: &Mutex<HashMap<u32, Session>>| {
                sessions
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&session_id).map(|s| s.info.status == Status::Running))
                    .unwrap_or(false)
            };
            if let Some(cmd) = exit_cmd
                && running(&sessions)
            {
                let _ = write_in(&sessions, session_id, &cmd);
                thread::sleep(Duration::from_millis(delay));
                let _ = write_in(&sessions, session_id, "\r");
                let end = std::time::Instant::now() + Duration::from_millis(grace);
                while running(&sessions) && std::time::Instant::now() < end {
                    thread::sleep(Duration::from_millis(100));
                }
            }
            if let Ok(mut m) = sessions.lock()
                && let Some(s) = m.get_mut(&session_id)
                && s.info.status == Status::Running
            {
                let _ = s.killer.kill();
            }
        });
    }

    /// Délai avant Entrée pour la CLI d'une session (adaptateur `submit_delay_ms`).
    pub fn submit_delay(&self, id: u32) -> u64 {
        let cli = self
            .sessions
            .lock()
            .ok()
            .and_then(|m| m.get(&id).and_then(|s| s.info.cli_id.clone()));
        cli.and_then(|c| crate::adapters::get(&c))
            .map(|a| a.submit_delay_ms)
            .unwrap_or(SUBMIT_DELAY_MS)
    }

    /// `submit` avec le délai de l'adaptateur de la session.
    pub fn submit_line(&self, id: u32, text: &str) -> Result<(), String> {
        self.submit(id, text, self.submit_delay(id))
    }

    /// Saisie de l'utilisateur dans le terminal : jamais retenue (il voit
    /// l'écran) ; Entrée sur l'écran de confiance le règle à sa façon.
    pub fn write_user(&self, id: u32, data: &str) -> Result<(), String> {
        {
            let mut m = lock(&self.sessions)?;
            if let Some(s) = m.get_mut(&id)
                && let Some(slot) = &mut s.trust
            {
                let out = slot.watch.user_input(data, crate::usage::ingest::now_ms());
                s.apply_trust(out);
            }
        }
        let mut m = lock(&self.sessions)?;
        let s = m.get_mut(&id).ok_or("Session de terminal inconnue")?;
        let w = s.writer.as_mut().ok_or("Session terminée")?;
        s.silence.input(crate::usage::ingest::now_ms());
        w.write_all(data.as_bytes())
            .and_then(|_| w.flush())
            .map_err(|e| e.to_string())
    }

    /// Surveille l'écran de confiance de la session (adaptateur `[trust]`).
    /// `auto` : l'app l'accepte seule (réglage du projet). Le début de sortie
    /// déjà reçu est relu, puis une horloge termine la surveillance.
    pub fn watch_trust(
        &self,
        id: u32,
        cfg: &crate::adapters::Trust,
        auto: bool,
        notify: OnTrust,
    ) -> Result<(), String> {
        let now = crate::usage::ingest::now_ms();
        {
            let mut m = lock(&self.sessions)?;
            let s = m.get_mut(&id).ok_or("Session de terminal inconnue")?;
            if s.trust.is_some() || s.info.status != Status::Running {
                return Ok(());
            }
            s.trust = Some(TrustSlot {
                watch: crate::trust::Watch::new(cfg, auto, now),
                notify,
                sessions: self.sessions.clone(),
                id,
            });
            let past = s.buffer.clone();
            if !past.is_empty() {
                let out = s
                    .trust
                    .as_mut()
                    .map(|t| t.watch.feed(&past, now))
                    .unwrap_or_default();
                s.apply_trust(out);
            }
        }
        let sessions = self.sessions.clone();
        thread::spawn(move || {
            loop {
                thread::sleep(Duration::from_millis(150));
                let Ok(mut m) = sessions.lock() else { return };
                let Some(s) = m.get_mut(&id) else { return };
                if s.info.status != Status::Running {
                    return;
                }
                let Some(slot) = &mut s.trust else { return };
                let out = slot.watch.tick(crate::usage::ingest::now_ms());
                let ready = slot.watch.state() == crate::trust::State::Ready;
                s.apply_trust(out);
                if ready {
                    return;
                }
            }
        });
        Ok(())
    }

    /// Bouton « Faire confiance au dépôt » : envoie les touches d'acceptation.
    pub fn trust_accept(&self, id: u32) -> Result<(), String> {
        let mut m = lock(&self.sessions)?;
        let s = m.get_mut(&id).ok_or("Session de terminal inconnue")?;
        let Some(slot) = &mut s.trust else {
            return Err("Aucun écran de confiance pour cette session".into());
        };
        if !slot.watch.is_waiting() {
            return Err("La CLI n'attend pas de confirmation de confiance".into());
        }
        let out = slot.watch.user_accept(crate::usage::ingest::now_ms());
        s.apply_trust(out);
        Ok(())
    }

    /// Saisies de l'app encore retenues (tests, diagnostic).
    #[cfg(test)]
    fn held(&self, id: u32) -> usize {
        self.sessions
            .lock()
            .ok()
            .and_then(|m| {
                m.get(&id)
                    .and_then(|s| s.trust.as_ref().map(|t| t.watch.queued()))
            })
            .unwrap_or(0)
    }

    /// Sessions d'agents en cours dont le silence vient de dépasser `threshold_ms`.
    pub fn newly_silent(&self, now: i64, threshold_ms: i64) -> Vec<SessionInfo> {
        let Ok(mut m) = self.sessions.lock() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for s in m.values_mut() {
            if s.info.status == Status::Running && s.silence.check(now, threshold_ms) {
                out.push(s.info.clone());
            }
        }
        out
    }

    pub fn resize(&self, id: u32, cols: u16, rows: u16) -> Result<(), String> {
        let m = lock(&self.sessions)?;
        let s = m.get(&id).ok_or("Session de terminal inconnue")?;
        match &s.master {
            Some(master) => master.resize(size(cols, rows)).map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }

    pub fn kill(&self, id: u32) -> Result<(), String> {
        self.kill_with_reason(id, None)
    }

    /// Comme `kill`, en mémorisant pourquoi la session est arrêtée.
    pub fn kill_with_reason(&self, id: u32, reason: Option<&str>) -> Result<(), String> {
        if let Some(s) = lock(&self.sessions)?.get_mut(&id) {
            if s.info.status == Status::Running {
                s.info.stopped = true;
                s.info.stop_reason = reason.map(str::to_string);
            }
            let _ = s.killer.kill();
        }
        Ok(())
    }

    /// Tue si besoin puis retire la session de la liste.
    pub fn close(&self, id: u32, on_change: &OnChange) -> Result<(), String> {
        let removed = lock(&self.sessions)?.remove(&id);
        if let Some(mut s) = removed {
            if s.info.status == Status::Running {
                let _ = s.killer.kill();
            }
            on_change();
        }
        Ok(())
    }

    /// Ferme toutes les sessions d'un agent (avant de supprimer son worktree).
    pub fn close_agent(&self, agent_id: i64, app: &tauri::AppHandle) {
        let ids: Vec<u32> = self
            .list()
            .into_iter()
            .filter(|s| s.agent_id == Some(agent_id))
            .map(|s| s.session_id)
            .collect();
        let notify = change_notifier(app);
        for id in ids {
            let _ = self.close(id, &notify);
        }
    }

    pub fn kill_all(&self) {
        if let Ok(mut m) = self.sessions.lock() {
            for s in m.values_mut() {
                let _ = s.killer.kill();
            }
        }
    }
}

pub fn change_notifier(app: &tauri::AppHandle) -> OnChange {
    let app = app.clone();
    Arc::new(move || {
        let _ = app.emit("sessions-changed", ());
        crate::alerts::on_sessions_changed(&app);
        crate::conflicts::trigger(&app);
    })
}

/// Ligne de commande du profil d'un agent (None sans profil ni CLI).
pub(crate) fn agent_launch(
    conn: &rusqlite::Connection,
    root: &std::path::Path,
    agent: &crate::agents::Agent,
    cli_id: Option<&str>,
    routing: &crate::routing::Routing,
    trace: bool,
) -> Result<Option<crate::profiles::Launch>, String> {
    let (Some(pid), Some(cli)) = (agent.profile_id, cli_id) else {
        return Ok(None);
    };
    let tier = agent.tier.as_deref().and_then(crate::routing::Tier::parse);
    // Les règles du projet (rules.md) s'ajoutent aux consignes du profil.
    let rules = crate::rules::read(root, agent.project_id);
    let station = crate::station::load(conn, agent.project_id)?;
    let ceiling = crate::vault::load(conn, agent.project_id)?.max_autonomy;
    Ok(crate::profiles::get(conn, pid)?.map(|mut p| {
        let wanted = station
            .autonomy
            .effective(p.permission_mode, station.isolation);
        // Plafond d'autonomie des règles du projet : jamais au-dessus.
        p.permission_mode = crate::vault::cap_mode(wanted, ceiling);
        if trace && p.permission_mode != wanted {
            let _ = crate::audit::record(
                conn,
                "autonomy_capped",
                agent.project_id,
                Some(agent.id),
                Some(cli),
                "autonomie ramenée au plafond du projet",
            );
        }
        p.instructions = crate::rules::with_rules(&p.instructions, &rules);
        // Qualité visuelle : consigne de soin pour le dev, information pour l'orchestrateur.
        p.instructions = crate::visual_quality::with_instructions(
            &p.instructions,
            p.role,
            crate::visual_quality::enabled(conn, agent.project_id),
        );
        let mut launch = crate::profiles::build_launch_routed(cli, &p, tier, routing);
        // Contexte minimal et effort par niveau (réglages du profil, off par défaut).
        if let Ok(mut ctx) = crate::lean::get(conn, pid) {
            // Preset choisi du projet : contexte et effort imposés (rien pour le défaut).
            if let Some(o) = station
                .preset
                .as_deref()
                .and_then(|id| crate::stations::preset::context_override(id, pid))
            {
                ctx = o;
            }
            let file =
                crate::lean::project_context_file(std::path::Path::new(&agent.worktree_path));
            let has_env = |n: &str| std::env::var(n).is_ok_and(|v| !v.trim().is_empty());
            let cwd = std::path::Path::new(&agent.worktree_path);
            launch.args.extend(
                crate::lean::launch_args_in(cli, &ctx, tier, &has_env, file.as_deref(), Some(cwd))
                    .0,
            );
            crate::lean::fold_append_prompts(cli, cwd, &mut launch.args);
        }
        launch
    }))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchPreview {
    program: Option<String>,
    args: Vec<String>,
    file: Option<crate::profiles::InstructionsFile>,
    /// Niveau de modèle de l'agent (profil en `auto`).
    tier: Option<String>,
}

/// Ligne de commande qui serait lancée pour un agent, sans rien lancer ni écrire.
#[tauri::command]
pub async fn agent_launch_preview(
    app: tauri::AppHandle,
    agent_id: i64,
) -> Result<LaunchPreview, String> {
    crate::blocking(move || {
        let db = app.state::<crate::projects::Db>();
        let conn = lock(&db.inner().0)?;
        let agent = crate::agents::get(&conn, agent_id)?;
        let settings = crate::settings::load(&conn)?;
        let cfg = settings.clis;
        let root = app.path().app_data_dir().map_err(|e| e.to_string())?;
        let launch = agent_launch(
            &conn,
            &root,
            &agent,
            agent.cli_id.as_deref(),
            &settings.routing,
            false,
        )?;
        let program = agent
            .cli_id
            .as_deref()
            .and_then(|id| crate::clis::cli_path(id, &cfg))
            .map(|p| p.to_string_lossy().into_owned());
        Ok(LaunchPreview {
            program,
            args: launch.as_ref().map(|l| l.args.clone()).unwrap_or_default(),
            file: launch.and_then(|l| l.file),
            tier: agent.tier,
        })
    })
    .await
}

/// Lance (ou retrouve) la session d'un terminal. Travail bloquant : à appeler
/// hors du thread principal. `prompt` est le message initial d'un agent ; un
/// agent au rôle orchestrateur reçoit en plus la config MCP de la station.
pub fn launch(
    app: &tauri::AppHandle,
    project_id: i64,
    cli_id: Option<String>,
    agent_id: Option<i64>,
    cols: u16,
    rows: u16,
    prompt: Option<&str>,
) -> Result<u32, String> {
    launch_with(app, project_id, cli_id, agent_id, cols, rows, prompt, None)
}

/// Relance d'un agent interrompu : même chemin que `launch` (profil, modèle,
/// MCP, env de station), avec la reprise native de la CLI (`resume.rs`) ou, à
/// défaut, un brief court construit sur `task`.
pub fn launch_resume(
    app: &tauri::AppHandle,
    project_id: i64,
    cli_id: Option<String>,
    agent_id: i64,
    cols: u16,
    rows: u16,
    task: &str,
) -> Result<u32, String> {
    launch_with(
        app,
        project_id,
        cli_id,
        Some(agent_id),
        cols,
        rows,
        None,
        Some(task),
    )
}

#[allow(clippy::too_many_arguments)]
fn launch_with(
    app: &tauri::AppHandle,
    project_id: i64,
    cli_id: Option<String>,
    agent_id: Option<i64>,
    cols: u16,
    rows: u16,
    prompt: Option<&str>,
    resume_task: Option<&str>,
) -> Result<u32, String> {
    let root = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let (cwd, cli_id, clis_cfg, mut env, launch, profile, secrets, trust_auto, restriction, flags) = {
        let db = app.state::<crate::projects::Db>();
        let conn = lock(&db.inner().0)?;
        // Garde : le projet démo ne lance jamais de vraie CLI.
        if crate::demo::project_id(&conn) == Some(project_id) {
            let effective = cli_id.clone().or_else(|| {
                agent_id
                    .and_then(|a| crate::agents::get(&conn, a).ok())
                    .and_then(|a| a.cli_id)
            });
            if effective.as_deref() != Some(crate::demo::DEMO_CLI) {
                return Err("Le projet de démonstration ne lance pas de vraie CLI".into());
            }
        }
        let settings = crate::settings::load(&conn)?;
        let clis_cfg = settings.clis;
        let (cwd, cli_id, launch, profile) = match agent_id {
            Some(aid) => {
                let agent = crate::agents::get(&conn, aid)?;
                if agent.review_state.is_some() {
                    return Err("Relecture en attente ou annulée : pas de terminal".into());
                }
                let cli_id = cli_id.or_else(|| agent.cli_id.clone());
                let launch = agent_launch(
                    &conn,
                    &root,
                    &agent,
                    cli_id.as_deref(),
                    &settings.routing,
                    true,
                )?;
                let profile = match agent.profile_id {
                    Some(pid) => crate::profiles::get(&conn, pid)?,
                    None => None,
                };
                (PathBuf::from(agent.worktree_path), cli_id, launch, profile)
            }
            None => {
                let project = crate::projects::list(&conn)?
                    .into_iter()
                    .find(|p| p.id == project_id)
                    .ok_or("Projet introuvable")?;
                (PathBuf::from(project.path), cli_id, None, None)
            }
        };
        // Règles du projet (Coffre) : CLI permises, puis restrictions d'outils.
        let rules = crate::vault::load(&conn, project_id)?;
        if let Some(id) = cli_id.as_deref()
            && let Err(e) = crate::vault::check_cli(&rules, id)
        {
            let _ = crate::audit::record(&conn, "cli_denied", project_id, agent_id, Some(id), id);
            return Err(e);
        }
        let restriction = match cli_id.as_deref() {
            Some(id) => {
                let r = crate::vault::restriction_args(id, &rules, &|| {
                    crate::audit::mcp_server_names(crate::clis::home_dir().as_deref(), Some(&cwd))
                });
                for (on, what) in [(r.web_unsupported, "web"), (r.mcp_unsupported, "mcp")] {
                    if on {
                        let _ = crate::audit::record(
                            &conn,
                            "restriction_unsupported",
                            project_id,
                            agent_id,
                            Some(id),
                            what,
                        );
                    }
                }
                r
            }
            None => crate::vault::Restriction::default(),
        };
        let mut env = crate::station::prepare_env(&conn, &root, project_id, agent_id)?;
        // Coffre de secrets : injectés dans l'env du terminal, jamais écrits dans un fichier.
        // Seuls les secrets du projet et les globaux cochés pour lui le sont.
        let secrets = crate::vault::injectable_secrets(
            &conn,
            &crate::secrets::default_store(),
            project_id,
            &rules,
            agent_id,
            cli_id.as_deref(),
        )?;
        env.extend(secrets.iter().cloned());
        let trust_auto = crate::station::load(&conn, project_id)
            .map(|s| s.trust_repo)
            .unwrap_or(false);
        let flags = (
            !rules.web_tools && !restriction.web_unsupported,
            rules.allowed_mcp.is_some() && !restriction.mcp_unsupported,
            cli_id.as_deref() == Some("claude") && crate::compact::enabled(&conn),
        );
        (
            cwd,
            cli_id,
            clis_cfg,
            env,
            launch,
            profile,
            secrets,
            trust_auto,
            restriction,
            flags,
        )
    };
    // Skills réservées à certains profils : copiées dans le worktree de l'agent.
    if let Some(aid) = agent_id {
        crate::project_skills::attach_for_agent(app, &root, project_id, aid, cli_id.as_deref());
    }
    let trust_cfg = cli_id
        .as_deref()
        .and_then(crate::adapters::get)
        .and_then(|a| a.trust.as_ref());
    let program = match &cli_id {
        Some(id) => Some(
            crate::clis::cli_path(id, &clis_cfg)
                .ok_or_else(|| format!("CLI introuvable : {id}"))?,
        ),
        None => None,
    };
    let mut base_args = match &launch {
        Some(l) => {
            if let Some(f) = &l.file {
                crate::profiles::apply_file(&cwd, f)?;
            }
            l.args.clone()
        }
        None => Vec::new(),
    };
    // Outils web et serveurs MCP restreints par les règles du projet.
    base_args.extend(restriction.args);
    // Quota réel de claude : `--settings` avec la statusLine de l'app (réglage
    // de session, aucun fichier global modifié).
    if cli_id.as_deref() == Some("claude")
        && let Ok((args, vars)) = crate::statusline::injection(app, agent_id.unwrap_or(0))
    {
        base_args.extend(args);
        env.extend(vars);
    }
    let mut mcp_args = Vec::new();
    // Agents lancés par l'app : MCP injecté aussi pour `task_done` (signal de fin).
    let auto_agent = agent_id.is_some_and(|a| {
        app.state::<Terminals>().is_auto(a)
            || app
                .state::<crate::projects::Db>()
                .0
                .lock()
                .is_ok_and(|c| is_app_launched(&c, a))
    });
    let mut prompt_note: Option<String> = None;
    if let (Some(aid), Some(cli), Some(p)) = (agent_id, cli_id.as_deref(), &profile)
        && (auto_agent
            || matches!(
                p.role,
                crate::profiles::Role::Orchestrator | crate::profiles::Role::Reviewer
            ))
        && let Some(inj) = crate::mcp::injection_for(app, &root, project_id, aid, cli)?
    {
        mcp_args = inj.args;
        env.extend(inj.env);
        if auto_agent && p.role != crate::profiles::Role::Reviewer {
            prompt_note = prompt.map(|t| format!("{t}\n\n{}", crate::mcp::DONE_NOTE));
        }
    }
    let prompt = prompt_note.as_deref().or(prompt);
    // Télémétrie OTLP : CLI dont le journal d'usage est celui de claude.
    let claude_like = cli_id
        .as_deref()
        .and_then(crate::adapters::get)
        .is_some_and(|a| a.usage == crate::adapters::Usage::Claude);
    if let (Some(aid), true) = (agent_id, claude_like) {
        env.extend(crate::otel::env_for(app, aid));
    }
    let station_mcp = !mcp_args.is_empty();
    let args = match resume_task {
        Some(task) => crate::resume::compose(cli_id.as_deref(), base_args, mcp_args, task).0,
        None => crate::mcp::compose_args(cli_id.as_deref(), base_args, mcp_args, prompt),
    };
    if let Some(aid) = agent_id {
        crate::backstage::record(
            aid,
            crate::backstage::LaunchRecord {
                program: program.as_ref().map(|p| p.to_string_lossy().into_owned()),
                args: args.clone(),
                secret_names: secrets.iter().map(|(n, _)| n.clone()).collect(),
                web_off: flags.0,
                mcp_limited: flags.1,
                compact: flags.2,
                station_mcp,
            },
        );
    }
    let terminals = app.state::<Terminals>();
    let sid = terminals.spawn_masked(
        project_id,
        agent_id,
        cli_id,
        &cwd,
        program.as_deref(),
        &args,
        &env,
        &secrets,
        cols,
        rows,
        change_notifier(app),
    )?;
    // Écran de confiance de la CLI : détecté (et accepté si le projet l'autorise)
    // avant que l'app n'écrive quoi que ce soit dans le terminal.
    if let Some(cfg) = trust_cfg {
        terminals.watch_trust(
            sid,
            cfg,
            trust_auto,
            trust_notifier(app, project_id, agent_id),
        )?;
    }
    Ok(sid)
}

/// Agent lancé par l'app, d'après la base : rattaché à un orchestrateur ou
/// tâche du graphe. Contrairement au drapeau en mémoire de `Terminals`, cela
/// survit à un redémarrage de l'app ou à une reprise de l'agent.
pub fn is_app_launched(conn: &rusqlite::Connection, agent_id: i64) -> bool {
    let child = conn
        .query_row(
            "SELECT parent_agent_id IS NOT NULL FROM agents WHERE id = ?1",
            [agent_id],
            |r| r.get::<_, bool>(0),
        )
        .unwrap_or(false);
    child
        || conn
            .query_row(
                "SELECT 1 FROM task_items WHERE agent_id = ?1 LIMIT 1",
                [agent_id],
                |_| Ok(true),
            )
            .unwrap_or(false)
}

/// Réaction de l'app aux événements de l'écran de confiance d'une session.
fn trust_notifier(app: &tauri::AppHandle, project_id: i64, agent_id: Option<i64>) -> OnTrust {
    let app = app.clone();
    Arc::new(move |ev| {
        let _ = app.emit("sessions-changed", ());
        match (ev, agent_id) {
            (crate::trust::Event::Needed, Some(aid)) => crate::alerts::trust_alert(&app, aid),
            (crate::trust::Event::Accepted { auto }, aid) => {
                log_trust(&app, project_id, aid, auto);
            }
            _ => {}
        }
    })
}

/// Journalise l'acceptation de l'écran de confiance dans le chat du projet.
fn log_trust(app: &tauri::AppHandle, project_id: i64, agent_id: Option<i64>, auto: bool) {
    let db = app.state::<crate::projects::Db>();
    let Ok(conn) = lock(&db.inner().0) else {
        return;
    };
    let name = agent_id
        .and_then(|a| crate::agents::get(&conn, a).ok())
        .map(|a| a.name)
        .unwrap_or_default();
    let meta = serde_json::json!({ "name": name, "auto": auto });
    if crate::chat::add(
        &conn,
        project_id,
        crate::chat::ROLE_EVENT,
        &name,
        agent_id,
        crate::chat::KIND_TRUST,
        Some(&meta),
    )
    .is_ok()
    {
        let _ = app.emit("chat-changed", project_id);
    }
}

#[tauri::command]
pub fn project_terminals(
    terminals: tauri::State<Terminals>,
    project_id: i64,
) -> Vec<ProjectTerminal> {
    terminals.project_terminals(project_id)
}

#[tauri::command]
pub async fn spawn_terminal(
    app: tauri::AppHandle,
    project_id: i64,
    cli_id: Option<String>,
    agent_id: Option<i64>,
    cols: u16,
    rows: u16,
) -> Result<u32, String> {
    crate::blocking(move || launch(&app, project_id, cli_id, agent_id, cols, rows, None)).await
}

#[tauri::command]
pub fn attach_terminal(
    terminals: tauri::State<Terminals>,
    session_id: u32,
    on_output: tauri::ipc::Channel<String>,
) -> Result<(), String> {
    terminals.attach(
        session_id,
        Arc::new(move |text| {
            let _ = on_output.send(text.to_string());
        }),
    )
}

#[tauri::command]
pub fn list_sessions(terminals: tauri::State<Terminals>) -> Vec<SessionInfo> {
    terminals.list()
}

#[tauri::command]
pub async fn close_terminal(app: tauri::AppHandle, id: u32) -> Result<(), String> {
    crate::blocking(move || app.state::<Terminals>().close(id, &change_notifier(&app))).await
}

#[tauri::command]
pub fn write_terminal(
    terminals: tauri::State<Terminals>,
    id: u32,
    data: String,
) -> Result<(), String> {
    terminals.write_user(id, &data)
}

/// Saisie de l'app suivie d'Entrée (réponse d'un agent depuis Mission control) :
/// texte puis Entrée en deux écritures.
#[tauri::command]
pub fn submit_terminal(
    terminals: tauri::State<Terminals>,
    id: u32,
    text: String,
) -> Result<(), String> {
    terminals.submit_line(id, &text)
}

/// Bouton « Faire confiance au dépôt » : accepte l'écran de confiance de la CLI.
#[tauri::command]
pub fn trust_accept_terminal(terminals: tauri::State<Terminals>, id: u32) -> Result<(), String> {
    terminals.trust_accept(id)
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
    #[test]
    fn fermeture_auto_agent_fini_oui_orchestrateur_non() {
        use super::{Status, should_auto_close};
        assert!(should_auto_close(false, Status::Exited, true));
        assert!(!should_auto_close(true, Status::Exited, true));
        assert!(!should_auto_close(false, Status::Running, true));
        assert!(!should_auto_close(false, Status::Exited, false));
    }

    #[test]
    fn derniere_ligne_sans_ansi() {
        assert_eq!(
            super::last_line("a\r\n\u{1b}[32mLocal: http://localhost:5173/\u{1b}[0m\r\n\r\n"),
            "Local: http://localhost:5173/"
        );
        assert_eq!(super::last_line("hello\r\nC:\\repo>"), "hello");
        assert_eq!(super::last_line("a\u{1b}[5;1Hb\u{1b}[31mc\u{1b}[0m"), "bc");
        assert_eq!(super::last_line("C:\\repo>"), "C:\\repo>");
        assert_eq!(super::last_line(""), "");
    }
    use super::*;

    #[test]
    fn script_cmd_chemin_avec_espace_et_argument_multiligne() {
        let prog = Path::new(r"C:\Program Files\x\tool.cmd");
        let arg = "ligne 1\nligne \"2\" & 3".to_string();
        let c = script_command(prog, std::slice::from_ref(&arg));
        let argv: Vec<_> = c.get_argv().iter().map(|a| a.to_string_lossy()).collect();
        // Aucun guillemet ni retour à la ligne dans la ligne de commande réelle.
        assert!(argv[1..].iter().all(|a| !a.contains(['"', '\n', ' '])));
        let env = |k: &str| c.get_env(k).unwrap().to_string_lossy().into_owned();
        assert_eq!(env("PSAS_PROG"), prog.to_string_lossy());
        assert_eq!(env("PSAS_ARG0"), "ligne 1\nligne \"\"2\"\" & 3");
        assert_eq!(env("PSAS_CMDLINE"), "\"!PSAS_PROG!\" \"!PSAS_ARG0!\"");
    }

    #[cfg(windows)]
    #[test]
    fn script_cmd_s_execute_avec_chemin_a_espace() {
        let dir = std::env::temp_dir().join(format!("psas cmd test {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("tool.cmd");
        std::fs::write(&script, "@echo off\r\necho [%1]\r\n").unwrap();
        let c = script_command(&script, &["a b & c \"q\"\nsuite".to_string()]);
        let mut p = std::process::Command::new(&c.get_argv()[0]);
        p.args(&c.get_argv()[1..]).env_clear();
        for (k, v) in c.iter_full_env_as_str() {
            p.env(k, v);
        }
        let out = p.output().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("[\"a b & c "), "sortie : {text}");
    }

    #[test]
    fn decode_garde_sequence_coupee() {
        let mut p = Vec::new();
        let bytes = "é".as_bytes();
        assert_eq!(decode_chunk(&mut p, &bytes[..1]), "");
        assert_eq!(decode_chunk(&mut p, &bytes[1..]), "é");
        assert!(p.is_empty());
    }

    #[test]
    fn submit_ecrit_le_texte_puis_entree_a_part() {
        let t = Terminals::default();
        let cb: OnChange = Arc::new(|| {});
        let v = t.spawn_virtual(1, None, None, &cb).unwrap();
        t.submit(v.id, "bonjour", 50).unwrap();
        let first = v.input.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(first, b"bonjour");
        let second = v.input.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(second, b"\r");
        // Le délai vient de l'adaptateur de la CLI de la session.
        let c = t
            .spawn_virtual(1, None, Some("claude".into()), &cb)
            .unwrap();
        assert_eq!(
            t.submit_delay(c.id),
            crate::adapters::get("claude").unwrap().submit_delay_ms
        );
    }

    #[test]
    fn ecran_de_permission_detecte_en_silence() {
        let t = Terminals::default();
        let cb: OnChange = Arc::new(|| {});
        let v = t
            .spawn_virtual(1, Some(1), Some("claude".into()), &cb)
            .unwrap();
        t.virtual_push(
            v.id,
            "Edit file\r\n\x1b[1mDo you want to proceed?\x1b[0m\r\n> 1. Yes",
        );
        let now = crate::usage::ingest::now_ms();
        // Encore de la sortie fraîche : pas de conclusion.
        assert!(!t.permission_pending(v.id, now));
        assert!(t.permission_pending(v.id, now + 10_000));
        // Une CLI sans écran déclaré n'est jamais signalée.
        let g = t
            .spawn_virtual(1, Some(2), Some("grok".into()), &cb)
            .unwrap();
        t.virtual_push(g.id, "Do you want to proceed?");
        assert!(!t.permission_pending(g.id, now + 10_000));
    }

    #[test]
    fn fin_signalee_ferme_la_session_et_compte_comme_reussie() {
        EXIT_GRACE_MS.store(800, Ordering::Relaxed);
        let t = Terminals::default();
        let id = start(
            &t,
            Some(77),
            if cfg!(windows) {
                "ping -n 30 127.0.0.1 > nul"
            } else {
                "sleep 30"
            },
        );
        assert!(!t.is_auto(77));
        t.mark_auto(77);
        assert!(t.is_auto(77));
        t.signal_done(id);
        let info = wait_exit(&t, id);
        assert_eq!(info.exit_code, Some(0));
        assert!(!info.stopped);
    }

    fn short_cmd(script: &str) -> (&'static str, Vec<String>) {
        if cfg!(windows) {
            ("cmd", vec!["/c".into(), script.into()])
        } else {
            ("sh", vec!["-c".into(), script.into()])
        }
    }

    fn start(t: &Terminals, agent: Option<i64>, script: &str) -> u32 {
        let (prog, args) = short_cmd(script);
        let cb: OnChange = Arc::new(|| {});
        t.spawn(
            1,
            agent,
            None,
            &std::env::temp_dir(),
            Some(Path::new(prog)),
            &args,
            &[],
            80,
            24,
            cb,
        )
        .unwrap()
    }

    fn replay(t: &Terminals, id: u32) -> String {
        let out = Arc::new(Mutex::new(String::new()));
        let o = out.clone();
        t.attach(id, Arc::new(move |s| o.lock().unwrap().push_str(s)))
            .unwrap();
        let r = out.lock().unwrap().clone();
        r
    }

    fn wait_exit(t: &Terminals, id: u32) -> SessionInfo {
        let mut answered = false;
        for _ in 0..750 {
            // ConPTY interroge la position du curseur ; xterm répond en vrai.
            if !answered && replay(t, id).contains("\x1b[6n") {
                let _ = t.write(id, "\x1b[1;1R");
                answered = true;
            }
            if let Some(i) = t.list().into_iter().find(|i| i.session_id == id)
                && i.status == Status::Exited
            {
                return i;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("session non terminée");
    }

    #[test]
    fn secret_injecte_dans_l_env_et_masque_dans_la_sortie() {
        let t = Terminals::default();
        let value = "fake-Zq81Lm-value".to_string();
        let secret = vec![("PSASTEST_SECRET".to_string(), value.clone())];
        let script = if cfg!(windows) {
            "echo A=%PSASTEST_SECRET%="
        } else {
            "echo A=$PSASTEST_SECRET="
        };
        let (prog, args) = short_cmd(script);
        let cb: OnChange = Arc::new(|| {});
        let id = t
            .spawn_masked(
                1,
                None,
                None,
                &std::env::temp_dir(),
                Some(Path::new(prog)),
                &args,
                &secret,
                &secret,
                80,
                24,
                cb,
            )
            .unwrap();
        wait_exit(&t, id);
        let out = t.buffer(id).unwrap();
        assert!(out.contains("A=••••PSASTEST_SECRET="), "{out}");
        assert!(!out.contains(&value), "{out}");
        assert!(!replay(&t, id).contains(&value));
    }

    #[test]
    fn attach_rejoue_la_sortie_apres_coup() {
        let t = Terminals::default();
        let id = start(&t, None, "echo hello");
        wait_exit(&t, id);
        assert!(replay(&t, id).contains("hello"));
    }

    #[test]
    fn statut_exited_avec_code() {
        let t = Terminals::default();
        let id = start(&t, None, "exit 3");
        let info = wait_exit(&t, id);
        assert_eq!(info.exit_code, Some(3));
        let none: OnChange = Arc::new(|| {});
        t.close(id, &none).unwrap();
        assert!(t.list().is_empty());
    }

    #[test]
    fn une_seule_session_running_par_agent() {
        let t = Terminals::default();
        let script = if cfg!(windows) {
            "ping -n 6 127.0.0.1 >nul"
        } else {
            "sleep 5"
        };
        let a = start(&t, Some(7), script);
        let b = start(&t, Some(7), script);
        assert_eq!(a, b);
        assert_eq!(t.list().len(), 1);
        let none: OnChange = Arc::new(|| {});
        t.close(a, &none).unwrap();
    }

    fn trust_cfg() -> crate::adapters::Trust {
        crate::adapters::Trust {
            detect: vec!["Is this a project you created or one you trust".into()],
            accept: vec!["\r".into()],
            key_delay_ms: 10,
            settle_ms: 700,
            window_ms: 5000,
        }
    }

    /// Attend (en répondant à la requête de curseur de ConPTY) que `cond` soit vraie.
    fn wait_for(t: &Terminals, id: u32, what: &str, cond: impl Fn(&str) -> bool) -> String {
        let mut answered = false;
        for _ in 0..400 {
            let out = replay(t, id);
            if !answered && out.contains("\x1b[6n") {
                let _ = t.write_user(id, "\x1b[1;1R");
                answered = true;
            }
            if cond(&out) {
                return out;
            }
            thread::sleep(Duration::from_millis(25));
        }
        panic!("{what} : pas vu dans {:?}", replay(t, id));
    }

    // Programme factice : affiche l'écran de confiance, lit une ligne (le choix),
    // affiche une invite, lit une seconde ligne (le brief) puis termine.
    #[cfg(windows)]
    const FAKE_CLI: &str = "echo Quick safety check: Is this a project you created or one you trust? & set /p CHOIX= & echo CHOIX-RECU & echo INVITE-PRETE & set /p BRIEF= & echo BRIEF-RECU & exit 0";

    #[cfg(windows)]
    #[test]
    fn confiance_acceptee_seule_le_brief_part_apres() {
        let t = Terminals::default();
        let id = start(&t, Some(31), FAKE_CLI);
        let events = Arc::new(Mutex::new(Vec::new()));
        let ev = events.clone();
        t.watch_trust(
            id,
            &trust_cfg(),
            true,
            Arc::new(move |e| ev.lock().unwrap().push(e)),
        )
        .unwrap();
        // Le brief de l'app arrive trop tôt : il est retenu.
        t.write(id, "mon brief\r").unwrap();
        assert_eq!(t.held(id), 1);
        wait_for(&t, id, "choix reçu", |o| o.contains("CHOIX-RECU"));
        let out = wait_for(&t, id, "brief reçu", |o| o.contains("BRIEF-RECU"));
        // Le brief n'est parti qu'après l'invite.
        assert!(out.find("INVITE-PRETE").unwrap() < out.find("BRIEF-RECU").unwrap());
        let events = events.lock().unwrap().clone();
        assert!(events.contains(&crate::trust::Event::Accepted { auto: true }));
        assert!(!events.contains(&crate::trust::Event::Needed));
        assert!(
            events
                .iter()
                .any(|e| matches!(e, crate::trust::Event::Ready { flushed: 1 }))
        );
        wait_exit(&t, id);
    }

    #[cfg(windows)]
    #[test]
    fn confiance_demandee_puis_bouton() {
        let t = Terminals::default();
        let id = start(&t, Some(32), FAKE_CLI);
        let events = Arc::new(Mutex::new(Vec::new()));
        let ev = events.clone();
        t.watch_trust(
            id,
            &trust_cfg(),
            false,
            Arc::new(move |e| ev.lock().unwrap().push(e)),
        )
        .unwrap();
        wait_for(&t, id, "écran", |o| o.contains("one you trust"));
        let pending = || {
            t.list()
                .iter()
                .any(|s| s.session_id == id && s.trust_pending)
        };
        for _ in 0..200 {
            if pending() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(pending());
        t.write(id, "mon brief\r").unwrap();
        assert_eq!(t.held(id), 1);
        // Rien n'a été envoyé à la CLI tant que l'utilisateur n'a pas décidé.
        thread::sleep(Duration::from_millis(1200));
        assert!(!replay(&t, id).contains("CHOIX-RECU"));
        assert_eq!(t.held(id), 1);
        t.trust_accept(id).unwrap();
        assert!(!t.list().iter().any(|s| s.trust_pending));
        wait_for(&t, id, "brief reçu", |o| o.contains("BRIEF-RECU"));
        assert!(
            events
                .lock()
                .unwrap()
                .contains(&crate::trust::Event::Needed)
        );
        assert!(t.trust_accept(id).is_err());
        wait_exit(&t, id);
    }

    #[test]
    fn sans_surveillance_l_ecriture_est_directe() {
        let t = Terminals::default();
        let script = if cfg!(windows) {
            "ping -n 4 127.0.0.1 >nul"
        } else {
            "sleep 3"
        };
        let id = start(&t, Some(33), script);
        t.write(id, "x").unwrap();
        assert_eq!(t.held(id), 0);
        let none: OnChange = Arc::new(|| {});
        t.close(id, &none).unwrap();
    }
}
