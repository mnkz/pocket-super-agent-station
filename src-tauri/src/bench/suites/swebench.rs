//! Suite `swebench` : 20 instances de SWE-bench Verified
//! (`princeton-nlp/SWE-bench_Verified`) sur deux dépôts seulement
//! (psf/requests, pytest-dev/pytest), pour partager les images Docker.
//!
//! Déroulé : instance récupérée à la demande (cache), dépôt exporté au
//! `base_commit` sans historique, l'agent reçoit le `problem_statement`, le
//! `git diff` devient la prédiction, et le harnais officiel
//! (`uv tool run --from swebench==<version> python -m swebench.harness.run_evaluation`)
//! décide : réussite = instance « resolved ». Docker doit tourner.

use super::{Env, Evaluation, SWEBENCH, git, git_diff, helper, native_id, quiet, tail};
use crate::bench::tasks::{FakeSpec, Task, Title};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Lance `run_evaluation` sans conversion de fins de ligne (voir le fichier).
const WRAPPER: &str = include_str!("../../../bench/suites/harness_wrapper.py");

/// Version épinglée du harnais officiel.
pub const HARNESS_VERSION: &str = "5.0.2";

/// Les 20 instances (8 requests + 12 pytest).
pub const IDS: [&str; 20] = [
    "psf__requests-1142",
    "psf__requests-1724",
    "psf__requests-1766",
    "psf__requests-1921",
    "psf__requests-2317",
    "psf__requests-2931",
    "psf__requests-5414",
    "psf__requests-6028",
    "pytest-dev__pytest-5809",
    "pytest-dev__pytest-5840",
    "pytest-dev__pytest-6202",
    "pytest-dev__pytest-7205",
    "pytest-dev__pytest-7236",
    "pytest-dev__pytest-7324",
    "pytest-dev__pytest-7432",
    "pytest-dev__pytest-7521",
    "pytest-dev__pytest-7571",
    "pytest-dev__pytest-7982",
    "pytest-dev__pytest-10051",
    "pytest-dev__pytest-10081",
];

pub fn tasks() -> Vec<Task> {
    IDS.iter()
        .map(|id| {
            let label = id.replace("__", "/");
            Task {
                id: format!("{SWEBENCH}-{id}"),
                title: Title {
                    fr: format!("SWE-bench : {label}"),
                    en: format!("SWE-bench: {label}"),
                },
                kind: "reasoning".into(),
                class: "dev".into(),
                suite: SWEBENCH.into(),
                prompt: String::new(),
                files: Vec::new(),
                test_command: None,
                validate: Vec::new(),
                est_tokens: 600_000,
                timeout_secs: 1800,
                fake: FakeSpec::default(),
            }
        })
        .collect()
}

fn root(env: &Env) -> PathBuf {
    env.cache_dir.join("swebench")
}

fn instance_file(env: &Env, id: &str) -> PathBuf {
    root(env).join("instances").join(format!("{id}.json"))
}

/// Instance du dataset (champs bruts), téléchargée une fois.
fn instance(env: &Env, id: &str) -> Result<Value, String> {
    if !IDS.contains(&id) {
        return Err(format!("Instance hors échantillon : {id}"));
    }
    let f = instance_file(env, id);
    if !f.is_file() {
        std::fs::create_dir_all(f.parent().unwrap_or(Path::new(".")))
            .map_err(|e| format!("Cache du banc : {e}"))?;
        helper(env, &["fetch-swe", id, &f.to_string_lossy()])?;
    }
    let raw = std::fs::read_to_string(&f).map_err(|e| format!("Instance illisible : {e}"))?;
    serde_json::from_str(&raw).map_err(|e| format!("Instance illisible : {e}"))
}

fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str, String> {
    v[k].as_str()
        .ok_or_else(|| format!("Champ « {k} » absent de l'instance"))
}

/// Dépôt miroir (nu) partagé entre les instances d'un même projet.
fn mirror(env: &Env, repo: &str, commit: &str) -> Result<PathBuf, String> {
    let path = root(env)
        .join("repos")
        .join(format!("{}.git", repo.replace('/', "__")));
    if !path.is_dir() {
        let parent = path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(parent).map_err(|e| format!("Cache du banc : {e}"))?;
        git(
            parent,
            &[
                "clone",
                "-q",
                "--bare",
                &format!("https://github.com/{repo}.git"),
                &path.to_string_lossy(),
            ],
        )?;
    }
    if git(&path, &["cat-file", "-e", &format!("{commit}^{{commit}}")]).is_err() {
        git(&path, &["fetch", "-q", "origin", commit])?;
    }
    Ok(path)
}

pub fn prepare(task: &Task, dir: &Path, env: &Env) -> Result<String, String> {
    let inst = instance(env, native_id(task))?;
    let (repo, base) = (field(&inst, "repo")?, field(&inst, "base_commit")?);
    let m = mirror(env, repo, base)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("Dossier du banc : {e}"))?;
    // Export sans historique : l'agent ne peut pas retrouver le correctif.
    let tar = dir.with_extension("tar");
    git(
        &m,
        &[
            "archive",
            "--format=tar",
            "-o",
            &tar.to_string_lossy(),
            base,
        ],
    )?;
    let mut c = Command::new("tar");
    c.arg("-xf").arg(&tar).arg("-C").arg(dir);
    let o = quiet(&mut c)
        .output()
        .map_err(|e| format!("tar introuvable : {e}"))?;
    let _ = std::fs::remove_file(&tar);
    if !o.status.success() {
        return Err(format!(
            "tar : {}",
            tail(&String::from_utf8_lossy(&o.stderr), 300)
        ));
    }
    Ok(format!(
        "Resolve the following issue in the repository in the current directory. Edit the source \
         files directly; do not modify the existing tests. Only the final state of the code is \
         evaluated, by hidden tests.\n\n{}",
        field(&inst, "problem_statement")?
    ))
}

/// Applique le correctif officiel de l'instance (CLI factice).
pub fn gold(task: &Task, dir: &Path, env: &Env) -> Result<(), String> {
    let inst = instance(env, native_id(task))?;
    let patch = dir.join("_gold.patch");
    std::fs::write(&patch, field(&inst, "patch")?).map_err(|e| format!("Correctif : {e}"))?;
    let r = git(dir, &["apply", "--whitespace=nowarn", "_gold.patch"]);
    let _ = std::fs::remove_file(&patch);
    r.map(|_| ())
}

/// Lignes ajoutées hors tests dans un diff unifié.
pub fn added_source_lines(diff: &str) -> i64 {
    let mut file_is_test = false;
    let mut n = 0;
    for l in diff.lines() {
        if let Some(p) = l.strip_prefix("+++ b/") {
            let low = p.to_lowercase();
            file_is_test = low.contains("test") || low.contains("conftest");
        } else if l.starts_with('+')
            && !l.starts_with("+++")
            && !file_is_test
            && !l[1..].trim().is_empty()
        {
            n += 1;
        }
    }
    n
}

pub fn evaluate(task: &Task, dir: &Path, env: &Env) -> Result<Evaluation, String> {
    let id = native_id(task);
    let inst = instance(env, id)?;
    let patch = git_diff(dir)?;
    let src_loc = Some(added_source_lines(&patch));
    if patch.trim().is_empty() {
        return Ok(Evaluation {
            ok: false,
            detail: "Patch vide : instance non résolue".into(),
            src_loc,
        });
    }
    docker_up()?;
    let work = dir.with_file_name(format!(
        "{}-eval",
        dir.file_name().and_then(|n| n.to_str()).unwrap_or("run")
    ));
    std::fs::create_dir_all(&work).map_err(|e| format!("Dossier du banc : {e}"))?;
    let dataset = work.join("dataset.json");
    let inst = with_local_httpbin(inst);
    std::fs::write(&dataset, Value::Array(vec![inst]).to_string())
        .map_err(|e| format!("Dataset : {e}"))?;
    let preds = work.join("predictions.jsonl");
    let model = "psas";
    let pred =
        serde_json::json!({"instance_id": id, "model_name_or_path": model, "model_patch": patch});
    std::fs::write(&preds, format!("{pred}\n")).map_err(|e| format!("Prédiction : {e}"))?;
    let run_id = "psas";
    // Image tirée par ce run : retirée ensuite (le disque de Docker est précieux).
    let image = inst_image(&dataset);
    let had_image = image.as_deref().is_some_and(image_present);
    let wrapper = work.join("harness_wrapper.py");
    std::fs::write(&wrapper, WRAPPER).map_err(|e| format!("Harnais : {e}"))?;
    let mut c = Command::new("uv");
    c.args(["tool", "run", "--from"])
        .arg(format!("swebench=={HARNESS_VERSION}"))
        .args(["python", "-I", "-X", "utf8"])
        .arg(&wrapper)
        .arg("-d")
        .arg(&dataset)
        .args(["-i", id, "-p"])
        .arg(&preds)
        .args([
            "-id",
            run_id,
            "--max_workers",
            "1",
            "-t",
            "1800",
            "--report_dir",
        ])
        .arg(&work)
        .current_dir(&work)
        .env("UV_CACHE_DIR", root(env).join("uv-cache"))
        .env("UV_TOOL_DIR", root(env).join("uv-tools"));
    let o = quiet(&mut c)
        .output()
        .map_err(|e| format!("uv introuvable : {e}"))?;
    if let Some(img) = image.as_deref().filter(|_| !had_image) {
        let mut rm = Command::new("docker");
        rm.args(["rmi", img]);
        let _ = quiet(&mut rm).output();
    }
    let report = work.join(format!("{model}.{run_id}.json"));
    let Ok(raw) = std::fs::read_to_string(&report) else {
        return Err(format!(
            "Harnais SWE-bench en échec : {}",
            tail(
                &format!(
                    "{}\n{}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                ),
                500
            )
        ));
    };
    let v: Value = serde_json::from_str(&raw).map_err(|e| format!("Rapport illisible : {e}"))?;
    Ok(parse_report(&v, id, src_loc))
}

/// Lignes ajoutées au script d'évaluation de psf/requests : les tests visent
/// `httpbin.org` (`HTTPBIN_URL`), qui répond désormais 429 (limitation de débit)
/// et présente une chaîne de certificats que l'ancien paquet de CA de requests
/// refuse. On sert donc httpbin en local, dans le conteneur (venv à part pour
/// ne pas toucher à l'environnement `testbed`).
const LOCAL_HTTPBIN: &str = r#"/opt/miniconda3/bin/python -m venv /tmp/hb >/dev/null 2>&1
/tmp/hb/bin/pip install -q httpbin==0.10.2 gunicorn packaging "flask<3" "werkzeug<3" >/dev/null 2>&1
(cd /tmp && nohup /tmp/hb/bin/gunicorn httpbin:app -b 127.0.0.1:5000 --threads 8 >/tmp/httpbin.log 2>&1 &)
for _ in $(seq 40); do curl -sf http://127.0.0.1:5000/get >/dev/null 2>&1 && break; sleep 1; done
export HTTPBIN_URL=http://127.0.0.1:5000/"#;

/// Tests de psf/requests exigeant un vrai HTTPS vers httpbin.org (schéma `https://`
/// ou URL `https://httpbin.org/...` en dur dans le test).
const HTTPS_TESTS: [&str; 4] = [
    "::test_mixed_case_scheme_acceptable",
    "::test_pyopenssl_redirect",
    "::test_requests_history_is_saved",
    "::test_stream_timeout",
];

/// Insère `LOCAL_HTTPBIN` dans le `eval_script` des instances psf/requests.
fn with_local_httpbin(mut inst: Value) -> Value {
    if inst["repo"].as_str() != Some("psf/requests") {
        return inst;
    }
    // Tests qui ouvrent du `https://` vers l'hôte httpbin : impossible sur un
    // httpbin local sans TLS, ils échouent même avec le correctif de référence.
    for key in ["FAIL_TO_PASS", "PASS_TO_PASS"] {
        if let Some(list) = inst[key].as_array_mut() {
            list.retain(|t| {
                !t.as_str()
                    .is_some_and(|t| HTTPS_TESTS.iter().any(|n| t.ends_with(n)))
            });
        }
    }
    if let Some(s) = inst["eval_script"].as_str() {
        let marker = "set -uxo pipefail\n";
        if let Some(i) = s.find(marker) {
            let at = i + marker.len();
            inst["eval_script"] = format!("{}{LOCAL_HTTPBIN}\n{}", &s[..at], &s[at..]).into();
        }
    }
    inst
}

/// Réussite = instance dans `resolved_ids` du rapport du harnais.
pub fn parse_report(report: &Value, id: &str, src_loc: Option<i64>) -> Evaluation {
    let has = |k: &str| {
        report[k]
            .as_array()
            .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(id)))
    };
    let ok = has("resolved_ids");
    let detail = if ok {
        String::new()
    } else if has("error_ids") {
        "Erreur du harnais pour cette instance".into()
    } else if has("empty_patch_ids") {
        "Patch vide : instance non résolue".into()
    } else {
        "Instance non résolue (tests cachés en échec)".into()
    };
    Evaluation {
        ok,
        detail,
        src_loc,
    }
}

/// Nom de l'image Docker officielle de l'instance (champ `image` du dataset).
fn inst_image(dataset: &Path) -> Option<String> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(dataset).ok()?).ok()?;
    v[0]["image"].as_str().map(str::to_string)
}

fn image_present(image: &str) -> bool {
    let mut c = Command::new("docker");
    c.args(["image", "inspect", image]);
    quiet(&mut c).output().is_ok_and(|o| o.status.success())
}

fn docker_up() -> Result<(), String> {
    let mut c = Command::new("docker");
    c.arg("info");
    match quiet(&mut c).output() {
        Ok(o) if o.status.success() => Ok(()),
        Ok(_) => Err("Docker ne répond pas : démarre Docker Desktop puis relance".into()),
        Err(_) => Err("Docker est introuvable (requis par la suite swebench)".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echantillon_de_vingt_instances_sur_deux_depots() {
        assert_eq!(IDS.len(), 20);
        let mut repos: Vec<&str> = IDS.iter().filter_map(|i| i.split("__").next()).collect();
        repos.sort_unstable();
        repos.dedup();
        assert_eq!(repos, ["psf", "pytest-dev"]);
        let mut ids = IDS.to_vec();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 20);
    }

    #[test]
    fn notation_depuis_le_rapport_du_harnais() {
        let r = serde_json::json!({
            "resolved_ids": ["a-1"], "unresolved_ids": ["b-2"],
            "error_ids": ["c-3"], "empty_patch_ids": ["d-4"]
        });
        assert!(parse_report(&r, "a-1", Some(3)).ok);
        let b = parse_report(&r, "b-2", None);
        assert!(!b.ok && b.detail.contains("non résolue"));
        assert!(parse_report(&r, "c-3", None).detail.contains("Erreur"));
        assert!(parse_report(&r, "d-4", None).detail.contains("vide"));
        assert!(!parse_report(&r, "inconnu", None).ok);
    }

    #[test]
    fn lignes_ajoutees_hors_tests() {
        let diff = "--- a/src/a.py\n+++ b/src/a.py\n@@\n+x = 1\n+\n+y = 2\n-z\n\
                    --- a/testing/test_a.py\n+++ b/testing/test_a.py\n@@\n+def test_x(): pass\n";
        assert_eq!(added_source_lines(diff), 2);
    }
}
