//! Journal local de l'app : `<données>/logs/psas-AAAA-MM-JJ.log` (date UTC), sept
//! jours conservés. Niveaux `INFO` (événements clés), `WARN` et `ERROR`. Chaque
//! ligne passe par `redact` : le dossier personnel devient `~`, les clés et
//! jetons sont masqués. Le journal ne contient jamais de texte de conversation.

use regex::Regex;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Nombre de jours de journal gardés (aujourd'hui compris).
pub const KEEP_DAYS: i64 = 7;
/// Longueur maximale d'une ligne (caractères).
const MAX_LINE: usize = 1500;

static DIR: OnceLock<PathBuf> = OnceLock::new();
static WRITE: Mutex<()> = Mutex::new(());

fn now_ms() -> i64 {
    crate::usage::ingest::now_ms()
}

/// Démarre le journal dans `<data_dir>/logs` et purge les fichiers trop anciens.
pub fn init(data_dir: &Path) {
    let dir = data_dir.join("logs");
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    rotate(&dir, now_ms().div_euclid(86_400_000));
    let _ = DIR.set(dir);
    info(format!("Lancement de PSAS v{}", env!("CARGO_PKG_VERSION")));
}

/// Dossier des journaux (une fois le journal démarré).
pub fn logs_dir() -> Option<PathBuf> {
    DIR.get().cloned()
}

pub fn info(msg: impl AsRef<str>) {
    write("INFO", msg.as_ref());
}

pub fn warn(msg: impl AsRef<str>) {
    write("WARN", msg.as_ref());
}

pub fn error(msg: impl AsRef<str>) {
    write("ERROR", msg.as_ref());
}

fn write(level: &str, msg: &str) {
    let Some(dir) = DIR.get() else { return };
    let ms = now_ms();
    append(dir, ms, &format_line(ms, level, msg));
}

fn file_name(day: i64) -> String {
    format!("psas-{}.log", crate::usage::dashboard::civil_from_days(day))
}

/// `2026-12-14T10:11:12Z WARN message`, sur une seule ligne et sans donnée perso.
fn format_line(ms: i64, level: &str, msg: &str) -> String {
    let secs = ms.div_euclid(1000);
    let day = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let flat = redact(&msg.replace(['\r', '\n'], " ⏎ "));
    let text: String = flat.chars().take(MAX_LINE).collect();
    format!(
        "{}T{:02}:{:02}:{:02}Z {level} {text}",
        crate::usage::dashboard::civil_from_days(day),
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn append(dir: &Path, ms: i64, line: &str) {
    let Ok(_guard) = WRITE.lock() else { return };
    let path = dir.join(file_name(ms.div_euclid(86_400_000)));
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

/// Vrai pour un fichier `psas-AAAA-MM-JJ.log` antérieur aux `KEEP_DAYS` derniers jours.
fn is_stale(name: &str, today: i64) -> bool {
    let Some(date) = name
        .strip_prefix("psas-")
        .and_then(|n| n.strip_suffix(".log"))
    else {
        return false;
    };
    let ok = date.len() == 10
        && date.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        });
    // Dates ISO : l'ordre alphabétique est l'ordre chronologique.
    ok && date < crate::usage::dashboard::civil_from_days(today - (KEEP_DAYS - 1)).as_str()
}

fn rotate(dir: &Path, today: i64) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if is_stale(&e.file_name().to_string_lossy(), today) {
            let _ = fs::remove_file(e.path());
        }
    }
}

/// Les `n` dernières lignes des journaux, de la plus ancienne à la plus récente.
pub fn tail(n: usize) -> Vec<String> {
    DIR.get().map(|d| tail_in(d, n)).unwrap_or_default()
}

pub fn tail_in(dir: &Path, n: usize) -> Vec<String> {
    let mut files: Vec<String> = fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|f| f.starts_with("psas-") && f.ends_with(".log"))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    let mut out: Vec<String> = Vec::new();
    for f in files.iter().rev() {
        let text = fs::read_to_string(dir.join(f)).unwrap_or_default();
        let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
        lines.append(&mut out);
        out = lines;
        if out.len() >= n {
            break;
        }
    }
    let skip = out.len().saturating_sub(n);
    out.split_off(skip)
}

// ---------- Anonymisation ----------

fn secret_patterns() -> &'static [(Regex, &'static str)] {
    static P: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    P.get_or_init(|| {
        let list: [(&str, &str); 11] = [
            (
                r#"(?i)\b(token|secret|password|passwd|api[_-]?key|authorization)(\s*[:=]\s*)[^\s,;"']+"#,
                "${1}${2}***",
            ),
            (r"(?i)\bbearer\s+[A-Za-z0-9._~+/=-]{6,}", "Bearer ***"),
            (r"\b(?:sk|pk|rk)-[A-Za-z0-9_-]{6,}", "***"),
            (r"\bgh[pousr]_[A-Za-z0-9]{10,}", "***"),
            (r"\bgithub_pat_[A-Za-z0-9_]{10,}", "***"),
            (r"\bxox[abprs]-[A-Za-z0-9-]{6,}", "***"),
            (r"\b(?:AKIA|ASIA)[0-9A-Z]{12,}", "***"),
            (
                r"\beyJ[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{4,}(?:\.[A-Za-z0-9_-]*)?",
                "***",
            ),
            (
                r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+",
                "<e-mail>",
            ),
            (r"[A-Za-z0-9_+=-]{32,}", "***"),
            // Dossier utilisateur d'une autre session ou d'un autre système.
            (
                r#"(?i)\b[A-Z]:[\\/]+Users[\\/]+[^\\/"'<>|:*?\r\n]+|/(?:Users|home)/[^/\s"']+"#,
                "~",
            ),
        ];
        list.iter()
            .filter_map(|(p, r)| Regex::new(p).ok().map(|re| (re, *r)))
            .collect()
    })
}

/// Expression qui reconnaît le dossier personnel `home`, quel que soit le
/// séparateur (`\` ou `/`) et la casse.
fn home_regex(home: &str) -> Option<Regex> {
    let home = home.trim_end_matches(['\\', '/']);
    if home.len() < 4 {
        return None;
    }
    let body: String = home
        .chars()
        .map(|c| match c {
            '\\' | '/' => r"[\\/]+".to_string(),
            c => regex::escape(&c.to_string()),
        })
        .collect();
    Regex::new(&format!("(?i){body}")).ok()
}

/// Remplace le dossier personnel par `~`, puis masque tout ce qui ressemble à une
/// clé, un jeton ou une adresse e-mail.
pub fn redact_with(text: &str, home: Option<&Regex>) -> String {
    let mut out = match home {
        Some(re) => re.replace_all(text, "~").into_owned(),
        None => text.to_string(),
    };
    for (re, rep) in secret_patterns() {
        out = re.replace_all(&out, *rep).into_owned();
    }
    out
}

pub fn redact(text: &str) -> String {
    static HOME: OnceLock<Option<Regex>> = OnceLock::new();
    let re =
        HOME.get_or_init(|| crate::clis::home_dir().and_then(|h| home_regex(&h.to_string_lossy())));
    redact_with(text, re.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_garde_sept_jours() {
        let today = 20_000;
        let name = |d: i64| file_name(d);
        assert!(!is_stale(&name(today), today));
        assert!(!is_stale(&name(today - 6), today));
        assert!(is_stale(&name(today - 7), today));
        assert!(is_stale(&name(today - 400), today));
        assert!(!is_stale("autre.log", today));
        assert!(!is_stale("psas-xxxx.log", today));
    }

    #[test]
    fn ecriture_rotation_et_fin_de_journal() {
        let dir = std::env::temp_dir().join(format!("psas-applog-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let now = 1_800_000_000_000_i64;
        let day = now.div_euclid(86_400_000);
        fs::write(dir.join(file_name(day - 9)), "vieux\n").unwrap();
        fs::write(dir.join(file_name(day - 1)), "hier 1\nhier 2\n").unwrap();
        append(&dir, now, &format_line(now, "WARN", "bonjour\nmonde"));
        rotate(&dir, day);
        assert!(!dir.join(file_name(day - 9)).exists());
        let last = tail_in(&dir, 2);
        assert_eq!(last.len(), 2);
        assert_eq!(last[0], "hier 2");
        assert!(last[1].contains(" WARN bonjour ⏎ monde"), "{last:?}");
        assert_eq!(tail_in(&dir, 50).len(), 3);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn anonymisation_des_chemins_et_des_secrets() {
        let home = home_regex(r"C:\Users\Jean Dupont").unwrap();
        let r = |s: &str| redact_with(s, Some(&home));
        assert_eq!(
            r(r"ouvre c:/users/jean dupont/code/x et C:\Users\Jean Dupont\y"),
            r"ouvre ~/code/x et ~\y"
        );
        assert_eq!(r(r"D:\Users\Autre Nom\repo"), r"~\repo");
        assert_eq!(r("/home/alice/projet"), "~/projet");
        for secret in [
            "sk-ant-api03-ABCDEFGH1234",
            "ghp_abcdefghijklmnop1234",
            "xoxb-1234-abcdef",
            "AKIAABCDEFGHIJKLMNOP",
            "Bearer abcdef123456",
            "eyJhbGciOiJIUzI1.eyJzdWIiOiIx.abc",
            "a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6",
        ] {
            let out = r(&format!("avant {secret} après"));
            assert!(!out.contains(&secret[secret.len() - 8..]), "{out}");
            assert!(
                out.starts_with("avant ") && out.ends_with(" après"),
                "{out}"
            );
        }
        assert!(!r("contact: bob@example.com").contains("bob"));
        assert_eq!(r("token=abc123 ok"), "token=*** ok");
        assert_eq!(r("task-1 disk-usage"), "task-1 disk-usage");
    }
}
