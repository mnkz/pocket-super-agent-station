//! Serveur MCP d'orchestration exposé par la station (M5.2).
//!
//! Transport : HTTP « streamable » (spec MCP 2025-11-25, compatible 2026-07-28),
//! un seul point d'entrée `POST /mcp` sur 127.0.0.1, réponses JSON. Crate
//! `tiny_http` : synchrone, sans runtime, une dépendance légère (le SDK MCP
//! Rust et axum/hyper tireraient tokio et tower pour trois méthodes JSON-RPC).
//!
//! Sécurité : chaque agent orchestrateur reçoit un jeton aléatoire, gardé en
//! mémoire et lié à son projet ; sans jeton valide, 401.

pub(crate) mod tools;

pub use tools::Host;

use crate::projects::Db;
use crate::terminal::Terminals;
use serde::Serialize;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{Emitter, Manager};

/// Variable d'environnement qui porte le jeton (codex lit le jeton dedans).
pub const ENV_TOKEN: &str = "PSAS_MCP_TOKEN";
const SERVER_NAME: &str = "psas";
const MAX_BODY: u64 = 1 << 20;

/// Droits d'un jeton : un projet et l'orchestrateur qui le porte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grant {
    pub project_id: i64,
    pub agent_id: i64,
}

#[derive(Default)]
struct Inner {
    port: Option<u16>,
    tokens: HashMap<String, Grant>,
}

#[derive(Default)]
pub struct McpState {
    inner: Mutex<Inner>,
}

fn new_token() -> String {
    let mut b = [0u8; 32];
    // Sans aléa système, mieux vaut échouer que de produire un jeton prévisible.
    getrandom::fill(&mut b).expect("aléa système indisponible");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl McpState {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_port(&self, port: u16) {
        self.lock().port = Some(port);
    }

    pub fn port(&self) -> Option<u16> {
        self.lock().port
    }

    pub fn url(&self) -> Option<String> {
        self.lock()
            .port
            .map(|p| format!("http://127.0.0.1:{p}/mcp"))
    }

    /// Jeton de l'agent (créé au premier appel, réutilisé ensuite).
    pub fn token_for_agent(&self, project_id: i64, agent_id: i64) -> String {
        let mut g = self.lock();
        if let Some((t, _)) = g.tokens.iter().find(|(_, v)| v.agent_id == agent_id) {
            return t.clone();
        }
        let t = new_token();
        g.tokens.insert(
            t.clone(),
            Grant {
                project_id,
                agent_id,
            },
        );
        t
    }

    pub fn existing_token(&self, agent_id: i64) -> Option<String> {
        self.lock()
            .tokens
            .iter()
            .find(|(_, v)| v.agent_id == agent_id)
            .map(|(t, _)| t.clone())
    }

    pub fn revoke_agent(&self, agent_id: i64) {
        self.lock().tokens.retain(|_, v| v.agent_id != agent_id);
    }

    /// Droits associés à un en-tête `Authorization: Bearer <jeton>`.
    pub fn authenticate(&self, header: Option<&str>) -> Option<Grant> {
        let h = header?.trim();
        let (scheme, token) = h.split_once(' ')?;
        if !scheme.eq_ignore_ascii_case("bearer") {
            return None;
        }
        self.lock().tokens.get(token.trim()).copied()
    }
}

// ---------------------------------------------------------------------------
// Couche HTTP (pure, testée)

pub struct HttpReq<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub auth: Option<&'a str>,
    pub origin: Option<&'a str>,
    pub body: &'a str,
}

#[derive(Debug)]
pub struct HttpResp {
    pub status: u16,
    pub body: Option<String>,
}

fn plain(status: u16, msg: &str) -> HttpResp {
    HttpResp {
        status,
        body: Some(
            serde_json::json!({"jsonrpc": "2.0", "id": null,
                "error": {"code": -32000, "message": msg}})
            .to_string(),
        ),
    }
}

/// Une origine de navigateur doit être locale (anti DNS rebinding) ; l'absence
/// d'en-tête `Origin` (clients non-navigateur) est acceptée.
pub(crate) fn origin_ok(origin: Option<&str>) -> bool {
    let Some(o) = origin else { return true };
    let rest = o.split_once("://").map_or(o, |(_, r)| r);
    let host = rest.split('/').next().unwrap_or("");
    let host = if let Some(h) = host.strip_prefix('[') {
        h.split(']').next().unwrap_or("")
    } else {
        host.split(':').next().unwrap_or("")
    };
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}

pub fn route(state: &McpState, host: &dyn Host, req: &HttpReq) -> HttpResp {
    if req.path.split('?').next() != Some("/mcp") {
        return plain(404, "Not found");
    }
    if !origin_ok(req.origin) {
        return plain(403, "Origin non autorisée");
    }
    let Some(grant) = state.authenticate(req.auth) else {
        return plain(401, "Jeton absent ou invalide");
    };
    if req.method != "POST" {
        return plain(405, "POST uniquement");
    }
    match tools::handle(host, grant, req.body) {
        Some(v) => HttpResp {
            status: 200,
            body: Some(v.to_string()),
        },
        None => HttpResp {
            status: 202,
            body: None,
        },
    }
}

// ---------------------------------------------------------------------------
// Injection dans la ligne de commande des CLI

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Injection {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Config MCP propre à la CLI, par son drapeau natif (jamais les fichiers de
/// config globaux) :
/// - claude : `--mcp-config <fichier>` (JSON type http + en-tête Authorization,
///   écrit sous `agent_dir`) ;
/// - codex : `-c mcp_servers.psas.url=…` et `bearer_token_env_var` (le jeton
///   passe par l'environnement, pas par la ligne de commande) ;
/// - grok, gemini : pas de drapeau de config MCP en ligne, rien n'est injecté ;
/// - agy (Antigravity) : rien non plus. `--settings` est « un objet de clés de
///   `settings.json` » et aucune clé de serveurs MCP n'est documentée (ni dans
///   `agy --help`, ni dans le changelog) ; les serveurs vivent dans
///   `~/.gemini/config/mcp_config.json` (global, modifié par `agy mcp add`,
///   jamais utilisé ici) ou dans `agy acp` (hors périmètre).
pub fn build_injection(
    cli_id: &str,
    url: &str,
    token: &str,
    agent_dir: &Path,
) -> Result<Option<Injection>, String> {
    match cli_id {
        "claude" => {
            std::fs::create_dir_all(agent_dir).map_err(|e| format!("Config MCP : {e}"))?;
            let file = agent_dir.join("mcp.json");
            let json = serde_json::json!({"mcpServers": {SERVER_NAME: {
                "type": "http",
                "url": url,
                "headers": {"Authorization": format!("Bearer {token}")}
            }}});
            std::fs::write(&file, json.to_string()).map_err(|e| format!("Config MCP : {e}"))?;
            Ok(Some(Injection {
                args: vec!["--mcp-config".into(), file.to_string_lossy().into_owned()],
                env: vec![],
            }))
        }
        "codex" => Ok(Some(Injection {
            args: vec![
                "-c".into(),
                format!("mcp_servers.{SERVER_NAME}.url=\"{url}\""),
                "-c".into(),
                format!("mcp_servers.{SERVER_NAME}.bearer_token_env_var=\"{ENV_TOKEN}\""),
            ],
            env: vec![(ENV_TOKEN.into(), token.into())],
        })),
        _ => Ok(None),
    }
}

/// Assemble la ligne finale : profil, config MCP, puis message initial sous la
/// forme que chaque CLI accepte en mode interactif.
/// - claude : `[prompt]` positionnel, placé en tête car `--mcp-config` est
///   variadique et avalerait un argument qui le suivrait ;
/// - codex, grok : `[PROMPT]` positionnel, en dernier ;
/// - gemini, agy : `-i <prompt>` (`--prompt-interactive`, lu dans `agy --help`).
pub fn compose_args(
    cli_id: Option<&str>,
    base: Vec<String>,
    mcp: Vec<String>,
    prompt: Option<&str>,
) -> Vec<String> {
    let prompt = prompt.map(str::trim).filter(|p| !p.is_empty()).map(|p| {
        if p.starts_with('-') {
            format!(" {p}")
        } else {
            p.to_string()
        }
    });
    let mut out = Vec::new();
    match (cli_id, prompt) {
        (Some("claude"), p) => {
            out.extend(p);
            out.extend(base);
            out.extend(mcp);
        }
        (Some("gemini" | "agy"), Some(p)) => {
            out.extend(base);
            out.extend(mcp);
            out.extend(["-i".to_string(), p]);
        }
        (Some("codex" | "grok"), Some(p)) => {
            out.extend(base);
            out.extend(mcp);
            out.push(p);
        }
        _ => {
            out.extend(base);
            out.extend(mcp);
        }
    }
    out
}

/// Injection MCP d'un agent orchestrateur ; None si le serveur n'est pas
/// démarré ou si la CLI n'a pas de drapeau adapté.
pub fn injection_for(
    app: &tauri::AppHandle,
    root: &Path,
    project_id: i64,
    agent_id: i64,
    cli_id: &str,
) -> Result<Option<Injection>, String> {
    let state = app.state::<McpState>();
    let Some(url) = state.url() else {
        return Ok(None);
    };
    let token = state.token_for_agent(project_id, agent_id);
    let dir = crate::station::station_dir(root, project_id)
        .join("agents")
        .join(agent_id.to_string());
    build_injection(cli_id, &url, &token, &dir)
}

// ---------------------------------------------------------------------------
// Hôte Tauri et serveur

struct AppHost(tauri::AppHandle);

impl Host for AppHost {
    fn db(&self) -> &Mutex<rusqlite::Connection> {
        &self.0.state::<Db>().inner().0
    }
    fn terminals(&self) -> &Terminals {
        self.0.state::<Terminals>().inner()
    }
    fn worktrees_root(&self) -> Result<PathBuf, String> {
        self.0
            .path()
            .app_data_dir()
            .map(|p| p.join("worktrees"))
            .map_err(|e| e.to_string())
    }
    fn start_session(
        &self,
        agent: &crate::agents::Agent,
        prompt: Option<&str>,
    ) -> Result<u32, String> {
        crate::terminal::launch(
            &self.0,
            agent.project_id,
            agent.cli_id.clone(),
            Some(agent.id),
            120,
            32,
            prompt,
        )
    }
    fn chat_changed(&self, project_id: i64) {
        let _ = self.0.emit("chat-changed", project_id);
    }
    fn comments_changed(&self, agent_id: i64) {
        let _ = self.0.emit("diff-comments-changed", agent_id);
    }
    fn ask_alert(&self, agent_id: i64, question: &str) {
        crate::alerts::ask_user(&self.0, agent_id, question);
    }
    fn waiting_ms(&self) -> i64 {
        self.db()
            .lock()
            .ok()
            .and_then(|c| crate::settings::load(&c).ok())
            .map_or(30_000, |s| {
                i64::from(s.notifications.waiting_seconds) * 1000
            })
    }
}

fn header<'a>(rq: &'a tiny_http::Request, name: &'static str) -> Option<&'a str> {
    rq.headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str())
}

fn serve(app: &tauri::AppHandle, mut rq: tiny_http::Request) {
    let mut body = String::new();
    let read = rq
        .as_reader()
        .take(MAX_BODY)
        .read_to_string(&mut body)
        .is_ok();
    let method = rq.method().as_str().to_string();
    let path = rq.url().to_string();
    let auth = header(&rq, "Authorization").map(str::to_string);
    let origin = header(&rq, "Origin").map(str::to_string);
    let resp = if !read {
        plain(400, "Corps illisible")
    } else if path.starts_with("/v1/") {
        // Récepteur OTLP local (coût en direct) : même serveur, autre chemin.
        crate::otel::serve(app, &method, &path, origin.as_deref(), &body)
    } else {
        let host = AppHost(app.clone());
        route(
            &app.state::<McpState>(),
            &host,
            &HttpReq {
                method: &method,
                path: &path,
                auth: auth.as_deref(),
                origin: origin.as_deref(),
                body: &body,
            },
        )
    };
    let mut out = tiny_http::Response::from_string(resp.body.unwrap_or_default())
        .with_status_code(resp.status);
    if let Ok(h) = tiny_http::Header::from_bytes("Content-Type", "application/json") {
        out.add_header(h);
    }
    if resp.status == 401
        && let Ok(h) = tiny_http::Header::from_bytes("WWW-Authenticate", "Bearer")
    {
        out.add_header(h);
    }
    if resp.status == 405
        && let Ok(h) = tiny_http::Header::from_bytes("Allow", "POST")
    {
        out.add_header(h);
    }
    let _ = rq.respond(out);
}

/// Démarre le serveur sur un port libre de 127.0.0.1 (échec : l'app continue
/// sans orchestration).
pub fn start(app: tauri::AppHandle) {
    let server = match tiny_http::Server::http("127.0.0.1:0") {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Serveur MCP indisponible : {e}");
            return;
        }
    };
    let Some(port) = server.server_addr().to_ip().map(|a| a.port()) else {
        return;
    };
    app.state::<McpState>().set_port(port);
    std::thread::spawn(move || {
        for rq in server.incoming_requests() {
            let app = app.clone();
            std::thread::spawn(move || serve(&app, rq));
        }
    });
}

// ---------------------------------------------------------------------------
// Commandes Tauri

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpInfo {
    active: bool,
    url: Option<String>,
}

/// URL du serveur MCP (sans jeton) et son état.
#[tauri::command]
pub fn mcp_info(state: tauri::State<McpState>) -> McpInfo {
    let url = state.url();
    McpInfo {
        active: url.is_some(),
        url,
    }
}

/// Jeton d'un agent orchestrateur, pour les tests : réservé aux builds debug.
#[tauri::command]
pub fn mcp_debug_token(state: tauri::State<McpState>, agent_id: i64) -> Result<String, String> {
    if !cfg!(debug_assertions) {
        return Err("Commande réservée aux builds debug".into());
    }
    state
        .existing_token(agent_id)
        .ok_or_else(|| "Aucun jeton pour cet agent".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origine_locale_seulement() {
        assert!(origin_ok(None));
        assert!(origin_ok(Some("http://localhost:3000")));
        assert!(origin_ok(Some("http://127.0.0.1:41000")));
        assert!(origin_ok(Some("http://[::1]:80")));
        assert!(!origin_ok(Some("https://evil.example")));
        assert!(!origin_ok(Some("http://localhost.evil.example")));
    }

    #[test]
    fn jeton_par_agent_et_revocation() {
        let s = McpState::default();
        let t = s.token_for_agent(1, 7);
        assert_eq!(t.len(), 64);
        assert_eq!(s.token_for_agent(1, 7), t);
        assert_ne!(s.token_for_agent(1, 8), t);
        let g = s.authenticate(Some(&format!("Bearer {t}"))).unwrap();
        assert_eq!((g.project_id, g.agent_id), (1, 7));
        assert!(s.authenticate(Some(&format!("bearer {t}"))).is_some());
        assert!(s.authenticate(Some(&t)).is_none());
        assert!(s.authenticate(Some("Bearer nope")).is_none());
        assert!(s.authenticate(None).is_none());
        s.revoke_agent(7);
        assert!(s.authenticate(Some(&format!("Bearer {t}"))).is_none());
    }

    #[test]
    fn injection_claude_fichier_http_avec_en_tete() {
        let dir = std::env::temp_dir().join(format!("psas-mcp-inj-{}", std::process::id()));
        let inj = build_injection("claude", "http://127.0.0.1:1/mcp", "tok", &dir)
            .unwrap()
            .unwrap();
        assert_eq!(inj.args[0], "--mcp-config");
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&inj.args[1]).unwrap()).unwrap();
        let s = &json["mcpServers"]["psas"];
        assert_eq!(s["type"], "http");
        assert_eq!(s["url"], "http://127.0.0.1:1/mcp");
        assert_eq!(s["headers"]["Authorization"], "Bearer tok");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn injection_codex_jeton_par_environnement() {
        let inj = build_injection("codex", "http://127.0.0.1:1/mcp", "tok", Path::new("x"))
            .unwrap()
            .unwrap();
        assert_eq!(
            inj.args[1],
            "mcp_servers.psas.url=\"http://127.0.0.1:1/mcp\""
        );
        assert!(inj.args[3].contains("bearer_token_env_var=\"PSAS_MCP_TOKEN\""));
        assert!(!inj.args.iter().any(|a| a.contains("tok\"")));
        assert_eq!(inj.env, [(ENV_TOKEN.to_string(), "tok".to_string())]);
        assert!(
            build_injection("agy", "u", "t", Path::new("x"))
                .unwrap()
                .is_none()
        );
        assert!(
            build_injection("grok", "u", "t", Path::new("x"))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn message_initial_selon_la_cli() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            compose_args(
                Some("claude"),
                v(&["--m", "x"]),
                v(&["--mcp-config", "f"]),
                Some(" tâche ")
            ),
            v(&["tâche", "--m", "x", "--mcp-config", "f"])
        );
        assert_eq!(
            compose_args(
                Some("codex"),
                v(&["-m", "x"]),
                v(&["-c", "k"]),
                Some("tâche")
            ),
            v(&["-m", "x", "-c", "k", "tâche"])
        );
        assert_eq!(
            compose_args(Some("grok"), v(&["-m", "x"]), vec![], Some("-t")),
            v(&["-m", "x", " -t"])
        );
        assert_eq!(
            compose_args(Some("gemini"), vec![], vec![], Some("t")),
            v(&["-i", "t"])
        );
        assert_eq!(
            compose_args(Some("agy"), v(&["--mode", "plan"]), vec![], Some("tâche")),
            v(&["--mode", "plan", "-i", "tâche"])
        );
        assert_eq!(compose_args(None, v(&["a"]), vec![], Some("t")), v(&["a"]));
        assert_eq!(
            compose_args(Some("codex"), v(&["a"]), vec![], Some("  ")),
            v(&["a"])
        );
    }
}
