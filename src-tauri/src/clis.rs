use serde::Serialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

const VERSION_TIMEOUT: Duration = Duration::from_secs(5);

struct KnownCli {
    id: &'static str,
    name: &'static str,
    exe: &'static str,
    /// Fichier d'identifiants relatif au dossier home.
    cred_file: &'static str,
    env_var: &'static str,
}

const KNOWN: &[KnownCli] = &[
    KnownCli {
        id: "claude",
        name: "Claude Code",
        exe: "claude",
        cred_file: ".claude/.credentials.json",
        env_var: "ANTHROPIC_API_KEY",
    },
    KnownCli {
        id: "codex",
        name: "Codex",
        exe: "codex",
        cred_file: ".codex/auth.json",
        env_var: "OPENAI_API_KEY",
    },
    KnownCli {
        id: "gemini",
        name: "Gemini CLI",
        exe: "gemini",
        cred_file: ".gemini/oauth_creds.json",
        env_var: "GEMINI_API_KEY",
    },
    KnownCli {
        id: "grok",
        name: "Grok CLI",
        exe: "grok",
        cred_file: ".grok/user-settings.json",
        env_var: "GROK_API_KEY",
    },
];

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AuthState {
    Connected,
    Disconnected,
    Unknown,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CliInfo {
    pub id: String,
    pub name: String,
    pub installed: bool,
    pub path: Option<String>,
    pub version: Option<String>,
    pub auth: AuthState,
}

/// Heuristique de connexion : existence du fichier d'identifiants ou de la
/// variable d'environnement (contenu jamais lu). Sans home connu et sans
/// variable, l'état est inconnu.
fn auth_state(
    home: Option<&Path>,
    cred_file: &str,
    env_var: &str,
    env: &dyn Fn(&str) -> Option<String>,
) -> AuthState {
    if env(env_var).is_some_and(|v| !v.trim().is_empty()) {
        return AuthState::Connected;
    }
    match home {
        None => AuthState::Unknown,
        Some(h) if h.join(cred_file).is_file() => AuthState::Connected,
        Some(_) => AuthState::Disconnected,
    }
}

fn home_dir() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
}

fn first_line(s: &str) -> Option<String> {
    s.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_string)
}

fn read_version(path: &Path) -> Option<String> {
    let mut cmd = Command::new(path);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = String::new();
        let _ = stdout.read_to_string(&mut buf);
        let _ = tx.send(buf);
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < VERSION_TIMEOUT => {
                thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let out = rx.recv_timeout(Duration::from_secs(1)).ok()?;
    first_line(&out)
}

fn detect_one(cli: &KnownCli, home: Option<&Path>) -> CliInfo {
    let found = which::which(cli.exe).ok();
    let version = found.as_deref().and_then(read_version);
    let auth = auth_state(home, cli.cred_file, cli.env_var, &|k| std::env::var(k).ok());
    CliInfo {
        id: cli.id.to_string(),
        name: cli.name.to_string(),
        installed: found.is_some(),
        path: found.map(|p| p.to_string_lossy().into_owned()),
        version,
        auth,
    }
}

pub fn detect_all() -> Vec<CliInfo> {
    let home = home_dir();
    thread::scope(|s| {
        let handles: Vec<_> = KNOWN
            .iter()
            .map(|c| {
                let home = home.as_deref();
                s.spawn(move || detect_one(c, home))
            })
            .collect();
        handles
            .into_iter()
            .zip(KNOWN)
            .map(|(h, c)| {
                h.join().unwrap_or_else(|_| CliInfo {
                    id: c.id.to_string(),
                    name: c.name.to_string(),
                    installed: false,
                    path: None,
                    version: None,
                    auth: AuthState::Unknown,
                })
            })
            .collect()
    })
}

/// Chemin de l'exécutable d'une CLI connue, d'après son identifiant.
pub fn cli_path(id: &str) -> Option<PathBuf> {
    let cli = KNOWN.iter().find(|c| c.id == id)?;
    which::which(cli.exe).ok()
}

/// Dernier résultat de détection.
#[derive(Default)]
pub struct CliCache(pub Mutex<Option<Vec<CliInfo>>>);

#[tauri::command]
pub async fn detect_clis(
    cache: tauri::State<'_, CliCache>,
    refresh: bool,
) -> Result<Vec<CliInfo>, String> {
    if !refresh && let Some(c) = cache.0.lock().map_err(|e| e.to_string())?.clone() {
        return Ok(c);
    }
    let list = tauri::async_runtime::spawn_blocking(detect_all)
        .await
        .map_err(|e| e.to_string())?;
    *cache.0.lock().map_err(|e| e.to_string())? = Some(list.clone());
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| m.get(k).cloned()
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("psas-clis-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn fichier_present_donne_connecte() {
        let home = tmp("fichier");
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        std::fs::write(home.join(".codex/auth.json"), "{}").unwrap();
        let s = auth_state(
            Some(&home),
            ".codex/auth.json",
            "OPENAI_API_KEY",
            &env_of(&[]),
        );
        assert_eq!(s, AuthState::Connected);
    }

    #[test]
    fn rien_donne_deconnecte() {
        let home = tmp("rien");
        let s = auth_state(
            Some(&home),
            ".codex/auth.json",
            "OPENAI_API_KEY",
            &env_of(&[]),
        );
        assert_eq!(s, AuthState::Disconnected);
    }

    #[test]
    fn variable_donne_connecte() {
        let home = tmp("var");
        let env = env_of(&[("GEMINI_API_KEY", "abc")]);
        let s = auth_state(
            Some(&home),
            ".gemini/oauth_creds.json",
            "GEMINI_API_KEY",
            &env,
        );
        assert_eq!(s, AuthState::Connected);
    }

    #[test]
    fn variable_vide_ignoree() {
        let home = tmp("vide");
        let env = env_of(&[("GROK_API_KEY", "  ")]);
        let s = auth_state(
            Some(&home),
            ".grok/user-settings.json",
            "GROK_API_KEY",
            &env,
        );
        assert_eq!(s, AuthState::Disconnected);
    }

    #[test]
    fn sans_home_ni_variable_inconnu() {
        let s = auth_state(
            None,
            ".claude/.credentials.json",
            "ANTHROPIC_API_KEY",
            &env_of(&[]),
        );
        assert_eq!(s, AuthState::Unknown);
    }

    #[test]
    fn premiere_ligne_non_vide() {
        assert_eq!(
            first_line("\n  \n 1.2.3 (x)\nautre"),
            Some("1.2.3 (x)".into())
        );
        assert_eq!(first_line(" \n"), None);
    }
}
