//! Tâches du banc : fichiers JSON embarqués. Chaque tâche décrit un petit
//! dépôt synthétique (généré par le code, sans réseau), un prompt et des
//! vérifications de succès.

use serde::{Deserialize, Serialize};
use std::path::{Component, Path};

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct FileSpec {
    pub path: String,
    pub content: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Title {
    pub fr: String,
    pub en: String,
}

/// Vérification de succès, évaluée après la CLI.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Check {
    FileContains {
        path: String,
        text: String,
    },
    FileNotContains {
        path: String,
        text: String,
    },
    FileExists {
        path: String,
    },
    /// Le texte (insensible à la casse) figure dans la sortie de la CLI.
    OutputContains {
        text: String,
    },
    /// Programme lancé dans le dépôt : succès si le code de sortie est 0.
    Command {
        program: String,
        #[serde(default)]
        args: Vec<String>,
        /// Programme absent de la machine : la vérification est ignorée (les
        /// vérifications déclaratives de la tâche restent seules juges).
        #[serde(default)]
        optional: bool,
    },
}

/// Données de la « CLI factice » (debug seulement).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FakeSpec {
    pub solution: Vec<FileSpec>,
    pub baseline_fails: bool,
    pub answer: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub title: Title,
    /// `mechanical` (renommer, doc, format) ou `reasoning` : le levier `routing`
    /// envoie les tâches mécaniques sur le modèle `light`.
    pub kind: String,
    /// Jeu de tâches : `mini` (petits dépôts JS) ou `shop` (dépôt réaliste).
    #[serde(default = "default_suite")]
    pub suite: String,
    pub prompt: String,
    pub files: Vec<FileSpec>,
    #[serde(default)]
    pub test_command: Option<String>,
    pub validate: Vec<Check>,
    /// Tokens attendus pour une exécution (cache compris), pour l'estimation.
    pub est_tokens: u64,
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
    #[serde(default)]
    pub fake: FakeSpec,
}

fn default_timeout() -> u64 {
    600
}

fn default_suite() -> String {
    "mini".into()
}

const RAW: &[&str] = &[
    include_str!("../../bench/tasks/fix-bug.json"),
    include_str!("../../bench/tasks/add-function.json"),
    include_str!("../../bench/tasks/rename-api.json"),
    include_str!("../../bench/tasks/code-question.json"),
];

/// Chemin relatif sûr : ni absolu, ni `..`.
fn safe_rel(p: &str) -> bool {
    let path = Path::new(p);
    !p.is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

pub fn parse_task(raw: &str) -> Result<Task, String> {
    let t: Task = serde_json::from_str(raw).map_err(|e| format!("Tâche du banc invalide : {e}"))?;
    if t.id.trim().is_empty() || t.validate.is_empty() || t.files.is_empty() {
        return Err(format!("Tâche du banc incomplète : {}", t.id));
    }
    let paths = t
        .files
        .iter()
        .map(|f| f.path.as_str())
        .chain(t.fake.solution.iter().map(|f| f.path.as_str()));
    for p in paths {
        if !safe_rel(p) {
            return Err(format!("Chemin non autorisé dans la tâche {} : {p}", t.id));
        }
    }
    Ok(t)
}

pub fn load_all() -> Result<Vec<Task>, String> {
    let mut out: Vec<Task> = Vec::new();
    for raw in RAW {
        let t = parse_task(raw)?;
        if out.iter().any(|o| o.id == t.id) {
            return Err(format!("Identifiant de tâche en double : {}", t.id));
        }
        out.push(t);
    }
    for t in super::fixture::shop_tasks() {
        if out.iter().any(|o| o.id == t.id) {
            return Err(format!("Identifiant de tâche en double : {}", t.id));
        }
        out.push(t);
    }
    Ok(out)
}

/// Écrit les fichiers dans `dir` (créé au besoin).
pub fn write_files(dir: &Path, files: &[FileSpec]) -> Result<(), String> {
    for f in files {
        if !safe_rel(&f.path) {
            return Err(format!("Chemin non autorisé : {}", f.path));
        }
        let p = dir.join(&f.path);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("Fixture : {e}"))?;
        }
        std::fs::write(&p, &f.content).map_err(|e| format!("Fixture : {e}"))?;
    }
    Ok(())
}

/// Génère le dépôt de départ de la tâche.
pub fn generate(task: &Task, dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Fixture : {e}"))?;
    write_files(dir, &task.files)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Validation {
    pub ok: bool,
    /// Vérifications en échec, lisibles.
    pub failed: Vec<String>,
}

fn read(dir: &Path, rel: &str) -> Option<String> {
    if !safe_rel(rel) {
        return None;
    }
    std::fs::read_to_string(dir.join(rel)).ok()
}

/// Évalue les vérifications de la tâche sur le dépôt et la sortie de la CLI.
pub fn validate(task: &Task, dir: &Path, output: &str) -> Validation {
    let mut failed = Vec::new();
    for c in &task.validate {
        match c {
            Check::FileContains { path, text } => {
                if !read(dir, path).is_some_and(|c| c.contains(text.as_str())) {
                    failed.push(format!("{path} ne contient pas « {text} »"));
                }
            }
            Check::FileNotContains { path, text } => {
                if read(dir, path).is_none_or(|c| c.contains(text.as_str())) {
                    failed.push(format!("{path} contient « {text} » (ou est absent)"));
                }
            }
            Check::FileExists { path } => {
                if !safe_rel(path) || !dir.join(path).exists() {
                    failed.push(format!("{path} est absent"));
                }
            }
            Check::OutputContains { text } => {
                if !output.to_lowercase().contains(&text.to_lowercase()) {
                    failed.push(format!("la réponse ne contient pas « {text} »"));
                }
            }
            Check::Command {
                program,
                args,
                optional,
            } => {
                let status = std::process::Command::new(program)
                    .args(args)
                    .current_dir(dir)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
                let missing = status
                    .as_ref()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
                if !(*optional && missing) && !status.is_ok_and(|s| s.success()) {
                    failed.push(format!("la commande {program} a échoué"));
                }
            }
        }
    }
    Validation {
        ok: failed.is_empty(),
        failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("psas-bench-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn les_taches_embarquees_se_lisent() {
        let tasks = load_all().unwrap();
        assert_eq!(tasks.len(), 4 + super::super::fixture::shop_tasks().len());
        let ids: Vec<_> = tasks.iter().map(|t| t.id.as_str()).collect();
        assert!(ids.contains(&"fix-bug") && ids.contains(&"code-question"));
        for t in &tasks {
            assert!(!t.prompt.is_empty() && t.est_tokens > 0);
            assert!(!t.title.fr.is_empty() && !t.title.en.is_empty());
            assert!(
                matches!(t.kind.as_str(), "mechanical" | "reasoning"),
                "{}",
                t.id
            );
        }
    }

    #[test]
    fn tache_invalide_refusee() {
        assert!(parse_task("{").is_err());
        let evil = r#"{"id":"x","title":{"fr":"a","en":"a"},"kind":"k","prompt":"p",
            "files":[{"path":"../x","content":""}],"validate":[{"type":"fileExists","path":"a"}],"estTokens":1}"#;
        assert!(parse_task(evil).unwrap_err().contains("non autorisé"));
        let empty = r#"{"id":"x","title":{"fr":"a","en":"a"},"kind":"k","prompt":"p",
            "files":[{"path":"a","content":""}],"validate":[],"estTokens":1}"#;
        assert!(parse_task(empty).is_err());
    }

    #[test]
    fn fixtures_generees_et_validation_echoue_avant_la_solution() {
        for t in load_all().unwrap() {
            let d = tmp(&format!("fx-{}", t.id));
            generate(&t, &d).unwrap();
            for f in &t.files {
                assert!(d.join(&f.path).is_file());
            }
            assert!(!validate(&t, &d, "").ok, "{} déjà valide au départ", t.id);
            // La solution factice rend la validation verte.
            write_files(&d, &t.fake.solution).unwrap();
            let v = validate(&t, &d, &t.fake.answer);
            assert!(v.ok, "{} : {:?}", t.id, v.failed);
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn chemins_dangereux_refuses() {
        assert!(!safe_rel("../a"));
        assert!(!safe_rel("a/../../b"));
        assert!(!safe_rel(""));
        assert!(safe_rel("src/a.js"));
        let d = tmp("danger");
        let f = FileSpec {
            path: "../evil.txt".into(),
            content: "x".into(),
        };
        assert!(write_files(&d, &[f]).is_err());
    }
}
