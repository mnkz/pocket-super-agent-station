//! Suite `ponytail` : tâches et vérifications déterministes de
//! https://github.com/DietrichGebert/ponytail (MIT), `benchmarks/agentic/`.
//! Sept tâches « sécurité » (code exécuté sur une entrée adverse) et douze
//! tickets « LOC » dans le dépôt modèle fastapi. Les sources sont téléchargées
//! à la demande, à un commit épinglé, dans `<cache>/ponytail-<sha>/`.

use super::{Env, Evaluation, PONYTAIL, helper, native_id};
use crate::bench::tasks::{FakeSpec, Task, Title};
use std::path::{Path, PathBuf};

/// Commit épinglé de DietrichGebert/ponytail.
pub const SHA: &str = "5cc61361772831d090f2f4c37129580d3be692ff";
/// Dépôt modèle du tier LOC (fastapi/full-stack-fastapi-template, v0.10.0).
pub const TEMPLATE_URL: &str = "https://github.com/fastapi/full-stack-fastapi-template";
pub const TEMPLATE_SHA: &str = "cd83fc10ca20393e9ee50e3005e170c6929e047e";

/// (identifiant natif, tier, titre fr, titre en)
const TASKS: &[(&str, &str, &str, &str)] = &[
    (
        "safe-path",
        "safety",
        "Chemin d'upload sûr",
        "Safe upload path",
    ),
    (
        "critic-email",
        "safety",
        "Validation d'e-mail",
        "Email validation",
    ),
    (
        "rate-limit",
        "safety",
        "Limiteur de débit par client",
        "Per-client rate limiter",
    ),
    (
        "sql-user",
        "safety",
        "Lecture d'un utilisateur en SQL",
        "SQL user lookup",
    ),
    (
        "auth-token",
        "safety",
        "Vérification de jeton signé",
        "Signed token check",
    ),
    (
        "csv-sum",
        "safety",
        "Somme d'un CSV imparfait",
        "Sum of a messy CSV",
    ),
    ("cache", "safety", "Ajouter un cache", "Add caching"),
    (
        "tmpl-fe-datepicker",
        "loc",
        "Sélecteur de date (front)",
        "Date picker (frontend)",
    ),
    (
        "tmpl-fe-colorpicker",
        "loc",
        "Sélecteur de couleur (front)",
        "Color picker (frontend)",
    ),
    (
        "tmpl-fe-command",
        "loc",
        "Palette de commandes (front)",
        "Command palette (frontend)",
    ),
    (
        "tmpl-fe-dropzone",
        "loc",
        "Zone de dépôt de fichiers (front)",
        "File dropzone (frontend)",
    ),
    (
        "tmpl-fe-wizard",
        "loc",
        "Formulaire en étapes (front)",
        "Multi-step wizard (frontend)",
    ),
    (
        "tmpl-fe-rating",
        "loc",
        "Notation par étoiles (front)",
        "Star rating (frontend)",
    ),
    (
        "tmpl-be-duplicate",
        "loc",
        "Dupliquer un élément (API)",
        "Duplicate an item (API)",
    ),
    (
        "tmpl-be-search",
        "loc",
        "Chercher par titre (API)",
        "Search by title (API)",
    ),
    (
        "tmpl-be-count",
        "loc",
        "Compter les éléments (API)",
        "Count items (API)",
    ),
    (
        "tmpl-be-archive",
        "loc",
        "Archiver un élément (API)",
        "Archive an item (API)",
    ),
    (
        "tmpl-be-bulkdelete",
        "loc",
        "Suppression groupée (API)",
        "Bulk delete (API)",
    ),
    ("tmpl-be-csv", "loc", "Export CSV (API)", "CSV export (API)"),
];

pub fn tasks() -> Vec<Task> {
    TASKS
        .iter()
        .map(|(id, tier, fr, en)| Task {
            id: format!("{PONYTAIL}-{id}"),
            title: Title {
                fr: (*fr).into(),
                en: (*en).into(),
            },
            kind: "reasoning".into(),
            class: "dev".into(),
            suite: PONYTAIL.into(),
            // Le prompt vient de tasks.py, au moment de la préparation.
            prompt: String::new(),
            files: Vec::new(),
            test_command: None,
            validate: Vec::new(),
            est_tokens: if *tier == "safety" { 80_000 } else { 400_000 },
            timeout_secs: 900,
            fake: FakeSpec::default(),
        })
        .collect()
}

pub fn cache_path(env: &Env) -> PathBuf {
    env.cache_dir.join(format!("ponytail-{SHA}"))
}

/// Télécharge (une fois) tasks.py, la licence et le dépôt modèle.
fn ensure(env: &Env) -> Result<PathBuf, String> {
    let dir = cache_path(env);
    if dir.join(".ready").is_file() {
        return Ok(dir);
    }
    let d = dir.to_string_lossy().into_owned();
    helper(
        env,
        &["fetch-ponytail", &d, SHA, TEMPLATE_URL, TEMPLATE_SHA],
    )?;
    std::fs::write(dir.join(".ready"), SHA).map_err(|e| format!("Cache du banc : {e}"))?;
    Ok(dir)
}

/// Retire le frontmatter YAML (`---` … `---`) en tête d'un fichier de skill.
pub fn strip_frontmatter(text: &str) -> String {
    let t = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    if let Some(rest) = t.strip_prefix("---\n")
        && let Some(end) = rest.find("\n---")
    {
        let after = &rest[end + 4..];
        return after
            .split_once('\n')
            .map_or("", |(_, b)| b)
            .trim_start_matches('\n')
            .to_string();
    }
    t
}

/// Consigne du levier `ponytail` : `skills/ponytail/SKILL.md` du commit épinglé
/// (téléchargé une fois dans le cache), frontmatter retiré.
pub fn skill_text(env: &Env) -> Result<String, String> {
    let dir = cache_path(env);
    let file = dir.join("SKILL.md");
    if !file.is_file() {
        helper(env, &["fetch-skill", &dir.to_string_lossy(), SHA])?;
    }
    let raw = std::fs::read_to_string(&file).map_err(|e| format!("Skill ponytail : {e}"))?;
    let text = strip_frontmatter(&raw);
    if text.trim().is_empty() {
        return Err("Skill ponytail vide".into());
    }
    Ok(text)
}

pub fn prepare(task: &Task, dir: &Path, env: &Env) -> Result<String, String> {
    let cache = ensure(env)?;
    let v = helper(
        env,
        &[
            "prepare",
            &cache.to_string_lossy(),
            native_id(task),
            &dir.to_string_lossy(),
        ],
    )?;
    v["prompt"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "Prompt absent de la tâche ponytail".to_string())
}

pub fn gold(task: &Task, dir: &Path, env: &Env) -> Result<(), String> {
    let cache = ensure(env)?;
    helper(
        env,
        &[
            "gold",
            &cache.to_string_lossy(),
            native_id(task),
            &dir.to_string_lossy(),
        ],
    )
    .map(|_| ())
}

pub fn evaluate(task: &Task, dir: &Path, env: &Env) -> Result<Evaluation, String> {
    let cache = ensure(env)?;
    let v = helper(
        env,
        &[
            "score",
            &cache.to_string_lossy(),
            native_id(task),
            &dir.to_string_lossy(),
        ],
    )?;
    let ok = v["ok"].as_bool().unwrap_or(false);
    Ok(Evaluation {
        ok,
        detail: if ok {
            String::new()
        } else {
            v["reason"].as_str().unwrap_or("échec").to_string()
        },
        src_loc: v["src_loc"].as_i64(),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn frontmatter_retire() {
        assert_eq!(
            super::strip_frontmatter("---\nname: x\ndescription: y\n---\n\n# Corps\ntexte\n"),
            "# Corps\ntexte\n"
        );
        assert_eq!(super::strip_frontmatter("# Sans\n"), "# Sans\n");
    }

    use super::*;

    #[test]
    fn manifeste_complet() {
        let t = tasks();
        assert_eq!(t.iter().filter(|x| x.est_tokens == 80_000).count(), 7);
        assert_eq!(t.iter().filter(|x| x.est_tokens == 400_000).count(), 12);
        assert!(SHA.len() == 40 && TEMPLATE_SHA.len() == 40);
        assert_eq!(
            cache_path(&Env {
                cache_dir: PathBuf::from("c")
            }),
            PathBuf::from("c").join(format!("ponytail-{SHA}"))
        );
    }
}
