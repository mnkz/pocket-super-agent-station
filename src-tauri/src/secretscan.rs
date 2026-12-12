//! Détecteur de secrets dans les diffs (M10.1) : fonctions pures, testées.
//! Aucun hook n'est installé dans le dépôt de l'utilisateur : le contrôle se
//! fait dans la vue diff et avant toute fusion faite par l'app.

use crate::git::FileDiff;
use regex::Regex;
use serde::Serialize;
use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;
use tauri::Manager;

/// Préfixe des erreurs de fusion bloquées : l'interface demande confirmation.
pub const BLOCK_PREFIX: &str = "SECRETS:";
/// Longueur minimale d'une valeur du coffre cherchée dans les diffs.
const VAULT_MIN: usize = 6;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub file: String,
    /// Ligne dans la nouvelle version du fichier.
    pub line: usize,
    /// Identifiant du type (traduit par l'interface).
    pub kind: String,
    /// Nom du secret du coffre, pour le type `vault`.
    pub name: Option<String>,
    /// Valeur masquée : jamais la valeur elle-même.
    pub masked: String,
}

struct Pattern {
    kind: &'static str,
    re: Regex,
    /// Groupe de capture portant la valeur (0 = tout).
    group: usize,
    /// Exige une forte entropie.
    entropy: bool,
}

static PATTERNS: LazyLock<Vec<Pattern>> = LazyLock::new(|| {
    let p = |kind, re: &str, group, entropy| Pattern {
        kind,
        re: Regex::new(re).expect("motif valide"),
        group,
        entropy,
    };
    vec![
        p("aws_key", r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b", 0, false),
        p("github_token", r"\bgh[pousr]_[A-Za-z0-9]{36,}\b", 0, false),
        p(
            "github_token",
            r"\bgithub_pat_[A-Za-z0-9_]{22,}\b",
            0,
            false,
        ),
        p("slack_token", r"\bxox[abprs]-[A-Za-z0-9-]{10,}", 0, false),
        p(
            "private_key",
            r"-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY(?: BLOCK)?-----",
            0,
            false,
        ),
        p("api_key", r"\bsk-[A-Za-z0-9_-]{20,}", 0, false),
        p("google_key", r"\bAIza[0-9A-Za-z_-]{35}\b", 0, false),
        p(
            "jwt",
            r"\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}",
            0,
            false,
        ),
        p(
            "url_password",
            r#"\b[a-zA-Z][a-zA-Z0-9+.-]*://[^\s:/@"'<>]+:([^\s@/"'<>]{3,})@[^\s"'<>]+"#,
            1,
            false,
        ),
        p(
            "assignment",
            r#"(?i)(?:password|passwd|pwd|secret|token|api[_-]?key|access[_-]?key|private[_-]?key)[\w.-]*["']?\s*[:=]\s*["']([^"'\s]{10,})["']"#,
            1,
            true,
        ),
    ]
});

/// Marqueurs d'exemple évidents, tolérés.
fn is_placeholder(value: &str) -> bool {
    let v = value.to_ascii_lowercase();
    const MARKS: [&str; 14] = [
        "example",
        "xxx",
        "your",
        "changeme",
        "change-me",
        "placeholder",
        "dummy",
        "sample",
        "redacted",
        "<",
        ">",
        "${",
        "{{",
        "...",
    ];
    MARKS.iter().any(|m| v.contains(m))
        || v.starts_with('$')
        || v.starts_with('%')
        || v.chars().all(|c| c == '*' || c == '•' || c == 'x')
}

/// Entropie de Shannon, en bits par caractère.
fn entropy(s: &str) -> f64 {
    let mut counts = std::collections::HashMap::new();
    let mut n = 0.0;
    for c in s.chars() {
        *counts.entry(c).or_insert(0.0) += 1.0;
        n += 1.0;
    }
    if n == 0.0 {
        return 0.0;
    }
    counts
        .values()
        .map(|c| {
            let p: f64 = c / n;
            -p * p.log2()
        })
        .sum()
}

fn mask(value: &str) -> String {
    let n = value.chars().count();
    if n >= 12 {
        let tail: String = value.chars().skip(n - 2).collect();
        format!("••••{tail}")
    } else {
        "••••".to_string()
    }
}

/// Fichiers ignorés : verrous de dépendances et binaires courants.
pub fn is_skipped(path: &str) -> bool {
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    if name.ends_with(".lock")
        || name.ends_with(".lockb")
        || matches!(
            name.as_str(),
            "package-lock.json" | "pnpm-lock.yaml" | "yarn.lock" | "go.sum" | "npm-shrinkwrap.json"
        )
    {
        return true;
    }
    let ext = Path::new(&name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    matches!(
        ext,
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "ico"
            | "bmp"
            | "pdf"
            | "zip"
            | "gz"
            | "tgz"
            | "7z"
            | "rar"
            | "exe"
            | "dll"
            | "so"
            | "dylib"
            | "wasm"
            | "woff"
            | "woff2"
            | "ttf"
            | "otf"
            | "eot"
            | "mp3"
            | "mp4"
            | "mov"
            | "avi"
            | "class"
            | "jar"
            | "bin"
            | "o"
            | "obj"
            | "pdb"
            | "sqlite"
            | "db"
            | "map"
    )
}

/// Découvertes sur une ligne : (type, nom du coffre, valeur trouvée).
fn scan_line(
    line: &str,
    vault: &[(String, String)],
) -> Vec<(&'static str, Option<String>, String)> {
    let mut out = Vec::new();
    for pat in PATTERNS.iter() {
        for caps in pat.re.captures_iter(line) {
            let Some(m) = caps.get(pat.group) else {
                continue;
            };
            let v = m.as_str();
            if is_placeholder(v) || is_placeholder(caps.get(0).map_or("", |m| m.as_str())) {
                continue;
            }
            if pat.entropy && (v.chars().count() < 10 || entropy(v) < 3.3) {
                continue;
            }
            out.push((pat.kind, None, v.to_string()));
        }
    }
    for (name, value) in vault {
        if value.chars().count() >= VAULT_MIN && line.contains(value.as_str()) {
            out.push(("vault", Some(name.clone()), value.clone()));
        }
    }
    out
}

/// Analyse le patch d'un fichier : seules les lignes ajoutées comptent.
pub fn scan_patch(file: &str, patch: &str, vault: &[(String, String)]) -> Vec<Finding> {
    if is_skipped(file) || patch.contains("GIT binary patch") {
        return Vec::new();
    }
    let hunk = Regex::new(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,\d+)? @@").expect("motif valide");
    let mut out = Vec::new();
    let mut seen: HashSet<(usize, &'static str, String)> = HashSet::new();
    let mut next = 0usize;
    let mut in_hunk = false;
    for text in patch.lines() {
        if let Some(c) = hunk.captures(text) {
            next = c[1].parse().unwrap_or(1);
            in_hunk = true;
            continue;
        }
        if !in_hunk || text.starts_with('\\') || text.starts_with('-') {
            continue;
        }
        let line_no = next;
        next += 1;
        let Some(added) = text.strip_prefix('+') else {
            continue;
        };
        for (kind, name, value) in scan_line(added, vault) {
            if !seen.insert((line_no, kind, value.clone())) {
                continue;
            }
            out.push(Finding {
                file: file.to_string(),
                line: line_no,
                kind: kind.to_string(),
                name,
                masked: mask(&value),
            });
        }
    }
    out
}

/// Analyse un diff complet.
pub fn scan_diff(files: &[FileDiff], vault: &[(String, String)]) -> Vec<Finding> {
    files
        .iter()
        .flat_map(|f| scan_patch(&f.path, &f.patch, vault))
        .collect()
}

/// Résumé lisible d'une liste de découvertes (sans valeur).
pub fn summary(findings: &[Finding]) -> String {
    findings
        .iter()
        .map(|f| match &f.name {
            Some(n) => format!("{}:{} ({} {n})", f.file, f.line, f.kind),
            None => format!("{}:{} ({})", f.file, f.line, f.kind),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Analyse le travail d'un worktree depuis sa base, avec les secrets du coffre
/// applicables au projet.
pub fn scan_worktree(
    conn: &std::sync::Mutex<rusqlite::Connection>,
    project_id: i64,
    worktree: &Path,
    base: &str,
) -> Result<Vec<Finding>, String> {
    let vault = {
        let c = conn.lock().map_err(|e| e.to_string())?;
        crate::secrets::resolve(&c, &crate::secrets::default_store(), project_id)?
    };
    let files = crate::git::diff_files(worktree, base)?;
    Ok(scan_diff(&files, &vault))
}

#[tauri::command]
pub async fn agent_secret_scan(
    app: tauri::AppHandle,
    agent_id: i64,
) -> Result<Vec<Finding>, String> {
    crate::blocking(move || {
        let db = app.state::<crate::projects::Db>();
        let (project_id, wt, base) = {
            let c = db.0.lock().map_err(|e| e.to_string())?;
            let a = crate::agents::get(&c, agent_id)?;
            (a.project_id, a.worktree_path, a.base_branch)
        };
        scan_worktree(&db.0, project_id, Path::new(&wt), &base)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    // Toutes les valeurs sont construites ici à partir de morceaux : aucun vrai secret
    // n'apparaît en clair dans le dépôt (et le détecteur ne se déclenche pas sur lui-même).
    fn rep(c: char, n: usize) -> String {
        std::iter::repeat_n(c, n).collect()
    }
    const RND: &str = "Zk9fQ2xPp7Vw3Rn8Tm4Yb6Hc1Js5Ld0GXe2Ua9Bo4Fi";

    fn patch(lines: &[&str]) -> String {
        let mut p = format!(
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,0 +1,{} @@\n",
            lines.len()
        );
        for l in lines {
            p.push('+');
            p.push_str(l);
            p.push('\n');
        }
        p
    }

    fn kinds(lines: &[&str]) -> Vec<String> {
        scan_patch("src/a.rs", &patch(lines), &[])
            .into_iter()
            .map(|f| f.kind)
            .collect()
    }

    #[test]
    fn cle_aws() {
        let k = format!("let k = \"AKIA{}\";", "Q7ZX3MPL9TR2WB5N");
        assert_eq!(kinds(&[&k]), vec!["aws_key"]);
        // Clé d'exemple de la doc AWS : tolérée.
        let ex = format!("AKIA{}", "IOSFODNN7EXAMPLE");
        assert!(kinds(&[&ex]).is_empty());
    }

    #[test]
    fn jetons_github() {
        let classic = format!("token: ghp_{}abcd", &RND[..32]);
        assert_eq!(kinds(&[&classic]), vec!["github_token"]);
        let fine = format!(
            "x = github_pat_{}",
            "11ABCDEFG0abcdefghijkl_MNOPQRSTUVWXYZ0123456789"
        );
        assert_eq!(kinds(&[&fine]), vec!["github_token"]);
        // Trop court : pas un jeton.
        assert!(kinds(&["ghp_court"]).is_empty());
    }

    #[test]
    fn jeton_slack() {
        let t = format!("SLACK=xoxb-{}-{}", "1234567890", "abcdefABCDEF");
        assert_eq!(kinds(&[&t]), vec!["slack_token"]);
        assert!(kinds(&["xoxb-<token>"]).is_empty());
    }

    #[test]
    fn cle_privee_pem() {
        let b = format!("-----BEGIN {} PRIVATE KEY-----", "RSA");
        assert_eq!(kinds(&[&b]), vec!["private_key"]);
        let b2 = format!("-----BEGIN {}PRIVATE KEY-----", "");
        assert_eq!(kinds(&[&b2]), vec!["private_key"]);
        // Une clé publique n'est pas un secret.
        let p = format!("-----BEGIN {} KEY-----", "PUBLIC");
        assert!(kinds(&[&p]).is_empty());
    }

    #[test]
    fn cles_api() {
        let sk = format!("key = sk-{}", &RND[..28]);
        assert_eq!(kinds(&[&sk]), vec!["api_key"]);
        let g = format!("k: AIza{}", &RND[..35]);
        assert_eq!(kinds(&[&g]), vec!["google_key"]);
        // Exemples et mots ordinaires.
        let ex = format!("sk-{}", "your-api-key-goes-here-1234");
        assert!(kinds(&[&ex]).is_empty());
        assert!(kinds(&["let task-name = \"sk-\";", "ask-me-anything-about-the-code"]).is_empty());
    }

    #[test]
    fn jeton_jwt() {
        let j = format!(
            "auth = {}.{}.{}",
            "eyJhbGciOiJIUzI1NiJ9", "eyJzdWIiOiJ0ZXN0MTIzIn0", "c2lnbmF0dXJlMTIzNDU2"
        );
        assert_eq!(kinds(&[&j]), vec!["jwt"]);
        assert!(kinds(&["eyJ.eyJ.x"]).is_empty());
    }

    #[test]
    fn url_avec_mot_de_passe() {
        let u = format!(
            "DATABASE_URL=postgres://admin:{}@db.internal:5432/app",
            "Qm8vT2xLp9"
        );
        assert_eq!(kinds(&[&u]), vec!["url_password"]);
        // Sans mot de passe, avec port, ou marqueur d'exemple.
        assert!(kinds(&["http://localhost:3000/api", "https://user@host/x"]).is_empty());
        assert!(
            kinds(&[
                "postgres://user:<password>@host/db",
                "redis://u:${REDIS_PASS}@h"
            ])
            .is_empty()
        );
        assert!(kinds(&["postgres://user:xxxxxx@host/db"]).is_empty());
    }

    #[test]
    fn affectation_a_forte_entropie() {
        let a = format!("password = \"{RND}\"");
        assert_eq!(kinds(&[&a]), vec!["assignment"]);
        let b = format!("\"api_key\": \"{RND}\"");
        assert_eq!(kinds(&[&b]), vec!["assignment"]);
        let c = format!("const SECRET_TOKEN = '{RND}';");
        assert_eq!(kinds(&[&c]), vec!["assignment"]);
        // Faible entropie, exemples, références d'environnement.
        let low = format!("password = \"{}\"", rep('a', 20));
        assert!(kinds(&[&low]).is_empty());
        assert!(
            kinds(&[
                "password = \"changeme-please\"",
                "token = \"<your-token-here>\""
            ])
            .is_empty()
        );
        assert!(
            kinds(&[
                "secret = \"${SECRET_FROM_ENV}\"",
                "password = \"xxxxxxxxxxxx\""
            ])
            .is_empty()
        );
        assert!(kinds(&["let token = parse(input);", "password: string;"]).is_empty());
    }

    #[test]
    fn valeur_exacte_du_coffre() {
        let vault = vec![("DB_PASS".to_string(), "hunter2-fake-pw".to_string())];
        let p = patch(&["const a = 1;", "connect(\"hunter2-fake-pw\");"]);
        let f = scan_patch("x.ts", &p, &vault);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].kind, "vault");
        assert_eq!(f[0].name.as_deref(), Some("DB_PASS"));
        assert_eq!(f[0].line, 2);
        assert!(!f[0].masked.contains("hunter"));
        // Trop courte pour être cherchée sans bruit.
        let short = vec![("S".to_string(), "abc".to_string())];
        assert!(scan_patch("x.ts", &patch(&["abc"]), &short).is_empty());
    }

    #[test]
    fn numeros_de_ligne_et_lignes_supprimees() {
        let k = format!("AKIA{}", "Q7ZX3MPL9TR2WB5N");
        let p = format!(
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -3,3 +10,4 @@\n ctx\n-old {k}\n+new\n+x = {k}\n ctx\n"
        );
        let f = scan_patch("f", &p, &[]);
        // La ligne supprimée ne compte pas ; ctx=10, new=11, ajout=12.
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].line, 12);
    }

    #[test]
    fn valeur_toujours_masquee() {
        let k = format!("AKIA{}", "Q7ZX3MPL9TR2WB5N");
        let f = scan_patch("f", &patch(&[&k]), &[]);
        assert_eq!(f[0].masked, "••••5N");
        assert!(!summary(&f).contains("Q7ZX"));
        let short = scan_line(
            "password = \"abcdefgh1234\"",
            &[("N".into(), "zzzzzz".into())],
        );
        assert!(short.iter().all(|(_, _, v)| v != "zzzzzz"));
        assert_eq!(mask("court"), "••••");
    }

    #[test]
    fn fichiers_ignores() {
        let k = format!("AKIA{}", "Q7ZX3MPL9TR2WB5N");
        for p in [
            "Cargo.lock",
            "web/pnpm-lock.yaml",
            "a/package-lock.json",
            "logo.png",
            "x\\y.WASM",
            "yarn.lock",
        ] {
            assert!(scan_patch(p, &patch(&[&k]), &[]).is_empty(), "{p}");
        }
        assert_eq!(scan_patch("notes.md", &patch(&[&k]), &[]).len(), 1);
        let bin = "diff --git a/i b/i\nGIT binary patch\nliteral 3\n";
        assert!(scan_patch("i", bin, &[]).is_empty());
    }

    #[test]
    fn plusieurs_fichiers() {
        let k = format!("AKIA{}", "Q7ZX3MPL9TR2WB5N");
        let mk = |path: &str| FileDiff {
            path: path.into(),
            status: crate::git::FileStatus::Added,
            insertions: 1,
            deletions: 0,
            patch: patch(&[&k]),
            truncated: false,
        };
        let f = scan_diff(&[mk("a.rs"), mk("Cargo.lock"), mk("b.rs")], &[]);
        assert_eq!(
            f.iter().map(|x| x.file.as_str()).collect::<Vec<_>>(),
            vec!["a.rs", "b.rs"]
        );
        assert!(summary(&f).contains("a.rs:1 (aws_key)"));
    }
}
