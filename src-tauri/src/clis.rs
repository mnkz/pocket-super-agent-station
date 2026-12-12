use crate::settings::CliSetting;
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use tauri::Manager;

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
    // Antigravity CLI (`agy`) : Gemini. Il partage `~/.gemini/oauth_creds.json`
    // (présence seulement, jamais lu) et accepte `GEMINI_API_KEY`.
    KnownCli {
        id: "agy",
        name: "Antigravity (Gemini)",
        exe: "agy",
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
    pub enabled: bool,
    pub custom_path: Option<String>,
    /// Code d'erreur du chemin personnalisé (`notFound`), traduit côté UI.
    pub path_error: Option<String>,
}

/// Nom affichable d'une CLI connue (l'identifiant sinon).
pub fn display_name(id: &str) -> String {
    KNOWN
        .iter()
        .find(|c| c.id == id)
        .map_or_else(|| id.to_string(), |c| c.name.to_string())
}

/// Identifiants des CLI connues.
pub fn known_ids() -> Vec<&'static str> {
    KNOWN.iter().map(|c| c.id).collect()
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

pub(crate) fn home_dir() -> Option<PathBuf> {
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

/// Exécutable d'une CLI : le chemin personnalisé, s'il est donné, remplace la
/// recherche dans le PATH. Un chemin personnalisé inexistant donne une erreur.
fn locate(cli: &KnownCli, setting: &CliSetting) -> (Option<PathBuf>, Option<&'static str>) {
    let custom = setting
        .custom_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty());
    match custom {
        Some(p) => {
            let pb = PathBuf::from(p);
            if pb.is_file() {
                (Some(pb), None)
            } else {
                (None, Some("notFound"))
            }
        }
        None => (which::which(cli.exe).ok(), None),
    }
}

fn base_info(cli: &KnownCli, setting: &CliSetting) -> CliInfo {
    CliInfo {
        id: cli.id.to_string(),
        name: cli.name.to_string(),
        installed: false,
        path: None,
        version: None,
        auth: AuthState::Unknown,
        enabled: setting.enabled,
        custom_path: setting.custom_path.clone(),
        path_error: None,
    }
}

fn detect_one(cli: &KnownCli, home: Option<&Path>, setting: &CliSetting) -> CliInfo {
    let (found, path_error) = locate(cli, setting);
    let version = found.as_deref().and_then(read_version);
    let auth = auth_state(home, cli.cred_file, cli.env_var, &|k| std::env::var(k).ok());
    CliInfo {
        installed: found.is_some(),
        path: found.map(|p| p.to_string_lossy().into_owned()),
        version,
        auth,
        path_error: path_error.map(str::to_string),
        ..base_info(cli, setting)
    }
}

pub fn detect_all(settings: &BTreeMap<String, CliSetting>) -> Vec<CliInfo> {
    let home = home_dir();
    thread::scope(|s| {
        let handles: Vec<_> = KNOWN
            .iter()
            .map(|c| {
                let home = home.as_deref();
                let setting = settings.get(c.id).cloned().unwrap_or_default();
                s.spawn(move || detect_one(c, home, &setting))
            })
            .collect();
        handles
            .into_iter()
            .zip(KNOWN)
            .map(|(h, c)| {
                h.join().unwrap_or_else(|_| {
                    base_info(c, &settings.get(c.id).cloned().unwrap_or_default())
                })
            })
            .collect()
    })
}

/// Chemin de l'exécutable d'une CLI connue (chemin personnalisé compris).
pub fn cli_path(id: &str, settings: &BTreeMap<String, CliSetting>) -> Option<PathBuf> {
    let cli = KNOWN.iter().find(|c| c.id == id)?;
    locate(cli, &settings.get(id).cloned().unwrap_or_default()).0
}

/// Dernier résultat de détection.
#[derive(Default)]
pub struct CliCache(pub Mutex<Option<Vec<CliInfo>>>);

/// Vide le cache : la prochaine lecture relance la détection.
pub fn invalidate(app: &tauri::AppHandle) {
    if let Ok(mut c) = app.state::<CliCache>().0.lock() {
        *c = None;
    }
}

fn load_settings(app: &tauri::AppHandle) -> Result<crate::settings::Settings, String> {
    let db = app.state::<crate::projects::Db>();
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    crate::settings::load(&conn)
}

#[tauri::command]
pub async fn detect_clis(app: tauri::AppHandle, refresh: bool) -> Result<Vec<CliInfo>, String> {
    crate::blocking(move || {
        let cache = app.state::<CliCache>();
        if !refresh && let Some(c) = cache.0.lock().map_err(|e| e.to_string())?.clone() {
            return Ok(c);
        }
        let settings = load_settings(&app)?;
        let list = detect_all(&settings.clis);
        *cache.0.lock().map_err(|e| e.to_string())? = Some(list.clone());
        Ok(list)
    })
    .await
}

/// Relance la détection d'une seule CLI et met le cache à jour.
#[tauri::command]
pub async fn test_cli(app: tauri::AppHandle, id: String) -> Result<CliInfo, String> {
    crate::blocking(move || {
        let cli = KNOWN
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| format!("CLI inconnue : {id}"))?;
        let settings = load_settings(&app)?;
        let setting = settings.clis.get(&id).cloned().unwrap_or_default();
        let info = detect_one(cli, home_dir().as_deref(), &setting);
        if let Some(list) = app
            .state::<CliCache>()
            .0
            .lock()
            .map_err(|e| e.to_string())?
            .as_mut()
            && let Some(slot) = list.iter_mut().find(|c| c.id == id)
        {
            *slot = info.clone();
        }
        Ok(info)
    })
    .await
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
    fn antigravity_est_connue_et_cherche_agy() {
        let c = KNOWN.iter().find(|c| c.id == "agy").unwrap();
        assert_eq!((c.exe, c.name), ("agy", "Antigravity (Gemini)"));
        assert!(known_ids().contains(&"agy") && known_ids().contains(&"gemini"));
        // Présence du fichier d'identifiants seulement (contenu non lu).
        let home = tmp("agy");
        std::fs::create_dir_all(home.join(".gemini")).unwrap();
        let ask = || auth_state(Some(&home), c.cred_file, c.env_var, &env_of(&[]));
        assert_eq!(ask(), AuthState::Disconnected);
        std::fs::write(home.join(".gemini/oauth_creds.json"), "").unwrap();
        assert_eq!(ask(), AuthState::Connected);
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
