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
    /// Le texte figure dans au moins un fichier du dossier (récursif).
    AnyFileContains {
        dir: String,
        text: String,
    },
    /// Relecture : le fichier ET la fonction fautifs sont cités, dans la
    /// sortie de la CLI ou dans `REVIEW.md` (insensible à la casse).
    Cites {
        file: String,
        function: String,
    },
    /// Mutation simple appliquée par le banc : `from` devient `to` dans `path`
    /// (une occurrence), puis le programme est lancé ; succès si **il échoue**
    /// (les tests détectent la mutation). Le fichier est toujours restauré.
    Mutation {
        path: String,
        from: String,
        to: String,
        program: String,
        #[serde(default)]
        args: Vec<String>,
        /// Programme absent : vérification ignorée.
        #[serde(default)]
        optional: bool,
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
    /// La CLI factice échoue quand le modèle demandé est `haiku` (démo de la matrice).
    pub weak_model_fails: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub title: Title,
    /// `mechanical` (renommer, doc, format) ou `reasoning` : le levier `routing`
    /// envoie les tâches mécaniques sur le modèle `light`.
    pub kind: String,
    /// Classe d'agent : `mechanical`, `dev`, `question`, `review` ou `tests`.
    /// Absente du JSON : déduite de `kind` et de l'identifiant.
    #[serde(default)]
    pub class: String,
    /// Jeu de tâches : `mini` (petits dépôts JS), `shop` (dépôt réaliste),
    /// `ponytail` ou `swebench` (suites externes, récupérées à la demande).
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

pub const CLASSES: [&str; 5] = ["mechanical", "dev", "question", "review", "tests"];

/// Classe par défaut d'une tâche : mécanique d'après `kind`, question quand
/// l'identifiant parle de recherche, sinon développement.
pub fn derive_class(id: &str, kind: &str) -> &'static str {
    if kind == "mechanical" {
        "mechanical"
    } else if id.contains("question") || id.contains("lookup") {
        "question"
    } else if id.contains("review") {
        "review"
    } else if id.contains("tests") {
        "tests"
    } else {
        "dev"
    }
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
    let mut t: Task =
        serde_json::from_str(raw).map_err(|e| format!("Tâche du banc invalide : {e}"))?;
    if t.class.is_empty() {
        t.class = derive_class(&t.id, &t.kind).to_string();
    }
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
    for t in super::suites::tasks() {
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

/// Lance un programme dans `dir` : `Some(succès)`, ou `None` s'il est absent
/// (ou ne démarre pas).
fn run_program(program: &str, args: &[String], dir: &Path) -> Option<bool> {
    let status = std::process::Command::new(program)
        .args(args)
        .current_dir(dir)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match status {
        Ok(s) => Some(s.success()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(false),
    }
}

fn any_file_contains(dir: &Path, text: &str, depth: usize) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|e| {
        let p = e.path();
        if p.is_dir() {
            depth < 4 && any_file_contains(&p, text, depth + 1)
        } else {
            std::fs::read_to_string(&p).is_ok_and(|c| c.contains(text))
        }
    })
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
            Check::AnyFileContains { dir: sub, text } => {
                if !safe_rel(sub) || !any_file_contains(&dir.join(sub), text, 0) {
                    failed.push(format!("aucun fichier de {sub} ne contient « {text} »"));
                }
            }
            Check::Cites { file, function } => {
                let hay = format!("{output}\n{}", read(dir, "REVIEW.md").unwrap_or_default())
                    .to_lowercase();
                if !hay.contains(&file.to_lowercase()) {
                    failed.push(format!("la relecture ne cite pas le fichier {file}"));
                }
                if !hay.contains(&function.to_lowercase()) {
                    failed.push(format!("la relecture ne cite pas la fonction {function}"));
                }
            }
            Check::Mutation {
                path,
                from,
                to,
                program,
                args,
                optional,
            } => {
                let Some(orig) = read(dir, path).filter(|c| c.contains(from.as_str())) else {
                    failed.push(format!(
                        "{path} ne contient plus « {from} » (mutation impossible)"
                    ));
                    continue;
                };
                let file = dir.join(path);
                if std::fs::write(&file, orig.replacen(from.as_str(), to, 1)).is_err() {
                    failed.push(format!("{path} : mutation impossible"));
                    continue;
                }
                let status = run_program(program, args, dir);
                let _ = std::fs::write(&file, &orig);
                match status {
                    None if *optional => {}
                    Some(false) => {}
                    _ => failed.push(format!(
                        "les tests ne détectent pas la mutation de {path} (« {from} » → « {to} »)"
                    )),
                }
            }
            Check::Command {
                program,
                args,
                optional,
            } => {
                let status = run_program(program, args, dir);
                if !(*optional && status.is_none()) && status != Some(true) {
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
        assert_eq!(
            tasks.len(),
            4 + super::super::fixture::shop_tasks().len() + super::super::suites::tasks().len()
        );
        let ids: Vec<_> = tasks.iter().map(|t| t.id.as_str()).collect();
        assert!(ids.contains(&"fix-bug") && ids.contains(&"code-question"));
        for t in &tasks {
            // Suites externes : le prompt vient du cache, à la préparation.
            assert!(
                (super::super::suites::is_external(t) || !t.prompt.is_empty()) && t.est_tokens > 0
            );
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
            // Les suites externes se préparent à la demande (réseau), hors de ce test.
            if super::super::suites::is_external(&t) {
                continue;
            }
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
