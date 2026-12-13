//! Quota réel de Claude Code (fenêtres 5 h et 7 j) via la `statusLine`.
//!
//! Claude Code envoie à la commande `statusLine` un JSON sur stdin ; pour les
//! abonnés, `rate_limits.five_hour` et `rate_limits.seven_day` y donnent
//! `used_percentage` et `resets_at` (epoch en secondes). Chaque session claude
//! lancée par l'app reçoit `--settings <fichier>` qui pointe cette commande sur
//! `psas.exe --statusline <agentId>` : un petit relais, traité dès le début de
//! `main`, qui ne transmet à l'app que `rate_limits` (jamais le transcript ni
//! le contenu), puis imprime une ligne de statut. Si l'utilisateur a sa
//! propre `statusLine` dans `~/.claude/settings.json` (lu, jamais modifié), le
//! relais l'exécute avec le même stdin et imprime sa sortie.
//!
//! Le relais ne bloque jamais : délais courts, aucune erreur visible.

use crate::mcp::{HttpResp, McpState};
use crate::usage::{RateSnapshot, RateWindow, store};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};

/// Chemin (sur le serveur local) où le relais dépose les quotas.
pub const ROUTE: &str = "/psas/statusline";
/// Variables d'environnement injectées dans les sessions claude.
pub const ENV_URL: &str = "PSAS_STATUSLINE_URL";
pub const ENV_TOKEN: &str = "PSAS_STATUSLINE_TOKEN";
/// Posée sur la commande de l'utilisateur : évite qu'un relais en lance un autre.
const ENV_GUARD: &str = "PSAS_STATUSLINE_RELAY";

const FIVE_HOUR_MINUTES: i64 = 300;
const SEVEN_DAY_MINUTES: i64 = 7 * 24 * 60;
const MAX_STDIN: u64 = 1 << 20;
const NET_TIMEOUT: Duration = Duration::from_millis(800);
const USER_CMD_TIMEOUT: Duration = Duration::from_millis(2000);

// ---------------------------------------------------------------------------
// Analyse du JSON

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Win {
    pub used_percentage: f64,
    /// Secondes depuis l'epoch.
    pub resets_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Report {
    pub five_hour: Option<Win>,
    pub seven_day: Option<Win>,
}

fn window(v: Option<&Value>) -> Option<Win> {
    let v = v?;
    let pct = v.get("used_percentage")?.as_f64()?;
    if !pct.is_finite() {
        return None;
    }
    let resets_at = v
        .get("resets_at")
        .and_then(|r| r.as_i64().or_else(|| r.as_f64().map(|f| f as i64)))
        .filter(|r| *r > 0);
    Some(Win {
        used_percentage: pct.max(0.0),
        resets_at,
    })
}

/// Extrait UNIQUEMENT `rate_limits` ; les fenêtres absentes restent à `None`.
pub fn parse(json: &str) -> Option<Report> {
    let v: Value = serde_json::from_str(json).ok()?;
    let rl = v.get("rate_limits")?;
    let r = Report {
        five_hour: window(rl.get("five_hour")),
        seven_day: window(rl.get("seven_day")),
    };
    (r.five_hour.is_some() || r.seven_day.is_some()).then_some(r)
}

/// Corps envoyé à l'app : même forme que l'entrée, réduite à `rate_limits`.
pub fn relay_body(r: &Report) -> String {
    let w = |w: &Win| json!({"used_percentage": w.used_percentage, "resets_at": w.resets_at});
    let mut rl = serde_json::Map::new();
    if let Some(x) = &r.five_hour {
        rl.insert("five_hour".into(), w(x));
    }
    if let Some(x) = &r.seven_day {
        rl.insert("seven_day".into(), w(x));
    }
    json!({"rate_limits": rl}).to_string()
}

/// Ligne de statut courte du relais (quand l'utilisateur n'a pas la sienne).
pub fn status_line(r: &Report) -> String {
    let mut parts = Vec::new();
    if let Some(w) = r.five_hour {
        parts.push(format!("5h {:.0}%", w.used_percentage));
    }
    if let Some(w) = r.seven_day {
        parts.push(format!("7d {:.0}%", w.used_percentage));
    }
    parts.join(" · ")
}

// ---------------------------------------------------------------------------
// Stockage

fn to_rate(w: Win, minutes: i64) -> RateWindow {
    RateWindow {
        used_percent: w.used_percentage,
        window_minutes: minutes,
        resets_at: w.resets_at,
    }
}

/// Instantané « quota rapporté par la CLI » : `primary` = 5 h, `secondary` = 7 j.
/// Une fenêtre absente du rapport garde l'ancienne valeur tant qu'elle n'est
/// pas remise à zéro.
pub fn snapshot(r: &Report, prev: Option<&RateSnapshot>, now_ms: i64) -> RateSnapshot {
    let keep = |w: Option<RateWindow>| w.filter(|w| w.resets_at.is_some_and(|t| t * 1000 > now_ms));
    RateSnapshot {
        ts: now_ms,
        primary: r
            .five_hour
            .map(|w| to_rate(w, FIVE_HOUR_MINUTES))
            .or_else(|| keep(prev.and_then(|p| p.primary))),
        secondary: r
            .seven_day
            .map(|w| to_rate(w, SEVEN_DAY_MINUTES))
            .or_else(|| keep(prev.and_then(|p| p.secondary))),
    }
}

/// Enregistre un rapport du relais comme quota de claude.
pub fn ingest_body(conn: &Connection, body: &str, now_ms: i64) -> Result<bool, String> {
    let Some(r) = parse(body) else {
        return Ok(false);
    };
    let prev = store::load_rate(conn, "claude")?;
    store::save_rate(conn, "claude", &snapshot(&r, prev.as_ref(), now_ms))?;
    Ok(true)
}

// ---------------------------------------------------------------------------
// Lancement des sessions claude

/// Commande `statusLine` : chemin entre guillemets, avec des `/` (valable sous
/// bash, qui fait tourner la commande sous Windows, comme sous cmd).
pub fn command_line(exe: &Path, agent_id: i64) -> String {
    let p = exe.to_string_lossy();
    let p = p.strip_prefix(r"\\?\").unwrap_or(&p).replace('\\', "/");
    format!("\"{p}\" --statusline {agent_id}")
}

/// Contenu du fichier passé à `--settings`.
#[cfg(test)]
pub fn settings_json(command: &str) -> String {
    settings_json_with(command, None)
}

/// Comme `settings_json`, avec en plus le hook du compacteur de sorties
/// (`PostToolUse` sur `Bash`) quand sa commande est donnée.
pub fn settings_json_with(command: &str, compact_hook: Option<&str>) -> String {
    let mut v = json!({"statusLine": {"type": "command", "command": command}});
    if let Some(h) = compact_hook {
        v["hooks"] = crate::compact::hooks_json(h);
    }
    v.to_string()
}

/// Écrit le fichier de réglages d'un agent et renvoie les arguments claude.
/// Un fichier plutôt qu'un JSON en ligne : aucun guillemet à échapper pour
/// cmd.exe, et un chemin avec espaces reste un seul argument.
pub fn launch_args(
    dir: &Path,
    exe: &Path,
    agent_id: i64,
    compact_hook: Option<&str>,
) -> Result<Vec<String>, String> {
    let dir = dir.join("statusline");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Statusline : {e}"))?;
    let file = dir.join(format!("{agent_id}.json"));
    std::fs::write(
        &file,
        settings_json_with(&command_line(exe, agent_id), compact_hook),
    )
    .map_err(|e| format!("Statusline : {e}"))?;
    Ok(vec![
        "--settings".into(),
        file.to_string_lossy().into_owned(),
    ])
}

/// Arguments et variables d'une session claude lancée par l'app.
pub type Injected = (Vec<String>, Vec<(String, String)>);

pub fn injection(app: &tauri::AppHandle, agent_id: i64) -> Result<Injected, String> {
    let state = app.state::<McpState>();
    let Some(port) = state.port() else {
        return Ok((Vec::new(), Vec::new()));
    };
    let Ok(exe) = std::env::current_exe() else {
        return Ok((Vec::new(), Vec::new()));
    };
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    // Compacteur de sorties : hook de ce lancement seulement, si le réglage est actif.
    let hook = {
        let db = app.state::<crate::projects::Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        crate::compact::enabled(&conn).then(|| {
            crate::compact::hook_command(
                &exe,
                &crate::compact::db_path(&dir),
                agent_id,
                crate::compact::configured_threshold(&conn),
            )
        })
    };
    let args = launch_args(&dir, &exe, agent_id, hook.as_deref())?;
    let env = vec![
        (
            ENV_URL.to_string(),
            format!("http://127.0.0.1:{port}{ROUTE}"),
        ),
        (ENV_TOKEN.to_string(), state.relay_token()),
    ];
    Ok((args, env))
}

// ---------------------------------------------------------------------------
// Serveur local

fn reply(status: u16, msg: &str) -> HttpResp {
    HttpResp {
        status,
        body: Some(json!({"error": msg}).to_string()),
    }
}

/// Contrôles d'accès : origine locale, POST, jeton du relais.
pub fn check(
    state: &McpState,
    method: &str,
    origin: Option<&str>,
    auth: Option<&str>,
) -> Result<(), HttpResp> {
    if !crate::mcp::origin_ok(origin) {
        return Err(reply(403, "Origin non autorisée"));
    }
    let bearer = auth
        .and_then(|h| h.trim().split_once(' '))
        .filter(|(s, _)| s.eq_ignore_ascii_case("bearer"))
        .map(|(_, t)| t.trim());
    if bearer != Some(state.relay_token().as_str()) {
        return Err(reply(401, "Jeton absent ou invalide"));
    }
    if method != "POST" {
        return Err(reply(405, "POST uniquement"));
    }
    Ok(())
}

pub fn serve(
    app: &tauri::AppHandle,
    method: &str,
    origin: Option<&str>,
    auth: Option<&str>,
    body: &str,
) -> HttpResp {
    if let Err(r) = check(&app.state::<McpState>(), method, origin, auth) {
        return r;
    }
    let saved = {
        let db = app.state::<crate::projects::Db>();
        match db.0.lock() {
            Ok(conn) => ingest_body(&conn, body, crate::usage::ingest::now_ms()),
            Err(_) => Err("Base verrouillée".into()),
        }
    };
    match saved {
        Ok(true) => {
            let _ = app.emit("usage-changed", ());
            crate::alerts::on_usage_changed(app);
            HttpResp {
                status: 200,
                body: Some("{}".into()),
            }
        }
        Ok(false) => HttpResp {
            status: 200,
            body: Some("{}".into()),
        },
        Err(e) => reply(500, &e),
    }
}

// ---------------------------------------------------------------------------
// Relais (`psas.exe --statusline <agentId>`)

/// Vrai si le processus est un relais : il a alors tout fait et `main` doit
/// quitter sans ouvrir de fenêtre.
pub fn relay_main() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("--statusline") {
        return false;
    }
    relay(&args);
    true
}

fn relay(_args: &[String]) {
    let mut input = String::new();
    let _ = std::io::stdin().take(MAX_STDIN).read_to_string(&mut input);
    let report = parse(&input);
    // Envoi en parallèle de la commande de l'utilisateur ; les délais du
    // socket bornent la durée.
    let sender = report.map(|r| {
        let body = relay_body(&r);
        std::thread::spawn(move || {
            let _ = post(&body);
        })
    });
    let user = user_command().and_then(|c| run_user_command(&c, &input));
    let out = match user {
        Some(text) if !text.trim().is_empty() => text,
        _ => report.map(|r| status_line(&r)).unwrap_or_default(),
    };
    let mut so = std::io::stdout();
    let _ = so.write_all(out.as_bytes());
    let _ = so.flush();
    if let Some(h) = sender {
        let _ = h.join();
    }
}

fn post(body: &str) -> Option<()> {
    use std::net::{TcpStream, ToSocketAddrs};
    let url = std::env::var(ENV_URL).ok()?;
    let token = std::env::var(ENV_TOKEN).ok()?;
    let rest = url.strip_prefix("http://")?;
    let (host, path) = rest.split_once('/')?;
    let addr = host.to_socket_addrs().ok()?.next()?;
    let mut s = TcpStream::connect_timeout(&addr, NET_TIMEOUT).ok()?;
    s.set_write_timeout(Some(NET_TIMEOUT)).ok()?;
    s.set_read_timeout(Some(NET_TIMEOUT)).ok()?;
    let req = format!(
        "POST /{path} HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).ok()?;
    let mut sink = [0u8; 256];
    let _ = s.read(&mut sink);
    Some(())
}

/// `statusLine.command` de `~/.claude/settings.json` (lecture seule).
fn user_command() -> Option<String> {
    if std::env::var_os(ENV_GUARD).is_some() {
        return None;
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    let text = std::fs::read_to_string(PathBuf::from(home).join(".claude/settings.json")).ok()?;
    user_command_from(&text)
}

/// Commande de type `command` d'un `settings.json` ; jamais notre propre relais.
pub fn user_command_from(settings: &str) -> Option<String> {
    let v: Value = serde_json::from_str(settings).ok()?;
    let sl = v.get("statusLine")?;
    if sl.get("type").and_then(Value::as_str) != Some("command") {
        return None;
    }
    let c = sl.get("command")?.as_str()?.trim();
    (!c.is_empty() && !c.contains("--statusline")).then(|| c.to_string())
}

fn shell_command(cmd: &str) -> std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
        let bash = ["bin", "usr/bin"]
            .iter()
            .map(|d| PathBuf::from(&pf).join("Git").join(d).join("bash.exe"))
            .find(|p| p.is_file());
        let mut c = match bash {
            Some(b) => {
                let mut c = std::process::Command::new(b);
                c.arg("-c").arg(cmd);
                c
            }
            None => {
                let mut c = std::process::Command::new(
                    std::env::var_os("COMSPEC").unwrap_or_else(|| "cmd.exe".into()),
                );
                c.arg("/d").arg("/c").raw_arg(cmd);
                c
            }
        };
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        c
    }
    #[cfg(not(windows))]
    {
        let mut c = std::process::Command::new("sh");
        c.arg("-c").arg(cmd);
        c
    }
}

fn run_user_command(cmd: &str, input: &str) -> Option<String> {
    use std::process::Stdio;
    let mut child = shell_command(cmd)
        .env(ENV_GUARD, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let data = input.to_string();
    std::thread::spawn(move || {
        let _ = stdin.write_all(data.as_bytes());
    });
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stdout.read_to_string(&mut s);
        s
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < USER_CMD_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    reader.join().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::quota;

    const FULL: &str = r#"{"session_id":"s","transcript_path":"C:/secret/t.jsonl","model":{"id":"claude-sonnet-5-5"},
        "rate_limits":{"five_hour":{"used_percentage":42.5,"resets_at":1800000000},
        "seven_day":{"used_percentage":18,"resets_at":1800500000}}}"#;

    #[test]
    fn analyse_fenetres_presentes_et_absentes() {
        let r = parse(FULL).unwrap();
        assert_eq!(r.five_hour.unwrap().used_percentage, 42.5);
        assert_eq!(r.five_hour.unwrap().resets_at, Some(1_800_000_000));
        assert_eq!(r.seven_day.unwrap().used_percentage, 18.0);
        let only5 =
            r#"{"rate_limits":{"five_hour":{"used_percentage":10,"resets_at":1800000000}}}"#;
        let r = parse(only5).unwrap();
        assert!(r.five_hour.is_some() && r.seven_day.is_none());
        assert!(parse(r#"{"rate_limits":{}}"#).is_none());
        assert!(parse(r#"{"model":{"id":"x"}}"#).is_none());
        assert!(parse("pas du json").is_none());
        // Fenêtre sans pourcentage : ignorée.
        assert!(parse(r#"{"rate_limits":{"five_hour":{"resets_at":1}}}"#).is_none());
    }

    #[test]
    fn le_relais_ne_transmet_que_les_quotas() {
        let body = relay_body(&parse(FULL).unwrap());
        assert!(
            !body.contains("transcript") && !body.contains("session") && !body.contains("model")
        );
        assert_eq!(parse(&body), parse(FULL));
        assert_eq!(status_line(&parse(FULL).unwrap()), "5h 42% · 7d 18%");
    }

    #[test]
    fn commande_et_reglages_pour_chemin_avec_espaces() {
        let cmd = command_line(Path::new(r"C:\Program Files\Pocket Station\psas.exe"), 7);
        assert_eq!(
            cmd,
            "\"C:/Program Files/Pocket Station/psas.exe\" --statusline 7"
        );
        let v: Value = serde_json::from_str(&settings_json(&cmd)).unwrap();
        assert_eq!(v["statusLine"]["type"], "command");
        assert_eq!(v["statusLine"]["command"], cmd.as_str());
        let tmp = std::env::temp_dir().join(format!("psas-sl-{}", std::process::id()));
        let args = launch_args(
            &tmp.join("data dir"),
            Path::new(r"C:\a b\psas.exe"),
            3,
            None,
        )
        .unwrap();
        assert_eq!(args[0], "--settings");
        let written = std::fs::read_to_string(&args[1]).unwrap();
        assert!(written.contains("--statusline 3"));
        assert!(args[1].contains("data dir"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn statusline_de_l_utilisateur() {
        let s = r#"{"statusLine":{"type":"command","command":" bash ~/s.sh "}}"#;
        assert_eq!(user_command_from(s).as_deref(), Some("bash ~/s.sh"));
        assert!(user_command_from(r#"{"statusLine":{"type":"text"}}"#).is_none());
        assert!(user_command_from(r#"{"model":"x"}"#).is_none());
        let own = r#"{"statusLine":{"type":"command","command":"\"x/psas.exe\" --statusline 1"}}"#;
        assert!(user_command_from(own).is_none());
    }

    #[test]
    fn controles_d_acces() {
        let st = McpState::default();
        let tok = st.relay_token();
        let ok = format!("Bearer {tok}");
        assert!(check(&st, "POST", None, Some(&ok)).is_ok());
        assert_eq!(check(&st, "POST", None, None).unwrap_err().status, 401);
        assert_eq!(
            check(&st, "POST", None, Some("Bearer x"))
                .unwrap_err()
                .status,
            401
        );
        assert_eq!(check(&st, "GET", None, Some(&ok)).unwrap_err().status, 405);
        assert_eq!(
            check(&st, "POST", Some("https://evil.example"), Some(&ok))
                .unwrap_err()
                .status,
            403
        );
    }

    #[test]
    fn ingestion_donne_un_pourcentage_pour_claude() {
        use crate::settings::Settings;
        use crate::usage::{UsageEvent, share};
        let conn = Connection::open_in_memory().unwrap();
        store::init(&conn).unwrap();
        let now = 1_799_990_000_000_i64;
        // 2 USD dépensés dans les 5 h : capacité = 2 / 42,5 %.
        store::upsert_event(
            &conn,
            &UsageEvent {
                cli_id: "claude".into(),
                session_id: "s".into(),
                cwd: "D:/p".into(),
                model: "claude-sonnet-4-5".into(),
                ts: now - 1000,
                input: 1_000_000,
                output: 0,
                cache_read: 0,
                cache_write: 0,
                dedup_key: "a".into(),
            },
        )
        .unwrap();
        assert!(ingest_body(&conn, FULL, now).unwrap());
        assert!(!ingest_body(&conn, "{}", now).unwrap());
        let st = quota::status(&conn, &Settings::default(), now).unwrap();
        let q = st.iter().find(|q| q.cli_id == "claude").unwrap();
        assert_eq!(q.source, quota::Source::Cli);
        assert!(!q.stale);
        assert_eq!(q.windows.len(), 2);
        let caps = share::capacities(&conn, &Settings::default(), &st, now).unwrap();
        let c = &caps["claude"];
        let spend = quota::window_usage(
            &conn,
            "claude",
            crate::settings::BudgetUnit::Usd,
            quota::FIVE_HOURS_MS,
            now,
        )
        .unwrap()
        .0;
        let s = share::share(spend, c, None).unwrap();
        assert!((s.percent - 42.5).abs() < 0.01, "{}", s.percent);
        // Un rapport sans 7 j garde le 7 j connu ; périmé après le reset.
        let only5 =
            r#"{"rate_limits":{"five_hour":{"used_percentage":50,"resets_at":1800000000}}}"#;
        ingest_body(&conn, only5, now + 10).unwrap();
        let snap = store::load_rate(&conn, "claude").unwrap().unwrap();
        assert_eq!(snap.primary.unwrap().used_percent, 50.0);
        assert_eq!(snap.secondary.unwrap().used_percent, 18.0);
        let later = 1_800_000_001_000;
        let st = quota::status(&conn, &Settings::default(), later).unwrap();
        assert!(st.iter().find(|q| q.cli_id == "claude").unwrap().stale);
    }
}
