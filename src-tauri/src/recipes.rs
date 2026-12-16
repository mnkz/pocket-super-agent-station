//! Recettes : workflows déterministes exécutés par l'app, sans tokens.
//!
//! L'orchestrateur écrit UNE fois un plan JSON (étapes `agent`, `check`,
//! `review`, `test`, `merge`) ; la station l'exécute, relance un agent dont le
//! `check` échoue, renvoie les remarques du relecteur à l'auteur, fusionne, et
//! ne réveille l'orchestrateur qu'en cas d'échec définitif, de budget atteint
//! ou à la fin. Conception complète : `docs/internal/recettes.md`.
//!
//! Les étapes sont des lignes de `task_items` portant `recipe_run_id` : elles
//! n'apparaissent jamais dans le graphe de tâches ordinaire (`taskgraph.rs`).
//! La première moitié du fichier est pure (validation, transitions) et testée ;
//! la seconde est le moteur (base, git, terminaux).

use crate::agents;
use crate::profiles::{self, Role};
use crate::projects::{self, Db};
use crate::routing;
use crate::taskgraph::{self, BLOCKED, DONE, FAILED, RUNNING, TODO};
use crate::terminal::{Status, Terminals};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};

pub const MAX_STEPS: usize = 30;
pub const MAX_CMD: usize = 300;
pub const MAX_RETRIES: u8 = 3;
const MAX_BRIEF: usize = 20_000;
const MAX_ID: usize = 40;
const MAX_BUDGET: f64 = 1000.0;
/// Durée maximale d'une commande de vérification.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(600);
/// Fin de sortie gardée en base et montrée à l'interface.
const OUTPUT_KEEP: usize = 4000;
/// Fin de sortie renvoyée à l'agent.
const FEEDBACK_KEEP: usize = 2000;

pub const RUN_PROPOSED: &str = "proposed";
pub const RUN_RUNNING: &str = "running";
pub const RUN_PAUSED: &str = "paused";
pub const RUN_DONE: &str = "done";
pub const RUN_FAILED: &str = "failed";
pub const RUN_CANCELLED: &str = "cancelled";

/// Phases internes d'une étape `running` (colonne `phase`).
const PH_AGENT: &str = "agent";
const PH_FIX: &str = "fix";
const PH_CHECK: &str = "check";
const PH_REVIEW: &str = "review";
const PH_TEST: &str = "test";
/// Étape `failed` dont l'orchestrateur a déjà été prévenu.
const PH_NOTIFIED: &str = "notified";

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

// ---------------------------------------------------------------------------
// Format et validation (pur)

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Agent,
    Check,
    Review,
    Test,
    Merge,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Agent => "agent",
            Kind::Check => "check",
            Kind::Review => "review",
            Kind::Test => "test",
            Kind::Merge => "merge",
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        [
            Kind::Agent,
            Kind::Check,
            Kind::Review,
            Kind::Test,
            Kind::Merge,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
    }
}

/// Une étape validée (forme normalisée, celle qui est stockée et réaffichée).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub id: String,
    pub kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub tier: Option<String>,
    /// Raison de `tier = heavy` (obligatoire, sinon l'étape passe à standard).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub reason: Option<String>,
    pub title: String,
    #[serde(default)]
    pub brief: String,
    /// `agent` : commande lancée après la fin de l'agent.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub check: Option<String>,
    /// `check` : la commande à lancer.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub run: Option<String>,
    pub retries: u8,
    pub deps: Vec<String>,
    #[serde(default)]
    pub of: Vec<String>,
}

impl Step {
    /// Commande propre à l'étape (`check` d'un agent, `run` d'une étape check).
    fn command(&self) -> Option<&str> {
        match self.kind {
            Kind::Check => self.run.as_deref(),
            _ => self.check.as_deref(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recipe {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub budget_usd: Option<f64>,
    pub steps: Vec<Step>,
}

/// Profil connu de la station (pour valider les noms et rôles).
#[derive(Debug, Clone)]
pub struct ProfileRef {
    pub id: i64,
    pub name: String,
    pub role: Role,
}

fn str_field<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).map(str::trim)
}

/// Commande valide : non vide, une ligne, au plus `MAX_CMD` caractères.
fn command_field(id: &str, key: &str, v: &Value) -> Result<Option<String>, String> {
    let Some(raw) = v.get(key).filter(|x| !x.is_null()) else {
        return Ok(None);
    };
    let c = raw
        .as_str()
        .ok_or_else(|| format!("Étape {id} : `{key}` doit être un texte"))?
        .trim();
    if c.is_empty() {
        return Err(format!("Étape {id} : `{key}` est vide"));
    }
    if c.contains(['\n', '\r']) {
        return Err(format!("Étape {id} : `{key}` doit tenir sur une ligne"));
    }
    if c.chars().count() > MAX_CMD {
        return Err(format!(
            "Étape {id} : `{key}` trop long (max {MAX_CMD} caractères)"
        ));
    }
    Ok(Some(c.to_string()))
}

fn id_list(id: &str, key: &str, v: &Value) -> Result<Vec<String>, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::String(s)) => Ok(vec![s.trim().to_string()]),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(|s| s.trim().to_string())
                    .ok_or_else(|| format!("Étape {id} : `{key}` ne contient que des identifiants"))
            })
            .collect(),
        Some(_) => Err(format!("Étape {id} : `{key}` doit être un tableau")),
    }
}

/// Valide et normalise une recette soumise (JSON, jamais de code exécutable).
#[cfg(test)]
pub fn parse_recipe(v: &Value, profs: &[ProfileRef]) -> Result<Recipe, String> {
    parse_recipe_noted(v, profs).map(|(r, _)| r)
}

/// Comme `parse_recipe`, avec les ids des étapes dont `heavy` a été ramené à
/// `standard` faute de `reason`.
pub fn parse_recipe_noted(
    v: &Value,
    profs: &[ProfileRef],
) -> Result<(Recipe, Vec<String>), String> {
    let mut heavy_downgraded: Vec<String> = Vec::new();
    let name = str_field(v, "name")
        .filter(|n| !n.is_empty())
        .ok_or("Recette : `name` manquant")?;
    if name.chars().count() > 80 {
        return Err("Recette : `name` trop long (max 80 caractères)".into());
    }
    let budget_usd = match v.get("budgetUsd") {
        None | Some(Value::Null) => None,
        Some(b) => {
            let b = b
                .as_f64()
                .filter(|b| b.is_finite() && *b > 0.0 && *b <= MAX_BUDGET)
                .ok_or_else(|| {
                    format!("Recette : `budgetUsd` doit être entre 0 et {MAX_BUDGET}")
                })?;
            Some(b)
        }
    };
    let list = v
        .get("steps")
        .and_then(Value::as_array)
        .ok_or("Recette : `steps` manquant (tableau attendu)")?;
    if list.is_empty() {
        return Err("Recette : aucune étape".into());
    }
    if list.len() > MAX_STEPS {
        return Err(format!("Recette trop longue (max {MAX_STEPS} étapes)"));
    }
    let mut steps: Vec<Step> = Vec::new();
    for (i, s) in list.iter().enumerate() {
        let id = str_field(s, "id")
            .filter(|x| !x.is_empty())
            .ok_or_else(|| format!("Étape {} : `id` manquant", i + 1))?;
        if id.chars().count() > MAX_ID || id.chars().any(char::is_whitespace) {
            return Err(format!("Étape {id} : id trop long ou avec des espaces"));
        }
        let kind = match str_field(s, "kind") {
            None | Some("") => Kind::Agent,
            Some(k) => Kind::parse(k).ok_or_else(|| {
                format!("Étape {id} : kind inconnu : {k} (agent, check, review, test, merge)")
            })?,
        };
        let brief = str_field(s, "brief").unwrap_or("").to_string();
        if brief.chars().count() > MAX_BRIEF {
            return Err(format!(
                "Étape {id} : brief trop long (max {MAX_BRIEF} caractères)"
            ));
        }
        if matches!(kind, Kind::Agent | Kind::Test) && brief.is_empty() {
            return Err(format!("Étape {id} : `brief` manquant"));
        }
        let check = command_field(id, "check", s)?;
        let run = command_field(id, "run", s)?;
        if kind == Kind::Check && run.is_none() {
            return Err(format!("Étape {id} : `run` manquant (commande à lancer)"));
        }
        if kind != Kind::Agent && check.is_some() {
            return Err(format!(
                "Étape {id} : `check` n'existe que sur une étape agent"
            ));
        }
        if kind != Kind::Check && run.is_some() {
            return Err(format!(
                "Étape {id} : `run` n'existe que sur une étape check"
            ));
        }
        let retries = match s.get("retries") {
            None | Some(Value::Null) => 1,
            Some(r) => r
                .as_u64()
                .filter(|r| *r <= u64::from(MAX_RETRIES))
                .ok_or_else(|| {
                    format!("Étape {id} : `retries` doit être entre 0 et {MAX_RETRIES}")
                })? as u8,
        };
        let reason = str_field(s, "reason")
            .filter(|r| !r.is_empty())
            .map(str::to_string);
        let tier = match str_field(s, "tier") {
            None | Some("") => None,
            Some(t) => {
                // « medium » (vocabulaire des profils) = niveau standard.
                let parsed = routing::Tier::parse(if t.eq_ignore_ascii_case("medium") {
                    "standard"
                } else {
                    t
                })
                .ok_or_else(|| format!("Étape {id} : tier invalide : {t}"))?;
                // heavy exige une raison courte ; sans elle, standard.
                let (eff, downgraded) = routing::gate_heavy(parsed, reason.as_deref());
                if downgraded {
                    heavy_downgraded.push(id.to_string());
                }
                Some(eff.as_str().to_string())
            }
        };
        let reason = reason.filter(|_| tier.as_deref() == Some("heavy"));
        let asked = str_field(s, "profile").filter(|p| !p.is_empty());
        let profile = match asked {
            None => None,
            Some(name) => Some(
                profs
                    .iter()
                    .find(|p| p.id.to_string() == name || p.name.eq_ignore_ascii_case(name))
                    .ok_or_else(|| format!("Étape {id} : profil inconnu : {name}"))?,
            ),
        };
        if profile.is_some_and(|p| p.role == Role::Orchestrator) {
            return Err(format!(
                "Étape {id} : un orchestrateur ne peut pas être assigné"
            ));
        }
        let mut deps = id_list(id, "deps", s)?;
        let of = id_list(id, "of", s)?;
        match kind {
            Kind::Review | Kind::Check if of.len() != 1 => {
                return Err(format!(
                    "Étape {id} : `of` doit nommer exactement une étape"
                ));
            }
            Kind::Merge if of.is_empty() => {
                return Err(format!(
                    "Étape {id} : `of` doit nommer les étapes à fusionner"
                ));
            }
            _ => {}
        }
        // L'étape visée est forcément une dépendance.
        for o in &of {
            if !deps.contains(o) {
                deps.push(o.clone());
            }
        }
        steps.push(Step {
            id: id.to_string(),
            kind,
            profile: profile.map(|p| p.name.clone()),
            tier,
            reason,
            title: str_field(s, "title")
                .filter(|t| !t.is_empty())
                .unwrap_or(id)
                .to_string(),
            brief,
            check,
            run,
            retries,
            deps,
            of,
        });
    }
    // Identifiants uniques, dépendances connues, pas de cycle : même validation
    // que les plans de tâches.
    let defs: Vec<taskgraph::TaskDef> = steps
        .iter()
        .map(|s| taskgraph::TaskDef {
            ext_id: s.id.clone(),
            title: s.title.clone(),
            detail: String::new(),
            deps: s.deps.clone(),
            done: false,
        })
        .collect();
    taskgraph::validate(&defs)?;
    // Les cibles de `of` : des étapes agent.
    for s in &steps {
        for o in &s.of {
            let target = steps.iter().find(|t| &t.id == o);
            if !target.is_some_and(|t| t.kind == Kind::Agent) {
                return Err(format!(
                    "Étape {} : `of` ({o}) doit désigner une étape de kind agent",
                    s.id
                ));
            }
        }
    }
    Ok((
        Recipe {
            name: name.to_string(),
            budget_usd,
            steps,
        },
        heavy_downgraded,
    ))
}

// ---------------------------------------------------------------------------
// Étapes en cours d'exécution (pur)

/// Étape telle que la base la décrit.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RStep {
    pub id: i64,
    pub ext_id: String,
    pub kind: Kind,
    pub title: String,
    pub status: String,
    pub phase: String,
    pub deps: Vec<String>,
    pub of: Vec<String>,
    pub check: Option<String>,
    pub retries: u8,
    pub attempts: u8,
    pub agent_id: Option<i64>,
    pub profile: Option<String>,
    pub tier: Option<String>,
    pub cost_usd: f64,
    /// Fin de la dernière sortie (check ou raison d'échec), courte.
    pub last_output: String,
    #[serde(skip)]
    pub detail: String,
}

fn step<'a>(steps: &'a [RStep], ext: &str) -> Option<&'a RStep> {
    steps.iter().find(|s| s.ext_id == ext)
}

/// Étapes à lancer : à faire, dépendances toutes terminées.
pub fn ready(steps: &[RStep]) -> Vec<i64> {
    let done: HashSet<&str> = steps
        .iter()
        .filter(|s| s.status == DONE)
        .map(|s| s.ext_id.as_str())
        .collect();
    steps
        .iter()
        .filter(|s| s.status == TODO && s.deps.iter().all(|d| done.contains(d.as_str())))
        .map(|s| s.id)
        .collect()
}

/// Étapes à faire dont une dépendance (directe ou non) a échoué ou est bloquée.
pub fn blocked(steps: &[RStep]) -> Vec<i64> {
    let mut bad: HashSet<&str> = steps
        .iter()
        .filter(|s| s.status == FAILED || s.status == BLOCKED)
        .map(|s| s.ext_id.as_str())
        .collect();
    let mut out = Vec::new();
    loop {
        let mut changed = false;
        for s in steps {
            if s.status == TODO
                && !out.contains(&s.id)
                && s.deps.iter().any(|d| bad.contains(d.as_str()))
            {
                out.push(s.id);
                bad.insert(s.ext_id.as_str());
                changed = true;
            }
        }
        if !changed {
            return out;
        }
    }
}

/// Étape agent dont le worktree porte le travail de `ext` : lui-même pour un
/// agent ; pour `review`/`check`/`test`, la cible `of`, sinon la dernière
/// dépendance ; `None` pour une fusion (le travail est dans la base).
pub fn work_owner(steps: &[RStep], ext: &str) -> Option<String> {
    let mut cur = step(steps, ext)?;
    for _ in 0..=steps.len() {
        match cur.kind {
            Kind::Agent => return Some(cur.ext_id.clone()),
            Kind::Merge => return None,
            Kind::Review | Kind::Check | Kind::Test => {
                let next = cur.of.first().or(cur.deps.last())?;
                cur = step(steps, next)?;
            }
        }
    }
    None
}

/// Agent dont le worktree porte le travail de l'étape `ext`.
pub fn owner_agent(steps: &[RStep], ext: &str) -> Option<i64> {
    let o = work_owner(steps, ext)?;
    step(steps, &o)?.agent_id
}

/// Ce qu'il faut lancer pour la vérification d'une étape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckPlan {
    pub cmd: String,
    /// Agent dont le worktree sert de dossier de travail (et qui reçoit l'erreur).
    pub agent_id: i64,
    /// Nombre de corrections permises.
    pub retries: u8,
}

/// Commande, worktree et essais permis pour la vérification de `s`.
pub fn check_plan(steps: &[RStep], s: &RStep) -> Option<CheckPlan> {
    match s.kind {
        Kind::Agent => Some(CheckPlan {
            cmd: s.check.clone()?,
            agent_id: s.agent_id?,
            retries: s.retries,
        }),
        Kind::Check => Some(CheckPlan {
            cmd: s.check.clone()?,
            agent_id: owner_agent(steps, s.of.first()?)?,
            retries: 0,
        }),
        Kind::Review => {
            let author = step(steps, s.of.first()?)?;
            Some(CheckPlan {
                cmd: author.check.clone()?,
                agent_id: author.agent_id?,
                retries: author.retries,
            })
        }
        Kind::Test | Kind::Merge => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckOutcome {
    Pass,
    Retry,
    Fail,
}

/// Résultat d'un check : `attempts` corrections déjà demandées sur `retries` permises.
pub fn check_outcome(attempts: u8, retries: u8, ok: bool) -> CheckOutcome {
    if ok {
        CheckOutcome::Pass
    } else if attempts < retries {
        CheckOutcome::Retry
    } else {
        CheckOutcome::Fail
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndAction {
    Done,
    Fail(String),
    RunCheck,
    ReadReview,
    /// Le testeur a fini : son verdict (`submit_verdict`) décide de la suite.
    ReadVerdict,
    /// L'auteur a corrigé les échecs du test : le test est rejoué.
    ReplayTest,
}

/// Que faire quand la session d'un agent de la recette se termine.
pub fn end_action(kind: Kind, phase: &str, ok: bool, has_check: bool) -> EndAction {
    if !ok {
        return EndAction::Fail("session de l'agent interrompue ou en échec".into());
    }
    match (kind, phase) {
        (Kind::Review, PH_REVIEW) => EndAction::ReadReview,
        (Kind::Test, PH_TEST) => EndAction::ReadVerdict,
        (Kind::Test, PH_FIX) => EndAction::ReplayTest,
        (Kind::Agent | Kind::Review, _) if has_check => EndAction::RunCheck,
        _ => EndAction::Done,
    }
}

/// Verdict du testeur (`submit_verdict`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verdict {
    pub pass: bool,
    pub summary: String,
    pub failures: Vec<String>,
}

/// Suite d'une étape `test` selon le verdict de son testeur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestDecision {
    /// Tout passe : sortie à afficher.
    Done(String),
    /// Échec définitif (pas de verdict, ou plus de correction permise).
    Fail(String),
    /// Les échecs repartent à l'auteur avec ce message, puis le test est rejoué.
    Fix(String),
}

/// `attempts` corrections déjà demandées sur `retries` permises.
pub fn test_decision(verdict: Option<&Verdict>, attempts: u8, retries: u8) -> TestDecision {
    let Some(v) = verdict else {
        return TestDecision::Fail(
            "Le testeur n'a pas rendu de verdict : il doit appeler submit_verdict avant la fin de sa session.".into(),
        );
    };
    if v.pass {
        return TestDecision::Done(verdict_text(v));
    }
    match check_outcome(attempts, retries, false) {
        CheckOutcome::Retry => TestDecision::Fix(verdict_feedback(v, attempts + 1, retries)),
        _ => TestDecision::Fail(verdict_text(v)),
    }
}

/// Verdict sur quelques lignes : résumé puis échecs.
pub fn verdict_text(v: &Verdict) -> String {
    let mut out = format!(
        "{} : {}",
        if v.pass {
            "Tests réussis"
        } else {
            "Tests en échec"
        },
        v.summary.trim()
    );
    for f in &v.failures {
        out.push_str(&format!("\n- {}", f.trim()));
    }
    out
}

/// Message renvoyé à l'auteur quand le testeur a trouvé des échecs.
pub fn verdict_feedback(v: &Verdict, attempt: u8, retries: u8) -> String {
    format!(
        "Le testeur a trouvé des échecs (correction {attempt} sur {retries}).\n{}\n\nCorrige-les, relance les vérifications, puis termine avec task_done.",
        tail(&verdict_text(v), FEEDBACK_KEEP)
    )
}

/// Le budget est atteint (0 ou absent = illimité).
pub fn budget_hit(spent: f64, budget: Option<f64>) -> bool {
    budget.is_some_and(|b| b > 0.0 && spent >= b)
}

/// Le run n'a plus rien en cours ni à lancer : `Some(statut final)`.
pub fn finished(steps: &[RStep]) -> Option<&'static str> {
    if steps.iter().any(|s| s.status == RUNNING) || !ready(steps).is_empty() {
        return None;
    }
    if steps.iter().all(|s| s.status == DONE) {
        Some(RUN_DONE)
    } else {
        Some(RUN_FAILED)
    }
}

/// Fin de `s`, tronquée aux `n` derniers caractères.
pub fn tail(s: &str, n: usize) -> String {
    let s = s.trim_end();
    let count = s.chars().count();
    if count <= n {
        return s.to_string();
    }
    let cut: String = s.chars().skip(count - n).collect();
    format!("…{cut}")
}

/// Dernière ligne non vide d'une sortie.
pub fn last_line(s: &str) -> String {
    let l = s
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    tail(l, 160)
}

/// Message renvoyé à l'agent quand son check échoue.
pub fn check_feedback(cmd: &str, attempt: u8, retries: u8, output: &str) -> String {
    format!(
        "La commande de vérification `{cmd}` a échoué (correction {attempt} sur {retries}). Fin de la sortie :\n{}\n\nCorrige le problème, relance la commande jusqu'à ce qu'elle passe, puis termine avec task_done.",
        tail(output, FEEDBACK_KEEP)
    )
}

fn run_label(status: &str) -> &'static str {
    match status {
        RUN_DONE => "terminée",
        RUN_FAILED => "en échec",
        RUN_PAUSED => "en pause (budget atteint)",
        RUN_CANCELLED => "annulée",
        _ => "en cours",
    }
}

/// Bilan compact, sur une ligne : étape, statut, essais, coût, dernière ligne du check.
pub fn summary(name: &str, run_status: &str, steps: &[RStep], spent: f64) -> String {
    let parts: Vec<String> = steps
        .iter()
        .map(|s| {
            let mut p = format!("{} {}", s.ext_id, s.status);
            if s.status != TODO && s.status != BLOCKED {
                if matches!(s.kind, Kind::Agent | Kind::Review) {
                    p.push_str(&format!(" (essais {}", u16::from(s.attempts) + 1));
                } else {
                    p.push_str(" (");
                }
                if s.cost_usd > 0.0 {
                    p.push_str(&format!(
                        "{}${:.2}",
                        if p.ends_with('(') { "" } else { ", " },
                        s.cost_usd
                    ));
                }
                p.push(')');
                let l = last_line(&s.last_output);
                if !l.is_empty() && s.status == FAILED {
                    p.push_str(&format!(" : {l}"));
                }
            }
            p.replace(" ()", "")
        })
        .collect();
    format!(
        "[station] Recette « {name} » {} : {}. Coût total ${spent:.2}.",
        run_label(run_status),
        parts.join(" ; ")
    )
}

// ---------------------------------------------------------------------------
// Commande de vérification

/// Lance `cmd` dans `dir` (shell du système). Renvoie (succès, fin de sortie).
/// Au-delà de `timeout` le processus est tué et le check est en échec.
pub fn run_command(dir: &Path, cmd: &str, timeout: Duration) -> (bool, String) {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[cfg(windows)]
    let mut c = {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("cmd");
        c.arg("/C").raw_arg(cmd);
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        c
    };
    #[cfg(not(windows))]
    let mut c = {
        let mut c = Command::new("sh");
        c.args(["-c", cmd]);
        c
    };
    c.current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => return (false, format!("Lancement impossible : {e}")),
    };
    let buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let finished_readers = Arc::new(AtomicUsize::new(0));
    let mut readers = 0;
    let pipes: [Option<Box<dyn Read + Send>>; 2] = [
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    ];
    for pipe in pipes.into_iter().flatten() {
        readers += 1;
        let (buf, fin) = (buf.clone(), finished_readers.clone());
        std::thread::spawn(move || {
            let mut pipe = pipe;
            let mut chunk = [0u8; 4096];
            while let Ok(n) = pipe.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                if let Ok(mut b) = buf.lock() {
                    b.extend_from_slice(&chunk[..n]);
                    // Garde la mémoire bornée : on ne conserve que la fin.
                    if b.len() > 64 * 1024 {
                        let cut = b.len() - 32 * 1024;
                        b.drain(..cut);
                    }
                }
            }
            fin.fetch_add(1, Ordering::SeqCst);
        });
    }
    let start = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if start.elapsed() >= timeout => {
                timed_out = true;
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    let _ = Command::new("taskkill")
                        .args(["/PID", &child.id().to_string(), "/T", "/F"])
                        .creation_flags(0x0800_0000)
                        .output();
                }
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
            Err(_) => break None,
        }
    };
    // Laisse les lecteurs vider les tubes (un petit-fils peut les garder ouverts).
    let wait = Instant::now();
    while finished_readers.load(Ordering::SeqCst) < readers
        && wait.elapsed() < Duration::from_secs(2)
    {
        std::thread::sleep(Duration::from_millis(20));
    }
    let raw = buf.lock().map(|b| b.clone()).unwrap_or_default();
    let mut out = String::from_utf8_lossy(&raw).replace('\r', "");
    if timed_out {
        out.push_str(&format!(
            "\n[délai de {} s dépassé : commande interrompue]",
            timeout.as_secs()
        ));
    }
    let ok = status.is_some_and(|s| s.success());
    (ok, tail(&out, OUTPUT_KEEP))
}

// ---------------------------------------------------------------------------
// Base de données

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeRun {
    pub id: i64,
    pub project_id: i64,
    pub name: String,
    pub status: String,
    pub budget_usd: Option<f64>,
    pub spent_usd: f64,
    pub created_at: i64,
    pub ended_at: Option<i64>,
    /// Orchestrateur qui a soumis la recette (réveillé aux moments clés).
    pub owner_agent_id: Option<i64>,
}

pub fn init(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS recipe_runs (
            id INTEGER PRIMARY KEY,
            project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            name TEXT NOT NULL,
            json TEXT NOT NULL,
            status TEXT NOT NULL,
            budget_usd REAL,
            spent_usd REAL NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            ended_at INTEGER,
            owner_agent_id INTEGER
        )",
        [],
    )
    .map_err(db_err)?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS test_verdicts (
            agent_id INTEGER PRIMARY KEY,
            pass INTEGER NOT NULL,
            summary TEXT NOT NULL,
            failures TEXT NOT NULL,
            created_at INTEGER NOT NULL
        )",
        [],
    )
    .map_err(db_err)?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS recipes (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            json TEXT NOT NULL,
            created_at INTEGER NOT NULL
        )",
        [],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Enregistre le verdict d'un testeur (le dernier remplace le précédent).
pub fn save_verdict(conn: &Connection, agent_id: i64, v: &Verdict) -> Result<(), String> {
    conn.execute(
        "INSERT INTO test_verdicts (agent_id, pass, summary, failures, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(agent_id) DO UPDATE SET pass = excluded.pass,
            summary = excluded.summary, failures = excluded.failures,
            created_at = excluded.created_at",
        params![
            agent_id,
            i64::from(v.pass),
            v.summary,
            serde_json::to_string(&v.failures).map_err(|e| e.to_string())?,
            now_s()
        ],
    )
    .map(|_| ())
    .map_err(db_err)
}

pub fn load_verdict(conn: &Connection, agent_id: i64) -> Result<Option<Verdict>, String> {
    conn.query_row(
        "SELECT pass, summary, failures FROM test_verdicts WHERE agent_id = ?1",
        params![agent_id],
        |r| {
            Ok(Verdict {
                pass: r.get::<_, i64>(0)? != 0,
                summary: r.get(1)?,
                failures: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default(),
            })
        },
    )
    .optional()
    .map_err(db_err)
}

fn now_s() -> i64 {
    crate::usage::ingest::now_ms() / 1000
}

const RUN_COLS: &str =
    "id, project_id, name, status, budget_usd, spent_usd, created_at, ended_at, owner_agent_id";

fn run_row(r: &rusqlite::Row) -> rusqlite::Result<RecipeRun> {
    Ok(RecipeRun {
        id: r.get(0)?,
        project_id: r.get(1)?,
        name: r.get(2)?,
        status: r.get(3)?,
        budget_usd: r.get(4)?,
        spent_usd: r.get(5)?,
        created_at: r.get(6)?,
        ended_at: r.get(7)?,
        owner_agent_id: r.get(8)?,
    })
}

pub fn get_run(conn: &Connection, run_id: i64) -> Result<RecipeRun, String> {
    conn.query_row(
        &format!("SELECT {RUN_COLS} FROM recipe_runs WHERE id = ?1"),
        params![run_id],
        run_row,
    )
    .optional()
    .map_err(db_err)?
    .ok_or_else(|| "Recette introuvable".to_string())
}

/// Dernier run du projet (en cours ou terminé).
pub fn latest_run(conn: &Connection, project_id: i64) -> Result<Option<RecipeRun>, String> {
    conn.query_row(
        &format!(
            "SELECT {RUN_COLS} FROM recipe_runs WHERE project_id = ?1 ORDER BY id DESC LIMIT 1"
        ),
        params![project_id],
        run_row,
    )
    .optional()
    .map_err(db_err)
}

/// Run qui occupe le projet : proposé, en cours ou en pause.
fn active_run(conn: &Connection, project_id: i64) -> Result<Option<RecipeRun>, String> {
    Ok(latest_run(conn, project_id)?
        .filter(|r| matches!(r.status.as_str(), RUN_PROPOSED | RUN_RUNNING | RUN_PAUSED)))
}

fn set_run_status(conn: &Connection, run_id: i64, status: &str) -> Result<(), String> {
    let ended = matches!(status, RUN_DONE | RUN_FAILED | RUN_CANCELLED).then(now_s);
    crate::applog::info(format!("Recette {run_id} : statut {status}"));
    conn.execute(
        "UPDATE recipe_runs SET status = ?1, ended_at = ?2 WHERE id = ?3",
        params![status, ended, run_id],
    )
    .map(|_| ())
    .map_err(db_err)
}

const STEP_COLS: &str = "id, ext_id, kind, title, detail, status, phase, deps, of_ref, check_cmd, retries, attempts, agent_id, profile, tier_hint, cost_usd, last_output";

pub fn load_steps(conn: &Connection, run_id: i64) -> Result<Vec<RStep>, String> {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {STEP_COLS} FROM task_items WHERE recipe_run_id = ?1 ORDER BY id"
        ))
        .map_err(db_err)?;
    stmt.query_map(params![run_id], |r| {
        let list = |i: usize| -> rusqlite::Result<Vec<String>> {
            let raw: String = r.get(i)?;
            Ok(serde_json::from_str(&raw).unwrap_or_default())
        };
        let kind: String = r.get(2)?;
        Ok(RStep {
            id: r.get(0)?,
            ext_id: r.get(1)?,
            kind: Kind::parse(&kind).unwrap_or(Kind::Agent),
            title: r.get(3)?,
            detail: r.get(4)?,
            status: r.get(5)?,
            phase: r.get(6)?,
            deps: list(7)?,
            of: list(8)?,
            check: r.get(9)?,
            retries: r.get::<_, i64>(10)?.clamp(0, 255) as u8,
            attempts: r.get::<_, i64>(11)?.clamp(0, 255) as u8,
            agent_id: r.get(12)?,
            profile: r.get(13)?,
            tier: r.get(14)?,
            cost_usd: r.get(15)?,
            last_output: r.get(16)?,
        })
    })
    .map_err(db_err)?
    .collect::<Result<Vec<_>, _>>()
    .map_err(db_err)
}

fn step_by_id(conn: &Connection, task_id: i64) -> Result<(RecipeRun, Vec<RStep>, RStep), String> {
    let run_id: i64 = conn
        .query_row(
            "SELECT recipe_run_id FROM task_items WHERE id = ?1 AND recipe_run_id IS NOT NULL",
            params![task_id],
            |r| r.get(0),
        )
        .map_err(|_| "Étape introuvable".to_string())?;
    let run = get_run(conn, run_id)?;
    let steps = load_steps(conn, run_id)?;
    let s = steps
        .iter()
        .find(|s| s.id == task_id)
        .cloned()
        .ok_or("Étape introuvable")?;
    Ok((run, steps, s))
}

fn set_state(conn: &Connection, id: i64, status: &str, phase: &str) {
    let _ = conn.execute(
        "UPDATE task_items SET status = ?1, phase = ?2 WHERE id = ?3",
        params![status, phase, id],
    );
}

fn set_output(conn: &Connection, id: i64, out: &str) {
    let _ = conn.execute(
        "UPDATE task_items SET last_output = ?1 WHERE id = ?2",
        params![tail(out, OUTPUT_KEEP), id],
    );
}

/// Mémorise le contenu d'un run (étapes de la recette) en base.
fn insert_run(
    conn: &Connection,
    project_id: i64,
    owner: Option<i64>,
    recipe: &Recipe,
    status: &str,
) -> Result<i64, String> {
    // Un seul run par projet à l'écran : les anciens, terminés, sont effacés.
    conn.execute(
        "DELETE FROM task_items WHERE recipe_run_id IN
           (SELECT id FROM recipe_runs WHERE project_id = ?1)",
        params![project_id],
    )
    .map_err(db_err)?;
    conn.execute(
        "DELETE FROM recipe_runs WHERE project_id = ?1",
        params![project_id],
    )
    .map_err(db_err)?;
    let json = serde_json::to_string(recipe).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO recipe_runs (project_id, name, json, status, budget_usd, created_at, owner_agent_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![project_id, recipe.name, json, status, recipe.budget_usd, now_s(), owner],
    )
    .map_err(db_err)?;
    let run_id = conn.last_insert_rowid();
    for s in &recipe.steps {
        let detail = if s.kind == Kind::Review && s.brief.is_empty() {
            String::new()
        } else {
            s.brief.clone()
        };
        conn.execute(
            "INSERT INTO task_items
               (project_id, ext_id, title, detail, deps, status, profile, tier_hint, owner,
                kind, check_cmd, retries, attempts, of_ref, recipe_run_id)
             VALUES (?1, ?2, ?3, ?4, ?5, 'todo', ?6, ?7, ?8, ?9, ?10, ?11, 0, ?12, ?13)",
            params![
                project_id,
                s.id,
                s.title,
                detail,
                serde_json::to_string(&s.deps).unwrap_or_else(|_| "[]".into()),
                s.profile,
                s.tier,
                owner,
                s.kind.as_str(),
                s.command(),
                i64::from(s.retries),
                serde_json::to_string(&s.of).unwrap_or_else(|_| "[]".into()),
                run_id,
            ],
        )
        .map_err(db_err)?;
    }
    Ok(run_id)
}

pub fn profile_refs(conn: &Connection) -> Result<Vec<ProfileRef>, String> {
    Ok(profiles::list(conn)?
        .into_iter()
        .map(|p| ProfileRef {
            id: p.id,
            name: p.name,
            role: p.role,
        })
        .collect())
}

/// Résultat de `submit`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Submitted {
    pub run_id: i64,
    /// `proposed` (attend le bouton de l'interface) ou `running` (autonomie « Autonome »).
    pub status: String,
    /// Étapes dont `heavy` a été ramené à `standard` faute de `reason`.
    pub heavy_downgraded: Vec<String>,
}

/// Enregistre une recette soumise par l'orchestrateur `owner`. `saved` : nom
/// d'une recette enregistrée à rejouer au lieu d'un JSON complet.
pub fn submit(
    conn: &Connection,
    project_id: i64,
    owner: Option<i64>,
    recipe: Option<&Value>,
    saved: Option<&str>,
) -> Result<Submitted, String> {
    let profs = profile_refs(conn)?;
    let value: Value = match (recipe, saved) {
        (Some(v), _) => v.clone(),
        (None, Some(name)) => {
            let json: String = conn
                .query_row(
                    "SELECT json FROM recipes WHERE name = ?1 COLLATE NOCASE",
                    params![name.trim()],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db_err)?
                .ok_or_else(|| format!("Recette enregistrée inconnue : {name}"))?;
            serde_json::from_str(&json).map_err(|e| e.to_string())?
        }
        (None, None) => return Err("Paramètre `recipe` manquant (objet JSON attendu)".into()),
    };
    let (parsed, heavy_downgraded) = parse_recipe_noted(&value, &profs)?;
    match active_run(conn, project_id)? {
        Some(r) if r.status != RUN_PROPOSED => {
            return Err(format!(
                "Une recette est déjà {} (« {} ») : attends son bilan ou fais-la annuler",
                run_label(&r.status),
                r.name
            ));
        }
        _ => {}
    }
    let autonomous = crate::station::load(conn, project_id)
        .is_ok_and(|s| s.autonomy == profiles::Autonomy::Autonomous);
    let status = if autonomous {
        RUN_RUNNING
    } else {
        RUN_PROPOSED
    };
    let run_id = insert_run(conn, project_id, owner, &parsed, status)?;
    Ok(Submitted {
        run_id,
        status: status.to_string(),
        heavy_downgraded,
    })
}

/// Une session d'agent appartient à une recette en cours : ses fins ne sont pas
/// annoncées une à une à l'orchestrateur.
pub fn is_recipe_agent(conn: &Connection, agent_id: i64) -> bool {
    conn.query_row(
        "SELECT 1 FROM task_items t JOIN recipe_runs r ON r.id = t.recipe_run_id
         WHERE t.agent_id = ?1
           AND (r.status IN ('running', 'paused') OR r.ended_at >= strftime('%s', 'now') - 30)",
        params![agent_id],
        |_| Ok(true),
    )
    .optional()
    .ok()
    .flatten()
    .unwrap_or(false)
}

/// Étapes en forme compacte pour `recipe_status`.
pub fn status_json(run: &RecipeRun, steps: &[RStep]) -> Value {
    json!({
        "runId": run.id, "name": run.name, "status": run.status,
        "budgetUsd": run.budget_usd, "spentUsd": run.spent_usd,
        "steps": steps.iter().map(|s| json!({
            "id": s.ext_id, "kind": s.kind.as_str(), "status": s.status,
            "attempts": s.attempts, "costUsd": s.cost_usd,
            "lastLine": last_line(&s.last_output),
        })).collect::<Vec<_>>(),
    })
}

// ---------------------------------------------------------------------------
// Moteur

/// Les transitions d'état se font une à la fois.
static ENGINE: Mutex<()> = Mutex::new(());

fn emit(app: &tauri::AppHandle, project_id: i64) {
    let _ = app.emit("recipe-changed", project_id);
    let _ = app.emit("sessions-changed", ());
}

/// Lance le moteur hors du thread appelant (git et les CLI sont lents).
pub fn spawn_tick(app: &tauri::AppHandle, project_id: i64) {
    let app = app.clone();
    std::thread::spawn(move || tick(&app, project_id));
}

/// Réveille l'orchestrateur dans sa session (une ligne).
fn notify(app: &tauri::AppHandle, run: &RecipeRun, text: &str) {
    let Some(owner) = run.owner_agent_id else {
        return;
    };
    let terminals = app.state::<Terminals>();
    if let Some(s) = terminals
        .session_for_agent(owner)
        .filter(|s| s.status == Status::Running)
    {
        let _ = terminals.submit_line(s.session_id, text);
    }
}

fn agent_live(app: &tauri::AppHandle, agent_id: i64) -> bool {
    app.state::<Terminals>()
        .session_for_agent(agent_id)
        .is_some_and(|s| s.status == Status::Running)
}

/// Envoie `msg` à l'agent : dans son terminal s'il tourne, sinon il est relancé
/// dans son worktree avec ce message (même mécanisme que `send_review`).
fn feed_agent(app: &tauri::AppHandle, agent_id: i64, msg: &str) -> Result<(), String> {
    let terminals = app.state::<Terminals>();
    if let Some(s) = terminals
        .session_for_agent(agent_id)
        .filter(|s| s.status == Status::Running)
    {
        let on = terminals
            .buffer(s.session_id)
            .is_some_and(|b| crate::diff_comments::bracketed_paste_on(&b));
        return terminals.submit_line(
            s.session_id,
            &crate::diff_comments::terminal_payload(msg, on),
        );
    }
    let agent = {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        agents::get(&conn, agent_id)?
    };
    if agent.cli_id.is_none() || !Path::new(&agent.worktree_path).is_dir() {
        return Err(format!(
            "L'agent {agent_id} ne peut pas être relancé (CLI ou worktree introuvable)"
        ));
    }
    terminals.mark_auto(agent_id);
    crate::terminal::launch(
        app,
        agent.project_id,
        agent.cli_id.clone(),
        Some(agent.id),
        120,
        32,
        Some(msg),
    )
    .map(|_| ())
}

/// Boucle du moteur : lance tout ce qui est prêt, jusqu'à ce que plus rien ne bouge.
pub fn tick(app: &tauri::AppHandle, project_id: i64) {
    let _g = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    for _ in 0..64 {
        if !step_once(app, project_id) {
            break;
        }
    }
    emit(app, project_id);
}

/// Un passage : renvoie `true` si quelque chose a changé et qu'il faut repasser.
fn step_once(app: &tauri::AppHandle, project_id: i64) -> bool {
    let db = app.state::<Db>();
    let (run, mut steps) = {
        let Ok(conn) = db.0.lock() else { return false };
        let Ok(Some(run)) = latest_run(&conn, project_id) else {
            return false;
        };
        if run.status != RUN_RUNNING {
            return false;
        }
        let Ok(steps) = load_steps(&conn, run.id) else {
            return false;
        };
        (run, steps)
    };
    // Étapes bloquées par un échec.
    let to_block = blocked(&steps);
    if !to_block.is_empty() {
        if let Ok(conn) = db.0.lock() {
            for id in &to_block {
                set_state(&conn, *id, BLOCKED, "");
            }
        }
        for s in steps.iter_mut().filter(|s| to_block.contains(&s.id)) {
            s.status = BLOCKED.into();
        }
    }
    let spent: f64 = steps.iter().map(|s| s.cost_usd).sum();
    if (spent - run.spent_usd).abs() > f64::EPSILON
        && let Ok(conn) = db.0.lock()
    {
        let _ = conn.execute(
            "UPDATE recipe_runs SET spent_usd = ?1 WHERE id = ?2",
            params![spent, run.id],
        );
    }
    // Budget : plus de nouvelle étape, celles en cours finissent.
    if budget_hit(spent, run.budget_usd) && steps.iter().any(|s| s.status == TODO) {
        if let Ok(conn) = db.0.lock() {
            let _ = set_run_status(&conn, run.id, RUN_PAUSED);
        }
        notify(
            app,
            &run,
            &format!(
                "[station] Recette « {} » en pause : budget de ${:.2} atteint (${spent:.2} dépensés). Les étapes en cours finissent, aucune nouvelle ne démarre.",
                run.name,
                run.budget_usd.unwrap_or(0.0)
            ),
        );
        return false;
    }
    if let Some(end) = finished(&steps) {
        if let Ok(conn) = db.0.lock() {
            let _ = set_run_status(&conn, run.id, end);
        }
        notify(app, &run, &summary(&run.name, end, &steps, spent));
        return false;
    }
    // Échecs définitifs : l'orchestrateur est prévenu une seule fois par étape.
    for s in steps
        .iter()
        .filter(|s| s.status == FAILED && s.phase != PH_NOTIFIED)
    {
        if let Ok(conn) = db.0.lock() {
            set_state(&conn, s.id, FAILED, PH_NOTIFIED);
        }
        let l = last_line(&s.last_output);
        notify(
            app,
            &run,
            &format!(
                "[station] Recette « {} » : l'étape « {} » a échoué définitivement après {} essai(s){}. Les étapes indépendantes continuent ; l'utilisateur peut la relancer dans l'app. Bilan à la fin.",
                run.name,
                s.ext_id,
                u16::from(s.attempts) + 1,
                if l.is_empty() {
                    String::new()
                } else {
                    format!(" : {l}")
                }
            ),
        );
    }
    let mut progress = false;
    for id in ready(&steps) {
        let Some(s) = steps.iter().find(|s| s.id == id).cloned() else {
            continue;
        };
        match s.kind {
            Kind::Check => {
                if let Ok(conn) = db.0.lock() {
                    set_state(&conn, s.id, RUNNING, PH_CHECK);
                }
                spawn_check(app, s.id);
                progress = true;
            }
            Kind::Merge => {
                if let Ok(conn) = db.0.lock() {
                    set_state(&conn, s.id, RUNNING, "");
                }
                let result = run_merge(app, &run, &steps, &s);
                if let Ok(conn) = db.0.lock() {
                    match &result {
                        Ok(msg) => {
                            set_output(&conn, s.id, msg);
                            set_state(&conn, s.id, DONE, "");
                        }
                        Err(e) => {
                            set_output(&conn, s.id, e);
                            set_state(&conn, s.id, FAILED, "");
                        }
                    }
                }
                if result.is_ok() {
                    let _ = crate::cleanup::run(app, project_id);
                }
                progress = true;
            }
            Kind::Agent | Kind::Review | Kind::Test => {
                {
                    let Ok(conn) = db.0.lock() else { break };
                    if crate::station::check_agent_limit(&conn, project_id).is_err() {
                        break;
                    }
                    let phase = match s.kind {
                        Kind::Review => PH_REVIEW,
                        Kind::Test => PH_TEST,
                        _ => PH_AGENT,
                    };
                    set_state(&conn, s.id, RUNNING, phase);
                }
                match launch_step(app, &run, &steps, &s) {
                    Ok(Some(agent)) => {
                        if let Ok(conn) = db.0.lock() {
                            let _ = conn.execute(
                                "UPDATE task_items SET agent_id = ?1 WHERE id = ?2",
                                params![agent, s.id],
                            );
                        }
                    }
                    Ok(None) => {
                        if let Ok(conn) = db.0.lock() {
                            set_output(&conn, s.id, "rien à relire");
                            set_state(&conn, s.id, DONE, "");
                        }
                    }
                    Err(e) => {
                        if let Ok(conn) = db.0.lock() {
                            set_output(&conn, s.id, &e);
                            set_state(&conn, s.id, FAILED, "");
                        }
                    }
                }
                progress = true;
            }
        }
    }
    progress
}

fn default_profile(list: &[profiles::Profile]) -> Option<profiles::Profile> {
    list.iter()
        .find(|p| p.role == Role::Dev)
        .or_else(|| list.iter().find(|p| p.role != Role::Orchestrator))
        .cloned()
}

/// Lance l'agent d'une étape `agent`, `review` ou `test`. `Ok(None)` : rien à faire.
fn launch_step(
    app: &tauri::AppHandle,
    run: &RecipeRun,
    steps: &[RStep],
    s: &RStep,
) -> Result<Option<i64>, String> {
    let db = app.state::<Db>();
    let root = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("worktrees");
    let list = {
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        profiles::list(&conn)?
    };
    let by_role = |role: Role| list.iter().find(|p| p.role == role).cloned();
    let named = |n: &Option<String>| {
        n.as_deref().and_then(|n| {
            list.iter()
                .find(|p| p.role != Role::Orchestrator && p.name.eq_ignore_ascii_case(n))
                .cloned()
        })
    };
    match s.kind {
        Kind::Agent => {
            let profile = named(&s.profile)
                .or_else(|| default_profile(&list))
                .ok_or("Aucun profil d'agent disponible")?;
            // Les agents dont on part sont ceux du travail des dépendances.
            let all: Vec<taskgraph::TaskItem> = steps
                .iter()
                .map(|x| taskgraph::TaskItem {
                    id: x.id,
                    project_id: run.project_id,
                    ext_id: x.ext_id.clone(),
                    title: x.title.clone(),
                    detail: x.detail.clone(),
                    deps: x.deps.clone(),
                    status: x.status.clone(),
                    agent_id: owner_agent(steps, &x.ext_id),
                    tier: None,
                    level: 0,
                    agent_name: None,
                    cost_usd: 0.0,
                    duration_secs: None,
                })
                .collect();
            let mut task = all
                .iter()
                .find(|t| t.id == s.id)
                .cloned()
                .ok_or("Étape introuvable")?;
            task.agent_id = None;
            if let Some(cmd) = &s.check {
                task.detail.push_str(&format!(
                    "\n\nLa station lancera `{cmd}` à ta fin et te renverra l'erreur si elle échoue : lance-la toi-même avant de terminer."
                ));
            }
            let hints = taskgraph::LaunchHints {
                tier: s.tier.as_deref().and_then(routing::Tier::parse),
                owner: run.owner_agent_id,
            };
            taskgraph::launch_one(app, &root, &profile, &task, &all, &hints).map(|(a, _)| Some(a))
        }
        Kind::Review => {
            let author_id =
                s.of.first()
                    .and_then(|o| step(steps, o))
                    .and_then(|a| a.agent_id)
                    .ok_or("L'auteur à relire n'a pas d'agent")?;
            let (author, profile) = {
                let conn = db.0.lock().map_err(|e| e.to_string())?;
                (
                    agents::get(&conn, author_id)?,
                    by_role(Role::Reviewer)
                        .or_else(|| named(&s.profile))
                        .ok_or("Aucun profil relecteur")?,
                )
            };
            let wt = Path::new(&author.worktree_path);
            let files = crate::git::diff_files(wt, &author.base_branch)?;
            if files.is_empty() {
                return Ok(None);
            }
            let stats = crate::git::diff_stats(wt, &author.base_branch)?;
            let mut brief = crate::diff_comments::review_brief(&author, &stats, &files);
            if !s.detail.trim().is_empty() {
                brief.push_str(&format!(
                    "\n\nConsigne de l'orchestrateur : {}",
                    s.detail.trim()
                ));
            }
            let snap = crate::git::snapshot_commit(wt)?;
            spawn_helper(
                app,
                &root,
                run,
                s,
                &profile,
                Some(&snap),
                brief,
                Some(author_id),
            )
            .map(Some)
        }
        Kind::Test => {
            let profile = by_role(Role::Tester)
                .or_else(|| named(&s.profile))
                .ok_or("Aucun profil testeur")?;
            let snap = owner_agent(steps, &s.ext_id)
                .and_then(|a| {
                    let conn = db.0.lock().ok()?;
                    agents::get(&conn, a).ok()
                })
                .and_then(|a| crate::git::snapshot_commit(Path::new(&a.worktree_path)).ok());
            let brief = format!(
                "{}\n\nTu testes sans modifier le code. Ton worktree contient le travail à vérifier. Rends compte de ce qui marche et de ce qui ne marche pas.",
                s.detail.trim()
            );
            spawn_helper(app, &root, run, s, &profile, snap.as_deref(), brief, None).map(Some)
        }
        _ => Err("Étape sans agent".into()),
    }
}

/// Crée et lance un relecteur ou un testeur (départ sur le travail de l'auteur).
#[allow(clippy::too_many_arguments)]
fn spawn_helper(
    app: &tauri::AppHandle,
    root: &Path,
    run: &RecipeRun,
    s: &RStep,
    profile: &profiles::Profile,
    start: Option<&str>,
    mut brief: String,
    review_of: Option<i64>,
) -> Result<i64, String> {
    let db = app.state::<Db>();
    let name: String = format!("{} {}", s.ext_id, s.title)
        .chars()
        .take(48)
        .collect();
    let mut agent = agents::create_from(
        &db.0,
        root,
        run.project_id,
        &name,
        Some(&profile.cli_id),
        Some(profile.id),
        start,
        None,
    )?;
    let fail = |agent: &agents::Agent, e: String| {
        let _ = agents::remove(&db.0, agent.id, true);
        e
    };
    {
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        if routing::is_auto(profile.model.as_deref()) {
            let tier = s.tier.as_deref().and_then(routing::Tier::parse).unwrap_or(
                if review_of.is_none() {
                    routing::Tier::Light
                } else {
                    routing::Tier::Standard
                },
            );
            if let Err(e) = agents::set_tier(&conn, &mut agent, tier) {
                drop(conn);
                return Err(fail(&agent, e));
            }
        }
        if let Some(a) = review_of
            && let Err(e) = agents::set_review_of(&conn, &mut agent, a)
        {
            drop(conn);
            return Err(fail(&agent, e));
        }
        if let Some(owner) = run.owner_agent_id {
            let _ = conn.execute(
                "UPDATE agents SET parent_agent_id = ?1 WHERE id = ?2",
                params![owner, agent.id],
            );
        }
        brief.push_str(&crate::spec::review_addendum(&conn, run.project_id));
    }
    app.state::<Terminals>().mark_auto(agent.id);
    crate::terminal::launch(
        app,
        run.project_id,
        agent.cli_id.clone(),
        Some(agent.id),
        120,
        32,
        Some(&brief),
    )
    .map_err(|e| fail(&agent, format!("Démarrage de l'agent impossible : {e}")))?;
    Ok(agent.id)
}

/// Fusionne les branches de `of`, dans l'ordre, dans la base du projet.
fn run_merge(
    app: &tauri::AppHandle,
    run: &RecipeRun,
    steps: &[RStep],
    s: &RStep,
) -> Result<String, String> {
    let db = app.state::<Db>();
    let (repo_path, authors) = {
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let path = projects::list(&conn)?
            .into_iter()
            .find(|p| p.id == run.project_id)
            .map(|p| p.path)
            .ok_or("Projet introuvable")?;
        let mut authors = Vec::new();
        for o in &s.of {
            let id = step(steps, o)
                .and_then(|x| x.agent_id)
                .ok_or_else(|| format!("L'étape {o} n'a pas d'agent à fusionner"))?;
            authors.push((o.clone(), agents::get(&conn, id)?));
        }
        (path, authors)
    };
    let repo = Path::new(&repo_path);
    if !crate::git::is_repo(repo) {
        return Err("Le projet n'est pas un dépôt git".into());
    }
    if !crate::git::is_clean(repo)? {
        return Err("Le dépôt principal a des modifications non commitées : fusion refusée".into());
    }
    let mut merged = Vec::new();
    for (ext, a) in &authors {
        let wt = Path::new(&a.worktree_path);
        if wt.is_dir() {
            crate::git::commit_all(wt, &format!("Recette « {} » : travail de {ext}", run.name))?;
        }
        if let crate::git::MergeCheck::Conflicts(files) =
            crate::git::merge_check(repo, "HEAD", &a.branch)
        {
            return Err(format!(
                "Conflit sur {ext} avec la base ({}) : rien d'autre n'est fusionné, résolution manuelle",
                files.join(", ")
            ));
        }
        crate::git::merge_branch(
            repo,
            &a.branch,
            &format!("Recette « {} » : fusion de {ext}", run.name),
        )
        .map_err(|e| format!("Fusion de {ext} impossible : {e}"))?;
        merged.push(ext.clone());
    }
    Ok(format!("fusionné : {}", merged.join(", ")))
}

// --- checks ---------------------------------------------------------------

/// Lance la vérification de l'étape dans un thread (timeout 10 min).
fn spawn_check(app: &tauri::AppHandle, task_id: i64) {
    let app = app.clone();
    std::thread::spawn(move || {
        let plan = {
            let db = app.state::<Db>();
            let Ok(conn) = db.0.lock() else { return };
            let Ok((_, steps, s)) = step_by_id(&conn, task_id) else {
                return;
            };
            check_plan(&steps, &s).and_then(|p| {
                agents::get(&conn, p.agent_id)
                    .ok()
                    .map(|a| (p, a.worktree_path))
            })
        };
        let (ok, out) = match plan {
            Some((p, dir)) if Path::new(&dir).is_dir() => {
                run_command(Path::new(&dir), &p.cmd, CHECK_TIMEOUT)
            }
            Some(_) => (false, "worktree introuvable".to_string()),
            None => (false, "check sans commande ou sans worktree".to_string()),
        };
        check_done(&app, task_id, ok, &out);
    });
}

/// Résultat d'un check : étape terminée, renvoyée à l'agent ou en échec.
fn check_done(app: &tauri::AppHandle, task_id: i64, ok: bool, output: &str) {
    let _g = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    let db = app.state::<Db>();
    let (run, steps, s) = {
        let Ok(conn) = db.0.lock() else { return };
        let Ok(x) = step_by_id(&conn, task_id) else {
            return;
        };
        x
    };
    if s.status != RUNNING || !matches!(run.status.as_str(), RUN_RUNNING | RUN_PAUSED) {
        return;
    }
    let plan = check_plan(&steps, &s);
    let retries = plan.as_ref().map_or(0, |p| p.retries);
    let verdict = check_outcome(s.attempts, retries, ok);
    let mut feed: Option<(i64, String)> = None;
    {
        let Ok(conn) = db.0.lock() else { return };
        set_output(&conn, s.id, output);
        match verdict {
            CheckOutcome::Pass => set_state(&conn, s.id, DONE, ""),
            CheckOutcome::Fail => set_state(&conn, s.id, FAILED, ""),
            CheckOutcome::Retry => {
                let _ = conn.execute(
                    "UPDATE task_items SET attempts = attempts + 1 WHERE id = ?1",
                    params![s.id],
                );
                set_state(&conn, s.id, RUNNING, PH_FIX);
                if let Some(p) = &plan {
                    feed = Some((
                        p.agent_id,
                        check_feedback(&p.cmd, s.attempts + 1, p.retries, output),
                    ));
                }
            }
        }
    }
    if let Some((agent, msg)) = feed
        && let Err(e) = feed_agent(app, agent, &msg)
        && let Ok(conn) = db.0.lock()
    {
        set_output(&conn, s.id, &e);
        set_state(&conn, s.id, FAILED, "");
    }
    for _ in 0..64 {
        if !step_once(app, run.project_id) {
            break;
        }
    }
    emit(app, run.project_id);
}

// --- fins d'agents ---------------------------------------------------------

/// Une session d'agent vient de se terminer : si elle appartient à une recette,
/// l'étape passe à la suite (hors du thread appelant, git est lent).
pub fn on_agent_ended(app: &tauri::AppHandle, agent_id: i64, code: Option<u32>, stopped: bool) {
    let app = app.clone();
    std::thread::spawn(move || {
        if agent_live(&app, agent_id) {
            return;
        }
        handle_end(&app, agent_id, code == Some(0) && !stopped);
    });
}

fn handle_end(app: &tauri::AppHandle, agent_id: i64, ok: bool) {
    let _g = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    let db = app.state::<Db>();
    let (run, steps) = {
        let Ok(conn) = db.0.lock() else { return };
        let Ok(agent) = agents::get(&conn, agent_id) else {
            return;
        };
        // Coût cumulé de l'agent d'après les journaux d'usage.
        let cost = crate::history::agent_cost(&conn, &agent);
        let _ = conn.execute(
            "UPDATE task_items SET cost_usd = ?1 WHERE agent_id = ?2 AND recipe_run_id IS NOT NULL",
            params![cost, agent_id],
        );
        let Ok(Some(run)) = latest_run(&conn, agent.project_id)
            .map(|r| r.filter(|r| matches!(r.status.as_str(), RUN_RUNNING | RUN_PAUSED)))
        else {
            return;
        };
        let Ok(steps) = load_steps(&conn, run.id) else {
            return;
        };
        (run, steps)
    };
    let own = steps.iter().find(|s| {
        s.status == RUNNING
            && matches!(s.kind, Kind::Agent | Kind::Review | Kind::Test)
            && s.agent_id == Some(agent_id)
            && s.phase != PH_FIX
    });
    // Un relecteur a renvoyé des remarques : l'auteur vient de finir sa correction.
    let fixing = steps.iter().find(|s| {
        s.status == RUNNING
            && s.phase == PH_FIX
            && match s.kind {
                Kind::Review => {
                    s.of.first()
                        .and_then(|o| step(&steps, o))
                        .and_then(|a| a.agent_id)
                        == Some(agent_id)
                }
                Kind::Agent => s.agent_id == Some(agent_id),
                Kind::Test => owner_agent(&steps, &s.ext_id) == Some(agent_id),
                _ => false,
            }
    });
    if let Some(s) = own.or(fixing) {
        let has_check = check_plan(&steps, s).is_some();
        let action = end_action(s.kind, &s.phase, ok, has_check);
        let Ok(conn) = db.0.lock() else { return };
        match action {
            EndAction::Done => set_state(&conn, s.id, DONE, ""),
            EndAction::Fail(why) => {
                set_output(&conn, s.id, &why);
                set_state(&conn, s.id, FAILED, "");
            }
            EndAction::RunCheck => {
                set_state(&conn, s.id, RUNNING, PH_CHECK);
                drop(conn);
                spawn_check(app, s.id);
            }
            EndAction::ReplayTest => {
                // Nouveau testeur au prochain passage (les essais restent comptés).
                set_state(&conn, s.id, TODO, "");
            }
            EndAction::ReadVerdict => {
                let verdict = s
                    .agent_id
                    .and_then(|a| load_verdict(&conn, a).ok().flatten());
                match test_decision(verdict.as_ref(), s.attempts, s.retries) {
                    TestDecision::Done(out) => {
                        set_output(&conn, s.id, &out);
                        set_state(&conn, s.id, DONE, "");
                    }
                    TestDecision::Fail(why) => {
                        set_output(&conn, s.id, &why);
                        set_state(&conn, s.id, FAILED, "");
                    }
                    TestDecision::Fix(msg) => {
                        let author = owner_agent(&steps, &s.ext_id);
                        let _ = conn.execute(
                            "UPDATE task_items SET attempts = attempts + 1 WHERE id = ?1",
                            params![s.id],
                        );
                        drop(conn);
                        let sent = author
                            .ok_or_else(|| "auteur introuvable".to_string())
                            .and_then(|a| feed_agent(app, a, &msg));
                        if let Ok(conn) = db.0.lock() {
                            match sent {
                                Ok(()) => {
                                    set_output(
                                        &conn,
                                        s.id,
                                        "échecs renvoyés à l'auteur, le test sera rejoué",
                                    );
                                    set_state(&conn, s.id, RUNNING, PH_FIX);
                                }
                                Err(e) => {
                                    set_output(&conn, s.id, &e);
                                    set_state(&conn, s.id, FAILED, "");
                                }
                            }
                        }
                    }
                }
            }
            EndAction::ReadReview => {
                let author =
                    s.of.first()
                        .and_then(|o| step(&steps, o))
                        .and_then(|a| a.agent_id);
                let open = author
                    .map(|a| {
                        crate::diff_comments::list(&conn, a)
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|c| c.status == crate::diff_comments::STATUS_OPEN)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                if open.is_empty() {
                    set_output(&conn, s.id, "aucune remarque");
                    set_state(&conn, s.id, DONE, "");
                } else {
                    let msg = crate::diff_comments::compose_message(&open);
                    let ids: Vec<i64> = open.iter().map(|c| c.id).collect();
                    drop(conn);
                    let sent = author
                        .ok_or_else(|| "auteur introuvable".to_string())
                        .and_then(|a| feed_agent(app, a, &msg));
                    if let Ok(conn) = db.0.lock() {
                        match sent {
                            Ok(()) => {
                                let _ = crate::diff_comments::mark_sent(&conn, &ids);
                                set_output(
                                    &conn,
                                    s.id,
                                    &format!("{} remarque(s) renvoyée(s) à l'auteur", ids.len()),
                                );
                                set_state(&conn, s.id, RUNNING, PH_FIX);
                                if let Some(a) = author {
                                    let _ = app.emit("diff-comments-changed", a);
                                }
                            }
                            Err(e) => {
                                set_output(&conn, s.id, &e);
                                set_state(&conn, s.id, FAILED, "");
                            }
                        }
                    }
                }
            }
        }
    }
    for _ in 0..64 {
        if !step_once(app, run.project_id) {
            break;
        }
    }
    emit(app, run.project_id);
}

// --- rattrapage des fins d'agents manquées -----------------------------------

/// Agent responsable d'une étape en cours : son agent, ou l'auteur qui corrige.
fn responsible_agent(steps: &[RStep], s: &RStep) -> Option<i64> {
    if s.phase != PH_FIX {
        return s.agent_id;
    }
    match s.kind {
        Kind::Review => {
            s.of.first()
                .and_then(|o| step(steps, o))
                .and_then(|a| a.agent_id)
        }
        Kind::Agent => s.agent_id,
        Kind::Test => owner_agent(steps, &s.ext_id),
        _ => None,
    }
}

/// Étapes « en cours » dont l'agent est déjà terminé : `(agent, réussite)`.
/// `ended(agent)` donne `Some(ok)` si sa dernière session est finie.
pub fn orphan_ends(steps: &[RStep], ended: &dyn Fn(i64) -> Option<bool>) -> Vec<(i64, bool)> {
    let mut out: Vec<(i64, bool)> = Vec::new();
    for s in steps.iter().filter(|s| {
        s.status == RUNNING
            && s.phase != PH_CHECK
            && matches!(s.kind, Kind::Agent | Kind::Review | Kind::Test)
    }) {
        if let Some(a) = responsible_agent(steps, s)
            && let Some(ok) = ended(a)
            && !out.iter().any(|(x, _)| *x == a)
        {
            out.push((a, ok));
        }
    }
    out
}

/// Conclut les étapes dont la fin d'agent n'a pas été traitée (événement perdu,
/// course au lancement…). Jamais d'attente infinie sur un agent terminé.
pub fn reap(app: &tauri::AppHandle, project_id: i64) {
    let orphans = {
        let db = app.state::<Db>();
        let Ok(conn) = db.0.lock() else { return };
        let Ok(Some(run)) = latest_run(&conn, project_id)
            .map(|r| r.filter(|r| matches!(r.status.as_str(), RUN_RUNNING | RUN_PAUSED)))
        else {
            return;
        };
        let Ok(steps) = load_steps(&conn, run.id) else {
            return;
        };
        let terminals = app.state::<Terminals>();
        orphan_ends(&steps, &|a| {
            terminals
                .session_for_agent(a)
                .filter(|s| s.status != Status::Running)
                .map(|s| s.exit_code == Some(0) && !s.stopped)
        })
    };
    for (agent, ok) in orphans {
        handle_end(app, agent, ok);
    }
}

// --- reprise au démarrage ---------------------------------------------------

/// Au démarrage, les runs `running` reprennent là où la base les a laissés :
/// un check interrompu est relancé ; une étape dont l'agent ne tourne plus
/// (et n'a pas été relancé par la reprise des agents) repart de zéro.
pub fn resume_on_start(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        // Laisse la reprise des agents interrompus démarrer ses sessions.
        std::thread::sleep(Duration::from_secs(5));
        let runs: Vec<(i64, i64)> = {
            let db = app.state::<Db>();
            let Ok(conn) = db.0.lock() else { return };
            let Ok(mut stmt) =
                conn.prepare("SELECT id, project_id FROM recipe_runs WHERE status = 'running'")
            else {
                return;
            };
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .map(|rows| rows.flatten().collect())
                .unwrap_or_default()
        };
        for (run_id, project_id) in runs {
            {
                let _g = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
                let db = app.state::<Db>();
                let Ok(conn) = db.0.lock() else { continue };
                let Ok(steps) = load_steps(&conn, run_id) else {
                    continue;
                };
                let mut checks = Vec::new();
                for s in steps.iter().filter(|s| s.status == RUNNING) {
                    if s.phase == PH_CHECK {
                        checks.push(s.id);
                        continue;
                    }
                    let live = s.agent_id.is_some_and(|a| agent_live(&app, a))
                        || (s.phase == PH_FIX
                            && s.of
                                .first()
                                .and_then(|o| step(&steps, o))
                                .and_then(|a| a.agent_id)
                                .is_some_and(|a| agent_live(&app, a)));
                    if !live {
                        set_state(&conn, s.id, TODO, "");
                    }
                }
                drop(conn);
                for id in checks {
                    spawn_check(&app, id);
                }
            }
            reap(&app, project_id);
            tick(&app, project_id);
        }
    });
}

// ---------------------------------------------------------------------------
// Commandes Tauri

/// Run et ses étapes, tel que l'interface l'affiche.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunView {
    pub run: RecipeRun,
    pub steps: Vec<RStep>,
}

fn view(conn: &Connection, run: RecipeRun) -> Result<RunView, String> {
    let steps = load_steps(conn, run.id)?;
    Ok(RunView { run, steps })
}

/// Run courant du projet (ou le dernier terminé), `null` s'il n'y en a pas.
#[tauri::command]
pub async fn recipe_run_get(
    app: tauri::AppHandle,
    project_id: i64,
) -> Result<Option<RunView>, String> {
    // Rattrape en tâche de fond les fins d'agents manquées (l'UI se rafraîchit via `emit`).
    let bg = app.clone();
    std::thread::spawn(move || reap(&bg, project_id));
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        latest_run(&conn, project_id)?
            .map(|r| view(&conn, r))
            .transpose()
    })
    .await
}

/// Démarre un run `proposed`, ou reprend un run `paused` (`budget_usd` : nouveau budget).
#[tauri::command]
pub async fn recipe_start(
    app: tauri::AppHandle,
    run_id: i64,
    budget_usd: Option<f64>,
) -> Result<RecipeRun, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let run = {
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            let run = get_run(&conn, run_id)?;
            if !matches!(run.status.as_str(), RUN_PROPOSED | RUN_PAUSED) {
                return Err(format!(
                    "Recette {} : démarrage impossible",
                    run_label(&run.status)
                ));
            }
            if latest_run(&conn, run.project_id)?.is_none_or(|l| l.id != run.id) {
                return Err("Recette remplacée par une plus récente".into());
            }
            if let Some(b) = budget_usd {
                if !(b.is_finite() && b > 0.0 && b <= MAX_BUDGET) {
                    return Err(format!("Budget invalide (entre 0 et {MAX_BUDGET})"));
                }
                conn.execute(
                    "UPDATE recipe_runs SET budget_usd = ?1 WHERE id = ?2",
                    params![b, run_id],
                )
                .map_err(db_err)?;
            }
            let run = get_run(&conn, run_id)?;
            if run.status == RUN_PAUSED && budget_hit(run.spent_usd, run.budget_usd) {
                return Err("Budget atteint : relève-le pour reprendre".into());
            }
            set_run_status(&conn, run_id, RUN_RUNNING)?;
            get_run(&conn, run_id)?
        };
        spawn_tick(&app, run.project_id);
        emit(&app, run.project_id);
        Ok(run)
    })
    .await
}

/// Annule le run et arrête les agents de ses étapes en cours.
#[tauri::command]
pub async fn recipe_cancel(app: tauri::AppHandle, run_id: i64) -> Result<RecipeRun, String> {
    crate::blocking(move || {
        let _g = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
        let db = app.state::<Db>();
        let (run, steps) = {
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            let run = get_run(&conn, run_id)?;
            if !matches!(run.status.as_str(), RUN_PROPOSED | RUN_RUNNING | RUN_PAUSED) {
                return Err("Recette déjà terminée".into());
            }
            set_run_status(&conn, run_id, RUN_CANCELLED)?;
            let steps = load_steps(&conn, run_id)?;
            for s in steps
                .iter()
                .filter(|s| s.status == RUNNING || s.status == TODO)
            {
                set_output(&conn, s.id, "annulée");
                set_state(
                    &conn,
                    s.id,
                    if s.status == RUNNING { FAILED } else { BLOCKED },
                    "",
                );
            }
            (get_run(&conn, run_id)?, steps)
        };
        let terminals = app.state::<Terminals>();
        for s in steps.iter().filter(|s| s.status == RUNNING) {
            let mut targets = vec![s.agent_id];
            if s.phase == PH_FIX {
                targets.push(
                    s.of.first()
                        .and_then(|o| step(&steps, o))
                        .and_then(|a| a.agent_id),
                );
            }
            for a in targets.into_iter().flatten() {
                if let Some(sess) = terminals
                    .session_for_agent(a)
                    .filter(|x| x.status == Status::Running)
                {
                    let _ = terminals.kill(sess.session_id);
                }
            }
        }
        emit(&app, run.project_id);
        Ok(run)
    })
    .await
}

/// Relance une étape `failed` : elle repasse `todo` (essais remis à zéro), ses
/// dépendants bloqués sont débloqués et un run terminé en échec reprend.
#[tauri::command]
pub async fn recipe_retry_step(app: tauri::AppHandle, task_id: i64) -> Result<RecipeRun, String> {
    crate::blocking(move || {
        let _g = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
        let db = app.state::<Db>();
        let run = {
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            let (run, steps, s) = step_by_id(&conn, task_id)?;
            if s.status != FAILED {
                return Err("Seule une étape en échec peut être relancée".into());
            }
            if !matches!(run.status.as_str(), RUN_RUNNING | RUN_PAUSED | RUN_FAILED) {
                return Err("Cette recette n'accepte plus de relance".into());
            }
            conn.execute(
                "UPDATE task_items SET status = 'todo', phase = '', attempts = 0, last_output = '', agent_id = NULL
                 WHERE id = ?1",
                params![task_id],
            )
            .map_err(db_err)?;
            for b in steps.iter().filter(|b| b.status == BLOCKED) {
                set_state(&conn, b.id, TODO, "");
            }
            if run.status == RUN_FAILED {
                conn.execute(
                    "UPDATE recipe_runs SET status = 'running', ended_at = NULL WHERE id = ?1",
                    params![run.id],
                )
                .map_err(db_err)?;
            }
            get_run(&conn, run.id)?
        };
        drop(_g);
        spawn_tick(&app, run.project_id);
        emit(&app, run.project_id);
        Ok(run)
    })
    .await
}

/// Enregistre la recette du run sous `name` (remplace une recette de même nom).
#[tauri::command]
pub async fn recipe_save(app: tauri::AppHandle, run_id: i64, name: String) -> Result<i64, String> {
    crate::blocking(move || {
        let name = name.trim().to_string();
        if name.is_empty() || name.chars().count() > 80 {
            return Err("Nom invalide (1 à 80 caractères)".into());
        }
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let json: String = conn
            .query_row("SELECT json FROM recipe_runs WHERE id = ?1", params![run_id], |r| r.get(0))
            .map_err(|_| "Recette introuvable".to_string())?;
        let mut v: Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
        v["name"] = json!(name);
        conn.execute(
            "INSERT INTO recipes (name, json, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(name) DO UPDATE SET json = excluded.json, created_at = excluded.created_at",
            params![name, v.to_string(), now_s()],
        )
        .map_err(db_err)?;
        conn.query_row("SELECT id FROM recipes WHERE name = ?1", params![name], |r| r.get(0))
            .map_err(db_err)
    })
    .await
}

/// Recette enregistrée.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedRecipe {
    pub id: i64,
    pub name: String,
    pub created_at: i64,
    /// Résumé : (id, kind, titre) de chaque étape.
    pub steps: Vec<Value>,
    /// Recette complète (celle qu'on peut resoumettre).
    pub recipe: Value,
}

pub fn saved_list(conn: &Connection) -> Result<Vec<SavedRecipe>, String> {
    let mut stmt = conn
        .prepare("SELECT id, name, json, created_at FROM recipes ORDER BY name COLLATE NOCASE")
        .map_err(db_err)?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?;
    Ok(rows
        .into_iter()
        .map(|(id, name, json, created_at)| {
            let recipe: Value = serde_json::from_str(&json).unwrap_or(Value::Null);
            let steps = recipe
                .get("steps")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|s| json!({"id": s["id"], "kind": s["kind"], "title": s["title"]}))
                        .collect()
                })
                .unwrap_or_default();
            SavedRecipe {
                id,
                name,
                created_at,
                steps,
                recipe,
            }
        })
        .collect())
}

#[tauri::command]
pub async fn recipes_list(app: tauri::AppHandle) -> Result<Vec<SavedRecipe>, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        saved_list(&conn)
    })
    .await
}

#[tauri::command]
pub async fn recipe_delete(app: tauri::AppHandle, id: i64) -> Result<(), String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM recipes WHERE id = ?1", params![id])
            .map(|_| ())
            .map_err(db_err)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profs() -> Vec<ProfileRef> {
        vec![
            ProfileRef {
                id: 1,
                name: "Dev".into(),
                role: Role::Dev,
            },
            ProfileRef {
                id: 2,
                name: "Orchestrateur".into(),
                role: Role::Orchestrator,
            },
            ProfileRef {
                id: 3,
                name: "Testeur".into(),
                role: Role::Tester,
            },
        ]
    }

    fn sample() -> Value {
        json!({ "name": "Appli Astro", "budgetUsd": 4.0, "steps": [
            {"id":"base","kind":"agent","profile":"Dev","tier":"medium","title":"Base","brief":"fais la base","check":"npm run build","retries":2,"deps":[]},
            {"id":"anim","kind":"agent","brief":"anime","deps":["base"]},
            {"id":"rel","kind":"review","of":"anim","deps":["anim"]},
            {"id":"qa","kind":"test","brief":"parcours","deps":["rel"]},
            {"id":"fus","kind":"merge","of":["anim"],"deps":["qa"]}
        ]})
    }

    fn err(mut v: Value, f: impl FnOnce(&mut Value)) -> String {
        f(&mut v);
        parse_recipe(&v, &profs()).unwrap_err()
    }

    #[test]
    fn recette_valide_et_normalisee() {
        let r = parse_recipe(&sample(), &profs()).unwrap();
        assert_eq!(r.steps[0].tier.as_deref(), Some("standard"));
        assert_eq!(r.steps.len(), 5);
        assert_eq!(r.steps[0].retries, 2);
        assert_eq!(r.steps[1].retries, 1);
        assert_eq!(r.steps[2].of, vec!["anim"]);
        // Une recette normalisée se re-valide à l'identique.
        let again = parse_recipe(&serde_json::to_value(&r).unwrap(), &profs()).unwrap();
        assert_eq!(r, again);
    }

    #[test]
    fn of_est_ajoute_aux_dependances() {
        let v = json!({"name":"x","steps":[
            {"id":"a","brief":"b"},
            {"id":"r","kind":"review","of":"a"}
        ]});
        let r = parse_recipe(&v, &profs()).unwrap();
        assert_eq!(r.steps[1].deps, vec!["a"]);
    }

    #[test]
    fn validation_des_refs_cycles_et_limites() {
        assert!(err(sample(), |v| v["steps"][1]["id"] = json!("base")).contains("double"));
        assert!(err(sample(), |v| v["steps"][1]["deps"] = json!(["zzz"])).contains("inconnue"));
        assert!(err(sample(), |v| v["steps"][0]["deps"] = json!(["anim"])).contains("Cycle"));
        assert!(
            err(sample(), |v| v["steps"][0]["profile"] = json!("Fantôme"))
                .contains("profil inconnu")
        );
        assert!(
            err(sample(), |v| v["steps"][0]["profile"] =
                json!("Orchestrateur"))
            .contains("orchestrateur")
        );
        assert!(err(sample(), |v| v["steps"][1]["brief"] = json!("  ")).contains("brief"));
        assert!(err(sample(), |v| v["steps"][0]["retries"] = json!(4)).contains("retries"));
        assert!(err(sample(), |v| v["steps"][0]["check"] = json!("a\nb")).contains("une ligne"));
        assert!(
            err(sample(), |v| v["steps"][0]["check"] =
                json!("x".repeat(301)))
            .contains("trop long")
        );
        assert!(err(sample(), |v| v["steps"][4]["of"] = json!(["rel"])).contains("kind agent"));
        assert!(err(sample(), |v| v["steps"][4]["of"] = json!([])).contains("`of`"));
        assert!(err(sample(), |v| v["steps"][0]["kind"] = json!("shell")).contains("kind inconnu"));
        assert!(err(sample(), |v| v["steps"][0]["id"] = json!("a b")).contains("espaces"));
        assert!(err(sample(), |v| v["budgetUsd"] = json!(-1)).contains("budgetUsd"));
        assert!(err(sample(), |v| v["steps"] = json!([])).contains("aucune"));
        let many: Vec<Value> = (0..31)
            .map(|i| json!({"id": format!("s{i}"), "brief": "b"}))
            .collect();
        assert!(err(sample(), |v| v["steps"] = json!(many)).contains("trop longue"));
        // `check` seul exige `run` et `of`.
        let c =
            json!({"name":"x","steps":[{"id":"a","brief":"b"},{"id":"c","kind":"check","of":"a"}]});
        assert!(parse_recipe(&c, &profs()).unwrap_err().contains("`run`"));
    }

    #[test]
    fn testeur_fini_sans_verdict_ne_bloque_pas() {
        let mut t = rs(4, "qa", Kind::Test, RUNNING, &[], &[]);
        t.phase = PH_TEST.into();
        t.agent_id = Some(39);
        t.attempts = 1;
        t.retries = 2;
        let steps = vec![t];
        // Agent encore en cours : rien à rattraper.
        assert!(orphan_ends(&steps, &|_| None).is_empty());
        // Agent terminé (exit 0) : l'étape est à conclure.
        let o = orphan_ends(&steps, &|a| (a == 39).then_some(true));
        assert_eq!(o, vec![(39, true)]);
        // Sans verdict, la décision est un échec, pas une attente.
        assert!(matches!(
            end_action(Kind::Test, PH_TEST, o[0].1, false),
            EndAction::ReadVerdict
        ));
        assert!(matches!(test_decision(None, 1, 2), TestDecision::Fail(_)));
        // Phase de correction : l'auteur est l'agent responsable.
        let mut base = rs(1, "base", Kind::Agent, DONE, &[], &[]);
        base.agent_id = Some(10);
        let mut t = rs(4, "qa", Kind::Test, RUNNING, &["base"], &[]);
        t.phase = PH_FIX.into();
        t.agent_id = Some(39);
        let o = orphan_ends(&[base, t], &|a| (a == 10).then_some(false));
        assert_eq!(o, vec![(10, false)]);
    }

    fn rs(id: i64, ext: &str, kind: Kind, status: &str, deps: &[&str], of: &[&str]) -> RStep {
        RStep {
            id,
            ext_id: ext.into(),
            kind,
            title: ext.into(),
            status: status.into(),
            phase: String::new(),
            deps: deps.iter().map(|d| d.to_string()).collect(),
            of: of.iter().map(|d| d.to_string()).collect(),
            check: None,
            retries: 1,
            attempts: 0,
            agent_id: None,
            profile: None,
            tier: None,
            cost_usd: 0.0,
            last_output: String::new(),
            detail: String::new(),
        }
    }

    fn chain() -> Vec<RStep> {
        let mut base = rs(1, "base", Kind::Agent, DONE, &[], &[]);
        base.agent_id = Some(10);
        base.check = Some("npm run build".into());
        base.retries = 2;
        let mut anim = rs(2, "anim", Kind::Agent, DONE, &["base"], &[]);
        anim.agent_id = Some(11);
        vec![
            base,
            anim,
            rs(3, "rel", Kind::Review, TODO, &["anim"], &["anim"]),
            rs(4, "qa", Kind::Test, TODO, &["rel"], &[]),
            rs(5, "fus", Kind::Merge, TODO, &["qa"], &["anim"]),
        ]
    }

    #[test]
    fn etapes_pretes_et_bloquees() {
        let mut s = chain();
        assert_eq!(ready(&s), vec![3]);
        s[1].status = FAILED.into();
        assert!(ready(&s).is_empty());
        assert_eq!(blocked(&s), vec![3, 4, 5]);
        // Les étapes indépendantes restent prêtes.
        s.push(rs(6, "doc", Kind::Agent, TODO, &["base"], &[]));
        assert_eq!(ready(&s), vec![6]);
        assert!(!blocked(&s).contains(&6));
    }

    #[test]
    fn worktree_du_test_et_du_check() {
        let s = chain();
        // Le testeur travaille sur le worktree de la dernière dépendance (relecture -> auteur).
        assert_eq!(work_owner(&s, "qa").as_deref(), Some("anim"));
        assert_eq!(owner_agent(&s, "qa"), Some(11));
        assert_eq!(work_owner(&s, "rel").as_deref(), Some("anim"));
        assert_eq!(work_owner(&s, "fus"), None);
        // Un test après une fusion part de la base.
        let mut t = s.clone();
        t.push(rs(6, "post", Kind::Test, TODO, &["fus"], &[]));
        assert_eq!(work_owner(&t, "post"), None);
        // Check d'un agent : son worktree ; check d'une relecture : celui de l'auteur.
        let p = check_plan(&s, &s[0]).unwrap();
        assert_eq!(
            (p.cmd.as_str(), p.agent_id, p.retries),
            ("npm run build", 10, 2)
        );
        assert!(check_plan(&s, &s[1]).is_none());
        let mut s2 = s.clone();
        s2[1].check = Some("cargo test".into());
        let p = check_plan(&s2, &s2[2]).unwrap();
        assert_eq!((p.cmd.as_str(), p.agent_id), ("cargo test", 11));
        // Étape check seule : commande propre, worktree de `of`.
        let mut c = rs(7, "c", Kind::Check, TODO, &["base"], &["base"]);
        c.check = Some("echo ok".into());
        let mut s3 = s.clone();
        s3.push(c.clone());
        let p = check_plan(&s3, &c).unwrap();
        assert_eq!((p.agent_id, p.retries), (10, 0));
    }

    #[test]
    fn transitions_du_check_et_des_fins() {
        assert_eq!(check_outcome(0, 2, true), CheckOutcome::Pass);
        assert_eq!(check_outcome(0, 2, false), CheckOutcome::Retry);
        assert_eq!(check_outcome(1, 2, false), CheckOutcome::Retry);
        assert_eq!(check_outcome(2, 2, false), CheckOutcome::Fail);
        assert_eq!(check_outcome(0, 0, false), CheckOutcome::Fail);
        assert_eq!(
            end_action(Kind::Agent, PH_AGENT, true, false),
            EndAction::Done
        );
        assert_eq!(
            end_action(Kind::Agent, PH_AGENT, true, true),
            EndAction::RunCheck
        );
        assert_eq!(
            end_action(Kind::Agent, PH_FIX, true, true),
            EndAction::RunCheck
        );
        assert!(matches!(
            end_action(Kind::Agent, PH_AGENT, false, true),
            EndAction::Fail(_)
        ));
        assert_eq!(
            end_action(Kind::Review, PH_REVIEW, true, true),
            EndAction::ReadReview
        );
        assert_eq!(
            end_action(Kind::Review, PH_FIX, true, true),
            EndAction::RunCheck
        );
        assert_eq!(
            end_action(Kind::Review, PH_FIX, true, false),
            EndAction::Done
        );
        assert_eq!(
            end_action(Kind::Test, PH_TEST, true, false),
            EndAction::ReadVerdict
        );
        assert_eq!(
            end_action(Kind::Test, PH_FIX, true, false),
            EndAction::ReplayTest
        );
        assert!(matches!(
            end_action(Kind::Test, PH_TEST, false, false),
            EndAction::Fail(_)
        ));
    }

    fn verdict(pass: bool) -> Verdict {
        Verdict {
            pass,
            summary: "résumé".into(),
            failures: vec!["cargo test : 2 échecs".into()],
        }
    }

    #[test]
    fn transitions_du_verdict_du_testeur() {
        // Réussi : terminé.
        assert!(matches!(
            test_decision(Some(&verdict(true)), 0, 1),
            TestDecision::Done(_)
        ));
        // Pas de verdict : échec avec un message clair.
        match test_decision(None, 0, 1) {
            TestDecision::Fail(m) => assert!(m.contains("submit_verdict")),
            other => panic!("{other:?}"),
        }
        // Échec : renvoyé à l'auteur tant qu'il reste des essais, avec les échecs.
        match test_decision(Some(&verdict(false)), 0, 2) {
            TestDecision::Fix(m) => {
                assert!(m.contains("1 sur 2") && m.contains("cargo test : 2 échecs"));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            test_decision(Some(&verdict(false)), 1, 2),
            TestDecision::Fix(_)
        ));
        // Plus d'essai (ou retries = 0) : échec définitif.
        assert!(matches!(
            test_decision(Some(&verdict(false)), 2, 2),
            TestDecision::Fail(_)
        ));
        assert!(matches!(
            test_decision(Some(&verdict(false)), 0, 0),
            TestDecision::Fail(_)
        ));
    }

    #[test]
    fn verdict_enregistre_et_remplace() {
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        assert_eq!(load_verdict(&c, 7).unwrap(), None);
        save_verdict(&c, 7, &verdict(false)).unwrap();
        assert_eq!(load_verdict(&c, 7).unwrap(), Some(verdict(false)));
        let ok = Verdict {
            pass: true,
            summary: "tout passe".into(),
            failures: vec![],
        };
        save_verdict(&c, 7, &ok).unwrap();
        assert_eq!(load_verdict(&c, 7).unwrap(), Some(ok));
    }

    #[test]
    fn budget_et_fin_de_run() {
        assert!(!budget_hit(10.0, None));
        assert!(!budget_hit(3.99, Some(4.0)));
        assert!(budget_hit(4.0, Some(4.0)));
        let mut s = chain();
        assert_eq!(finished(&s), None);
        s[2].status = RUNNING.into();
        assert_eq!(finished(&s), None);
        for x in &mut s {
            x.status = DONE.into();
        }
        assert_eq!(finished(&s), Some(RUN_DONE));
        s[3].status = FAILED.into();
        s[4].status = BLOCKED.into();
        assert_eq!(finished(&s), Some(RUN_FAILED));
    }

    #[test]
    fn bilan_compact() {
        let mut s = chain();
        s[0].cost_usd = 0.42;
        s[1].status = FAILED.into();
        s[1].attempts = 2;
        s[1].last_output = "compilation\nerror TS2304: introuvable\n".into();
        s[2].status = BLOCKED.into();
        s[3].status = BLOCKED.into();
        s[4].status = BLOCKED.into();
        let t = summary("Appli", RUN_FAILED, &s, 0.42);
        assert!(!t.contains('\n'));
        assert!(t.starts_with("[station] Recette « Appli » en échec"));
        assert!(t.contains("base done (essais 1, $0.42)"), "{t}");
        assert!(
            t.contains("anim failed (essais 3) : error TS2304: introuvable"),
            "{t}"
        );
        assert!(t.contains("rel blocked") && t.contains("Coût total $0.42"));
        assert_eq!(tail("abcdef", 3), "…def");
        assert_eq!(last_line("a\n\nb  \n\n"), "b");
        assert!(check_feedback("npm test", 1, 2, "boom").contains("correction 1 sur 2"));
    }

    #[test]
    fn commande_de_check_sur_dossier_temporaire() {
        let dir = std::env::temp_dir().join(format!("psas-recipe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (ok, out) = run_command(&dir, "echo bonjour", Duration::from_secs(30));
        assert!(ok, "{out}");
        assert!(out.contains("bonjour"));
        let (ok, out) = run_command(&dir, "echo oups 1>&2 && exit 3", Duration::from_secs(30));
        assert!(!ok);
        assert!(out.contains("oups"), "{out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
        crate::projects::init(&c).unwrap();
        crate::agents::init(&c).unwrap();
        crate::station::init(&c).unwrap();
        taskgraph::init(&c).unwrap();
        init(&c).unwrap();
        c.execute(
            "INSERT INTO projects (id, name, path, added_at) VALUES (1, 'p', 'x', 0)",
            [],
        )
        .unwrap();
        c
    }

    #[test]
    fn soumission_stockage_et_isolation_du_graphe() {
        let c = conn();
        profiles::init(&c, "claude").unwrap();
        let sub = submit(&c, 1, Some(7), Some(&sample()), None).unwrap();
        assert_eq!(sub.status, RUN_PROPOSED);
        let steps = load_steps(&c, sub.run_id).unwrap();
        assert_eq!(steps.len(), 5);
        assert_eq!(steps[0].check.as_deref(), Some("npm run build"));
        // Jamais dans le graphe de tâches ordinaire.
        assert!(taskgraph::list(&c, 1).unwrap().is_empty());
        // Une proposition est remplacée ; un run en cours refuse un nouveau run.
        let again = submit(&c, 1, Some(7), Some(&sample()), None).unwrap();
        let n: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM task_items WHERE recipe_run_id IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 5);
        set_run_status(&c, again.run_id, RUN_RUNNING).unwrap();
        assert!(
            submit(&c, 1, Some(7), Some(&sample()), None)
                .unwrap_err()
                .contains("déjà")
        );
        // Enregistrée puis rejouée par son nom.
        set_run_status(&c, again.run_id, RUN_DONE).unwrap();
        let json: String = c
            .query_row(
                "SELECT json FROM recipe_runs WHERE id = ?1",
                [again.run_id],
                |r| r.get(0),
            )
            .unwrap();
        c.execute(
            "INSERT INTO recipes (name, json, created_at) VALUES ('astro', ?1, 0)",
            [json],
        )
        .unwrap();
        assert_eq!(saved_list(&c).unwrap()[0].steps.len(), 5);
        let third = submit(&c, 1, None, None, Some("ASTRO")).unwrap();
        assert_eq!(load_steps(&c, third.run_id).unwrap().len(), 5);
        assert!(submit(&c, 1, None, None, Some("nope")).is_err());
    }

    #[test]
    fn heavy_sans_raison_devient_standard() {
        let v = json!({"name": "R", "steps": [
            {"id": "a", "kind": "agent", "profile": "Dev", "tier": "heavy", "brief": "x"},
            {"id": "b", "kind": "agent", "profile": "Dev", "tier": "heavy", "reason": "archi", "brief": "y"}
        ]});
        let (r, down) = parse_recipe_noted(&v, &profs()).unwrap();
        assert_eq!(down, ["a"]);
        assert_eq!(r.steps[0].tier.as_deref(), Some("standard"));
        assert_eq!(r.steps[1].tier.as_deref(), Some("heavy"));
        // La raison survit à l'enregistrement : la recette rejouée reste heavy.
        let (again, down) =
            parse_recipe_noted(&serde_json::to_value(&r).unwrap(), &profs()).unwrap();
        assert!(down.is_empty());
        assert_eq!(again, r);
    }
}
