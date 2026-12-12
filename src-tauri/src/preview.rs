//! Aperçu live par worktree (M7.2) : la station repère le serveur de dev d'un
//! agent, soit par une sonde TCP sur son sous-bloc de ports (`PSAS_PORTS`),
//! soit par une URL `http://localhost:<port>` vue dans sa sortie. Seuls les
//! agents dont le terminal tourne sont sondés, toutes les 5 s. La sortie n'est
//! jamais stockée : le scanner ne garde qu'une courte queue et des numéros de port.

use crate::projects::Db;
use crate::terminal::{Status, Terminals};
use serde::Serialize;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{Emitter, Manager};

const PERIOD: Duration = Duration::from_secs(5);
const CONNECT_TIMEOUT: Duration = Duration::from_millis(150);
/// Caractères gardés d'un bloc à l'autre : une URL coupée en deux reste lisible.
const TAIL: usize = 64;
const MAX_PORTS: usize = 16;
const HOSTS: [&str; 5] = ["localhost", "127.0.0.1", "0.0.0.0", "[::1]", "[::]"];

/// Cherche les ports des URLs locales d'un texte (sans codes ANSI).
pub fn extract_ports(text: &str) -> Vec<u16> {
    let mut out: Vec<u16> = Vec::new();
    let mut from = 0;
    while let Some(i) = text[from..].find("://") {
        let at = from + i;
        from = at + 3;
        let scheme = &text[..at];
        if !(scheme.ends_with("http") || scheme.ends_with("https")) {
            continue;
        }
        let after = &text[from..];
        for host in HOSTS {
            let Some(rest) = after.strip_prefix(host).and_then(|r| r.strip_prefix(':')) else {
                continue;
            };
            let digits: String = rest
                .chars()
                .take_while(char::is_ascii_digit)
                .take(5)
                .collect();
            if let Ok(p) = digits.parse::<u16>()
                && p > 0
                && !out.contains(&p)
            {
                out.push(p);
            }
            break;
        }
    }
    out
}

/// Repère les URLs locales dans un flux de terminal, bloc après bloc.
#[derive(Debug, Default)]
pub struct UrlScanner {
    tail: String,
    ports: Vec<u16>,
}

impl UrlScanner {
    pub fn feed(&mut self, chunk: &str) {
        let mut joined = String::with_capacity(self.tail.len() + chunk.len());
        joined.push_str(&self.tail);
        joined.push_str(chunk);
        // Les serveurs de dev colorent le port : `localhost:\x1b[1m5173\x1b[22m`.
        for p in extract_ports(&crate::mcp::tools::strip_ansi(&joined)) {
            if !self.ports.contains(&p) {
                if self.ports.len() >= MAX_PORTS {
                    self.ports.remove(0);
                }
                self.ports.push(p);
            }
        }
        let skip = joined.chars().count().saturating_sub(TAIL);
        self.tail = joined.chars().skip(skip).collect();
    }

    pub fn ports(&self) -> Vec<u16> {
        self.ports.clone()
    }
}

/// Vrai si quelque chose écoute sur ce port en local (IPv4 ou IPv6).
pub fn probe(port: u16) -> bool {
    [
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
    ]
    .into_iter()
    .any(|ip| TcpStream::connect_timeout(&SocketAddr::new(ip, port), CONNECT_TIMEOUT).is_ok())
}

/// Ports de `candidates` (sans doublon, ordre conservé) qui écoutent.
pub fn open_ports(candidates: &[u16]) -> Vec<u16> {
    let mut seen: Vec<u16> = Vec::new();
    for &p in candidates {
        if !seen.contains(&p) && probe(p) {
            seen.push(p);
        }
    }
    seen
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub agent_id: i64,
    pub project_id: i64,
    pub port: u16,
    pub url: String,
    /// `ports` : bloc de ports de l'agent ; `output` : URL vue dans sa sortie.
    pub source: String,
}

#[derive(Default)]
pub struct PreviewState {
    list: Mutex<Vec<Preview>>,
}

fn agent_ports(app: &tauri::AppHandle, project_id: i64, agent_id: i64) -> Vec<u16> {
    let Ok(root) = app.path().app_data_dir() else {
        return Vec::new();
    };
    let db = app.state::<Db>();
    let Ok(conn) = db.0.lock() else {
        return Vec::new();
    };
    crate::station::station_env(&conn, &root, project_id, Some(agent_id))
        .unwrap_or_default()
        .into_iter()
        .find(|v| v.name == "PSAS_PORTS")
        .map(|v| v.value.split(',').filter_map(|p| p.parse().ok()).collect())
        .unwrap_or_default()
}

fn scan(app: &tauri::AppHandle) -> Vec<Preview> {
    let terminals = app.state::<Terminals>();
    let mut out = Vec::new();
    for s in terminals.list() {
        let (Some(agent_id), Status::Running) = (s.agent_id, s.status) else {
            continue;
        };
        let own = agent_ports(app, s.project_id, agent_id);
        let seen = terminals.detected_ports(agent_id);
        let candidates: Vec<u16> = own.iter().chain(&seen).copied().collect();
        for port in open_ports(&candidates) {
            out.push(Preview {
                agent_id,
                project_id: s.project_id,
                port,
                url: format!("http://localhost:{port}/"),
                source: if own.contains(&port) {
                    "ports"
                } else {
                    "output"
                }
                .to_string(),
            });
        }
    }
    out
}

pub fn start(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        loop {
            let found = scan(&app);
            let state = app.state::<PreviewState>();
            if let Ok(mut cur) = state.list.lock()
                && *cur != found
            {
                *cur = found;
                drop(cur);
                let _ = app.emit("previews-changed", ());
            }
            std::thread::sleep(PERIOD);
        }
    });
}

/// Serveurs de dev détectés (tous projets, ou un seul).
#[tauri::command]
pub fn list_previews(state: tauri::State<PreviewState>, project_id: Option<i64>) -> Vec<Preview> {
    let list = state.list.lock().map(|l| l.clone()).unwrap_or_default();
    list.into_iter()
        .filter(|p| project_id.is_none_or(|id| p.project_id == id))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn extrait_les_urls_locales() {
        let t = "  ➜  Local:   http://localhost:5173/\n  Network: http://192.168.1.2:5173/\n\
                 Serving on http://0.0.0.0:8000/ et https://127.0.0.1:3000/x http://[::]:45678/ http://[::1]:9000";
        assert_eq!(extract_ports(t), [5173, 8000, 3000, 45678, 9000]);
        // Hôtes distants, port absent ou invalide, doublons : ignorés.
        assert!(
            extract_ports(
                "http://example.com:80 http://localhost/ http://localhost:0 localhost:3000"
            )
            .is_empty()
        );
        assert_eq!(extract_ports("http://localhost:99999"), Vec::<u16>::new());
        assert_eq!(
            extract_ports("http://localhost:3000 http://localhost:3000"),
            [3000]
        );
    }

    #[test]
    fn scanner_gere_ansi_et_blocs_coupes() {
        let mut s = UrlScanner::default();
        s.feed("Local: http://localhost:\u{1b}[1m5173\u{1b}[22m/\r\n");
        assert_eq!(s.ports(), [5173]);
        // URL coupée entre deux blocs.
        s.feed("ready at http://local");
        s.feed("host:4000/ done");
        assert_eq!(s.ports(), [5173, 4000]);
        // Seule une courte queue est gardée, jamais la sortie.
        s.feed(&"x".repeat(1000));
        assert!(s.tail.chars().count() <= TAIL);
        assert_eq!(s.ports(), [5173, 4000]);
    }

    #[test]
    fn sonde_port_ouvert_ou_ferme() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let open = l.local_addr().unwrap().port();
        let closed = {
            let t = TcpListener::bind("127.0.0.1:0").unwrap();
            t.local_addr().unwrap().port()
        };
        assert!(probe(open));
        assert!(!probe(closed));
        assert_eq!(open_ports(&[closed, open, open]), [open]);
        drop(l);
        assert!(!probe(open));
    }
}
