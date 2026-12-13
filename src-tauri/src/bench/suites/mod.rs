//! Suites externes du banc : `ponytail` (banc agentique de DietrichGebert/ponytail,
//! MIT) et `swebench` (échantillon de SWE-bench Verified). Elles passent par la
//! même matrice CLI × variante × répétition et le même critère réussite/échec
//! que la suite `shop`, mais leur dépôt de départ et leurs vérifications sont
//! récupérés à la demande (réseau) dans un cache épinglé, jamais embarqués.

pub(crate) mod ponytail;
pub(crate) mod swebench;

use super::tasks::Task;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const PONYTAIL: &str = "ponytail";
pub const SWEBENCH: &str = "swebench";

const HELPER: &str = include_str!("../../../bench/suites/helper.py");

/// Dossiers utilisés par les suites externes.
#[derive(Debug, Clone, Default)]
pub struct Env {
    /// `<dossier de base>/bench-cache` : sources épinglées, instances, caches uv.
    pub cache_dir: PathBuf,
}

/// Résultat de la notation d'une exécution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evaluation {
    pub ok: bool,
    /// Vérifications en échec, lisibles.
    pub detail: String,
    /// Lignes de code source ajoutées (diff git hors tests).
    pub src_loc: Option<i64>,
}

pub fn is_external(task: &Task) -> bool {
    task.suite == PONYTAIL || task.suite == SWEBENCH
}

/// Tâches des suites externes (métadonnées seules : rien n'est téléchargé).
pub fn tasks() -> Vec<Task> {
    let mut v = ponytail::tasks();
    v.extend(swebench::tasks());
    v
}

/// Identifiant natif de la suite (sans le préfixe `ponytail-` / `swebench-`).
pub fn native_id(task: &Task) -> &str {
    task.id
        .strip_prefix(&format!("{}-", task.suite))
        .unwrap_or(&task.id)
}

/// Prépare le dépôt de départ dans `dir` et renvoie la tâche avec son prompt.
pub fn prepare(task: &Task, dir: &Path, env: &Env) -> Result<Task, String> {
    let mut t = task.clone();
    t.prompt = match task.suite.as_str() {
        PONYTAIL => ponytail::prepare(task, dir, env)?,
        SWEBENCH => swebench::prepare(task, dir, env)?,
        s => return Err(format!("Suite inconnue : {s}")),
    };
    git_snapshot(dir)?;
    Ok(t)
}

/// Enregistre l'état courant comme base du diff (après les fichiers du plan).
pub fn rebase(dir: &Path) -> Result<(), String> {
    git_snapshot(dir)
}

/// Solution de référence (CLI factice).
pub fn gold(task: &Task, dir: &Path, env: &Env) -> Result<(), String> {
    match task.suite.as_str() {
        PONYTAIL => ponytail::gold(task, dir, env),
        SWEBENCH => swebench::gold(task, dir, env),
        s => Err(format!("Suite inconnue : {s}")),
    }
}

/// Note l'exécution : vérifications cachées de la suite.
pub fn evaluate(task: &Task, dir: &Path, env: &Env) -> Evaluation {
    let r = match task.suite.as_str() {
        PONYTAIL => ponytail::evaluate(task, dir, env),
        SWEBENCH => swebench::evaluate(task, dir, env),
        s => Err(format!("Suite inconnue : {s}")),
    };
    r.unwrap_or_else(|e| Evaluation {
        ok: false,
        detail: e,
        src_loc: None,
    })
}

// ---- Outils communs ----

fn python_program() -> &'static str {
    if cfg!(windows) { "python" } else { "python3" }
}

fn quiet(c: &mut Command) -> &mut Command {
    c.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

fn tail(s: &str, max: usize) -> String {
    let t = s.trim();
    let n = t.chars().count();
    if n <= max {
        t.to_string()
    } else {
        t.chars().skip(n - max).collect()
    }
}

/// Lance l'aide Python (`python -I -B`) et renvoie le JSON de sa dernière ligne.
pub(crate) fn helper(env: &Env, args: &[&str]) -> Result<serde_json::Value, String> {
    let dir = env.cache_dir.join("helper");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Cache du banc : {e}"))?;
    let script = dir.join("helper.py");
    if std::fs::read_to_string(&script).ok().as_deref() != Some(HELPER) {
        std::fs::write(&script, HELPER).map_err(|e| format!("Cache du banc : {e}"))?;
    }
    let mut c = Command::new(python_program());
    c.args(["-I", "-B"]).arg(&script).args(args);
    let o = quiet(&mut c)
        .output()
        .map_err(|e| format!("Python introuvable : {e}"))?;
    let stdout = String::from_utf8_lossy(&o.stdout);
    if !o.status.success() {
        return Err(format!(
            "Aide Python en échec : {}",
            tail(&String::from_utf8_lossy(&o.stderr), 400)
        ));
    }
    stdout
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .and_then(|l| serde_json::from_str(l).ok())
        .ok_or_else(|| {
            format!(
                "Réponse illisible de l'aide Python : {}",
                tail(&stdout, 200)
            )
        })
}

/// `git` dans `dir` (sans conversion de fins de ligne), sortie standard.
pub(crate) fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut c = Command::new("git");
    c.args([
        "-c",
        "core.autocrlf=false",
        "-c",
        "core.longpaths=true",
        "-c",
        "user.email=bench@local",
        "-c",
        "user.name=bench",
    ])
    .args(args)
    .current_dir(dir);
    let o = quiet(&mut c)
        .output()
        .map_err(|e| format!("git introuvable : {e}"))?;
    if !o.status.success() {
        return Err(format!(
            "git {} : {}",
            args.first().copied().unwrap_or(""),
            tail(&String::from_utf8_lossy(&o.stderr), 300)
        ));
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Commit de base : le diff de fin d'exécution part de cet état.
fn git_snapshot(dir: &Path) -> Result<(), String> {
    if !dir.join(".git").exists() {
        git(dir, &["init", "-q"])?;
    }
    git(dir, &["add", "-A"])?;
    git(
        dir,
        &["commit", "-q", "--allow-empty", "-m", "base", "--no-verify"],
    )?;
    Ok(())
}

/// Diff de ce que l'agent a changé depuis la base (fichiers de cache exclus).
pub(crate) fn git_diff(dir: &Path) -> Result<String, String> {
    git(dir, &["add", "-A"])?;
    git(
        dir,
        &[
            "diff",
            "--cached",
            "HEAD",
            "--",
            ".",
            ":(exclude)**/__pycache__/**",
            ":(exclude)*.pyc",
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_suites_externes_sont_listees_sans_reseau() {
        let all = tasks();
        assert_eq!(all.len(), 19 + 20);
        let mut ids: Vec<&str> = all.iter().map(|t| t.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), all.len(), "identifiants en double");
        for t in &all {
            assert!(is_external(t), "{}", t.id);
            assert!(!t.title.fr.is_empty() && !t.title.en.is_empty() && t.est_tokens > 0);
            assert!(t.id.starts_with(&format!("{}-", t.suite)), "{}", t.id);
            assert!(t.files.is_empty() && t.validate.is_empty());
        }
        assert!(
            all.iter()
                .any(|t| t.suite == PONYTAIL && native_id(t) == "safe-path")
        );
    }

    #[test]
    fn git_diff_ignore_les_caches_python() {
        let d = std::env::temp_dir().join(format!("psas-suites-diff-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("pkg/__pycache__")).unwrap();
        std::fs::write(d.join("a.py"), "x = 1\n").unwrap();
        git_snapshot(&d).unwrap();
        std::fs::write(d.join("a.py"), "x = 2\n").unwrap();
        std::fs::write(d.join("pkg/__pycache__/m.pyc"), "junk").unwrap();
        let diff = git_diff(&d).unwrap();
        assert!(diff.contains("+x = 2") && !diff.contains("pyc"), "{diff}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
