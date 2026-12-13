//! Matrice « modèle × classe d'agent » : pour chaque classe de tâche, quel
//! modèle réussit au moindre coût. Calculée à partir des variantes « modèle
//! fixe » (`model-light|standard|heavy`) d'un run ; ne propose rien sans données.
//!
//! Recommandation d'une classe : parmi les modèles qui ont le meilleur taux de
//! réussite (non nul), le moins cher (coût moyen par exécution, à défaut les
//! tokens). Avec peu de répétitions, c'est un indicatif, pas une mesure.

use super::store::BenchResult;
use super::tasks::{CLASSES, Task};
use super::variants::fixed_tier;
use crate::profiles::{Profile, Role};
use crate::routing::{Routing, Tier};
use serde::Serialize;
use std::collections::BTreeMap;

/// En dessous de ce nombre de répétitions, la matrice est un indicatif.
pub const MIN_REPS: u32 = 3;

/// Classe de tâche qui décide du modèle par défaut de chaque rôle intégré.
const ROLE_CLASS: [(Role, &str); 4] = [
    (Role::Orchestrator, "question"),
    (Role::Dev, "dev"),
    (Role::Reviewer, "review"),
    (Role::Tester, "tests"),
];

/// Niveau du routage décidé par une classe (`heavy` n'est mesuré par aucune).
const TIER_CLASS: [(Tier, &str); 2] = [(Tier::Light, "mechanical"), (Tier::Standard, "dev")];

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Column {
    /// Variante (`model-light`, …).
    pub variant: String,
    pub tier: Tier,
    /// Modèle réellement utilisé (sinon celui de la table).
    pub model: String,
    /// Valeur à passer à `--model` (table de routage de la CLI).
    pub alias: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Cell {
    pub n: usize,
    pub successes: usize,
    pub success_rate: f64,
    /// Coût moyen par exécution, `None` si inconnu.
    pub cost_mean: Option<f64>,
    /// Coût par tâche réussie (coût total / réussites).
    pub cost_per_success: Option<f64>,
    pub tokens_mean: f64,
    pub duration_mean_ms: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub class: String,
    /// Variante recommandée (colonne), `None` sans réussite.
    pub recommended: Option<String>,
    pub cells: BTreeMap<String, Cell>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CliMatrix {
    pub cli_id: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    /// Plus grand nombre de répétitions d'une cellule.
    pub reps: u32,
    /// `reps < MIN_REPS` : à lire comme un indicatif.
    pub indicative: bool,
}

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len().max(1) as f64
}

fn cell(rows: &[&BenchResult]) -> Cell {
    let n = rows.len();
    let successes = rows.iter().filter(|r| r.success).count();
    let costs: Vec<f64> = rows.iter().filter_map(|r| r.cost_usd).collect();
    let cost_mean = (!costs.is_empty()).then(|| mean(&costs));
    Cell {
        n,
        successes,
        success_rate: successes as f64 / n.max(1) as f64,
        cost_mean,
        cost_per_success: cost_mean
            .filter(|_| successes > 0)
            .map(|c| c * n as f64 / successes as f64),
        tokens_mean: mean(&rows.iter().map(|r| r.tokens as f64).collect::<Vec<_>>()),
        duration_mean_ms: mean(
            &rows
                .iter()
                .map(|r| r.duration_ms as f64)
                .collect::<Vec<_>>(),
        ),
    }
}

/// Meilleure colonne d'une ligne : meilleur taux de réussite (> 0), puis le
/// moins cher. `order` donne l'ordre des colonnes (égalité : la plus légère).
pub fn recommend(cells: &BTreeMap<String, Cell>, order: &[String]) -> Option<String> {
    let best = cells
        .values()
        .map(|c| c.success_rate)
        .fold(0.0_f64, f64::max);
    if best <= 0.0 {
        return None;
    }
    let price = |c: &Cell| (c.cost_mean.unwrap_or(f64::INFINITY), c.tokens_mean);
    order
        .iter()
        .filter_map(|v| cells.get(v).map(|c| (v, c)))
        .filter(|(_, c)| (c.success_rate - best).abs() < 1e-9)
        .min_by(|(_, a), (_, b)| {
            price(a)
                .partial_cmp(&price(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(v, _)| v.clone())
}

/// Matrices d'un run, une par CLI ayant des résultats « modèle fixe ».
pub fn compute(rows: &[BenchResult], tasks: &[Task], routing: &Routing) -> Vec<CliMatrix> {
    let class_of = |id: &str| tasks.iter().find(|t| t.id == id).map(|t| t.class.as_str());
    let mut clis: Vec<&str> = Vec::new();
    for r in rows.iter().filter(|r| fixed_tier(&r.variant).is_some()) {
        if !clis.contains(&r.cli_id.as_str()) {
            clis.push(&r.cli_id);
        }
    }
    clis.into_iter()
        .map(|cli| {
            let mine: Vec<&BenchResult> = rows
                .iter()
                .filter(|r| r.cli_id == cli && fixed_tier(&r.variant).is_some())
                .collect();
            let table_cli = if cli == "fake" { "claude" } else { cli };
            let mut columns: Vec<Column> = Vec::new();
            for tier in Tier::ALL {
                let variant = format!("model-{}", tier.as_str());
                let of: Vec<&&BenchResult> = mine.iter().filter(|r| r.variant == variant).collect();
                if of.is_empty() {
                    continue;
                }
                let alias = routing.model(table_cli, tier);
                let model = of
                    .iter()
                    .map(|r| r.model.as_str())
                    .find(|m| !m.is_empty())
                    .map(str::to_string)
                    .or_else(|| alias.clone())
                    .unwrap_or_default();
                columns.push(Column {
                    variant,
                    tier,
                    model,
                    alias,
                });
            }
            let order: Vec<String> = columns.iter().map(|c| c.variant.clone()).collect();
            let mut out_rows = Vec::new();
            for class in CLASSES {
                let mut cells = BTreeMap::new();
                for v in &order {
                    let of: Vec<&BenchResult> = mine
                        .iter()
                        .copied()
                        .filter(|r| &r.variant == v && class_of(&r.task_id) == Some(class))
                        .collect();
                    if !of.is_empty() {
                        cells.insert(v.clone(), cell(&of));
                    }
                }
                if cells.is_empty() {
                    continue;
                }
                out_rows.push(Row {
                    class: class.to_string(),
                    recommended: recommend(&cells, &order),
                    cells,
                });
            }
            let reps = mine.iter().map(|r| r.rep).max().unwrap_or(0);
            CliMatrix {
                cli_id: cli.to_string(),
                columns,
                rows: out_rows,
                reps,
                indicative: reps < MIN_REPS,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    /// `profile` (modèle par défaut d'un profil intégré) ou `routing` (niveau).
    pub kind: String,
    /// Rôle (`dev`, …) ou niveau (`light`, …).
    pub target: String,
    pub class: String,
    pub from: Option<String>,
    pub to: String,
    pub profile_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Skipped {
    pub target: String,
    /// `noData` (pas de modèle recommandé) ou `otherCli` (profil sur une autre CLI).
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ApplyPlan {
    pub cli_id: String,
    pub changes: Vec<Change>,
    pub skipped: Vec<Skipped>,
}

/// Modèle recommandé pour une classe (valeur de `--model`).
fn model_for(m: &CliMatrix, class: &str) -> Option<String> {
    let v = m
        .rows
        .iter()
        .find(|r| r.class == class)?
        .recommended
        .as_ref()?;
    let c = m.columns.iter().find(|c| &c.variant == v)?;
    c.alias
        .clone()
        .or_else(|| (!c.model.is_empty()).then(|| c.model.clone()))
}

/// Changements proposés : profils intégrés de la CLI mesurée et niveaux du
/// routage. Ne change que ce qui diffère de l'existant.
pub fn plan_changes(m: &CliMatrix, profiles: &[Profile], routing: &Routing) -> ApplyPlan {
    let table_cli = if m.cli_id == "fake" {
        "claude"
    } else {
        &m.cli_id
    };
    let mut changes = Vec::new();
    let mut skipped = Vec::new();
    for (role, class) in ROLE_CLASS {
        let Some(p) = profiles.iter().find(|p| p.builtin && p.role == role) else {
            continue;
        };
        let target = role.as_str().to_string();
        if p.cli_id != table_cli {
            skipped.push(Skipped {
                target,
                reason: "otherCli".into(),
            });
            continue;
        }
        let Some(to) = model_for(m, class) else {
            skipped.push(Skipped {
                target,
                reason: "noData".into(),
            });
            continue;
        };
        if p.model.as_deref() != Some(to.as_str()) {
            changes.push(Change {
                kind: "profile".into(),
                target,
                class: class.into(),
                from: p.model.clone(),
                to,
                profile_id: Some(p.id),
            });
        }
    }
    for (tier, class) in TIER_CLASS {
        let target = tier.as_str().to_string();
        let Some(to) = model_for(m, class) else {
            skipped.push(Skipped {
                target,
                reason: "noData".into(),
            });
            continue;
        };
        let from = routing.model(table_cli, tier);
        if from.as_deref() != Some(to.as_str()) {
            changes.push(Change {
                kind: "routing".into(),
                target,
                class: class.into(),
                from,
                to,
                profile_id: None,
            });
        }
    }
    ApplyPlan {
        cli_id: m.cli_id.clone(),
        changes,
        skipped,
    }
}

/// Écrit les changements : modèle des profils intégrés puis table de routage.
pub fn apply(conn: &rusqlite::Connection, plan: &ApplyPlan) -> Result<usize, String> {
    let table_cli = if plan.cli_id == "fake" {
        "claude"
    } else {
        &plan.cli_id
    };
    let mut routing = serde_json::Map::new();
    for c in &plan.changes {
        match (c.kind.as_str(), c.profile_id) {
            ("profile", Some(id)) => {
                conn.execute(
                    "UPDATE profiles SET model = ?1 WHERE id = ?2 AND builtin = 1",
                    rusqlite::params![c.to, id],
                )
                .map_err(|e| format!("Base de données : {e}"))?;
            }
            ("routing", _) => {
                routing.insert(c.target.clone(), serde_json::Value::String(c.to.clone()));
            }
            _ => {}
        }
    }
    if !routing.is_empty() {
        let patch = serde_json::json!({ "routing": { table_cli: routing } });
        crate::settings::update(conn, &patch)?;
    }
    Ok(plan.changes.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell_of(rate: f64, cost: Option<f64>, tokens: f64) -> Cell {
        Cell {
            n: 1,
            successes: usize::from(rate > 0.0),
            success_rate: rate,
            cost_mean: cost,
            cost_per_success: None,
            tokens_mean: tokens,
            duration_mean_ms: 1.0,
        }
    }

    fn order() -> Vec<String> {
        ["model-light", "model-standard", "model-heavy"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    fn cells(v: &[(&str, f64, Option<f64>)]) -> BTreeMap<String, Cell> {
        v.iter()
            .map(|(k, r, c)| (k.to_string(), cell_of(*r, *c, 100.0)))
            .collect()
    }

    #[test]
    fn recommandation_le_moins_cher_a_egalite_de_reussite() {
        // Tous réussissent : le moins cher gagne, même s'il n'est pas le plus léger.
        let c = cells(&[
            ("model-light", 1.0, Some(0.30)),
            ("model-standard", 1.0, Some(0.10)),
            ("model-heavy", 1.0, Some(0.50)),
        ]);
        assert_eq!(recommend(&c, &order()).as_deref(), Some("model-standard"));
        // Le moins cher échoue : seul le meilleur taux compte d'abord.
        let c = cells(&[
            ("model-light", 0.0, Some(0.01)),
            ("model-standard", 1.0, Some(0.20)),
            ("model-heavy", 1.0, Some(0.60)),
        ]);
        assert_eq!(recommend(&c, &order()).as_deref(), Some("model-standard"));
        // Réussite partielle moins chère < réussite complète plus chère.
        let c = cells(&[
            ("model-light", 0.5, Some(0.01)),
            ("model-heavy", 1.0, Some(0.60)),
        ]);
        assert_eq!(recommend(&c, &order()).as_deref(), Some("model-heavy"));
        // Aucune réussite : pas de recommandation.
        let c = cells(&[("model-light", 0.0, Some(0.01)), ("model-heavy", 0.0, None)]);
        assert_eq!(recommend(&c, &order()), None);
        // Coût inconnu : les tokens départagent, le coût connu l'emporte.
        let c = cells(&[("model-light", 1.0, None), ("model-heavy", 1.0, Some(0.9))]);
        assert_eq!(recommend(&c, &order()).as_deref(), Some("model-heavy"));
        // Égalité parfaite : le niveau le plus léger.
        let c = cells(&[
            ("model-heavy", 1.0, Some(0.2)),
            ("model-light", 1.0, Some(0.2)),
        ]);
        assert_eq!(recommend(&c, &order()).as_deref(), Some("model-light"));
    }

    fn res(task: &str, variant: &str, cost: f64, ok: bool, rep: u32) -> BenchResult {
        BenchResult {
            id: 0,
            run_id: 1,
            task_id: task.into(),
            cli_id: "fake".into(),
            variant: variant.into(),
            rep,
            input: 0,
            output: 0,
            cache_read: 0,
            cache_write: 0,
            tokens: 1000,
            cost_usd: Some(cost),
            duration_ms: 2000,
            success: ok,
            detail: String::new(),
            source: "fake".into(),
            error: String::new(),
            model: String::new(),
            src_loc: None,
            created_at: 0,
        }
    }

    #[test]
    fn matrice_par_classe_et_modele() {
        let tasks = crate::bench::tasks::load_all().unwrap();
        let rows = vec![
            res("shop-rename", "model-light", 0.01, true, 1),
            res("shop-rename", "model-heavy", 0.30, true, 1),
            res("shop-tests", "model-light", 0.02, false, 1),
            res("shop-tests", "model-standard", 0.10, true, 1),
            res("shop-tests", "model-heavy", 0.40, true, 1),
            // Hors matrice : variante classique.
            res("shop-tests", "baseline", 0.05, true, 1),
        ];
        let m = compute(&rows, &tasks, &Routing::default());
        assert_eq!(m.len(), 1);
        let m = &m[0];
        assert!(m.indicative && m.reps == 1);
        let cols: Vec<_> = m.columns.iter().map(|c| c.variant.as_str()).collect();
        assert_eq!(cols, ["model-light", "model-standard", "model-heavy"]);
        assert_eq!(m.columns[0].alias.as_deref(), Some("haiku"));
        let classes: Vec<_> = m.rows.iter().map(|r| r.class.as_str()).collect();
        assert_eq!(classes, ["mechanical", "tests"]);
        assert_eq!(m.rows[0].recommended.as_deref(), Some("model-light"));
        assert_eq!(m.rows[1].recommended.as_deref(), Some("model-standard"));
        let t = &m.rows[1].cells["model-light"];
        assert_eq!((t.success_rate, t.cost_per_success), (0.0, None));
        let t = &m.rows[1].cells["model-heavy"];
        assert_eq!(t.cost_per_success, Some(0.40));
        // 3 répétitions : plus indicatif.
        let rows3: Vec<BenchResult> = (1..=3)
            .map(|rep| res("shop-rename", "model-light", 0.01, true, rep))
            .collect();
        assert!(!compute(&rows3, &tasks, &Routing::default())[0].indicative);
        // Sans variante modèle fixe : pas de matrice.
        assert!(compute(&rows[5..], &tasks, &Routing::default()).is_empty());
    }

    fn profile(id: i64, role: Role, cli: &str, model: Option<&str>) -> Profile {
        Profile {
            id,
            name: role.as_str().into(),
            role,
            cli_id: cli.into(),
            model: model.map(str::to_string),
            permission_mode: crate::profiles::PermissionMode::Ask,
            extra_args: vec![],
            instructions: String::new(),
            skills: vec![],
            builtin: true,
        }
    }

    #[test]
    fn plan_d_application_aux_profils_et_au_routage() {
        let tasks = crate::bench::tasks::load_all().unwrap();
        let rows = vec![
            res("shop-rename", "model-light", 0.01, true, 1),
            res("shop-rename", "model-heavy", 0.30, true, 1),
            res("shop-bug", "model-standard", 0.10, true, 1),
            res("shop-bug", "model-heavy", 0.40, true, 1),
            res("shop-tests", "model-light", 0.02, false, 1),
            res("shop-tests", "model-standard", 0.10, true, 1),
            res("shop-review", "model-light", 0.02, true, 1),
            res("shop-review", "model-heavy", 0.40, true, 1),
        ];
        let routing = Routing::default();
        let m = compute(&rows, &tasks, &routing).remove(0);
        let profiles = vec![
            profile(1, Role::Orchestrator, "claude", None),
            profile(2, Role::Dev, "claude", Some("opus")),
            profile(3, Role::Reviewer, "claude", Some("haiku")),
            profile(4, Role::Tester, "codex", None),
        ];
        let p = plan_changes(&m, &profiles, &routing);
        let get = |kind: &str, target: &str| {
            p.changes
                .iter()
                .find(|c| c.kind == kind && c.target == target)
        };
        // Dev : sonnet (moins cher à égalité) ; relecteur : déjà haiku, rien à changer.
        let dev = get("profile", "dev").unwrap();
        assert_eq!(
            (dev.from.as_deref(), dev.to.as_str()),
            (Some("opus"), "sonnet")
        );
        assert!(get("profile", "reviewer").is_none());
        // Orchestrateur : classe « question » sans données ; testeur : autre CLI.
        assert!(
            p.skipped
                .iter()
                .any(|s| s.target == "orchestrator" && s.reason == "noData")
        );
        assert!(
            p.skipped
                .iter()
                .any(|s| s.target == "tester" && s.reason == "otherCli")
        );
        // Routage : light = haiku (déjà le cas), standard = sonnet (déjà le cas).
        assert!(get("routing", "light").is_none() && get("routing", "standard").is_none());
        let mut custom = routing.clone();
        custom
            .0
            .get_mut("claude")
            .unwrap()
            .insert("standard".into(), "opus".into());
        let p = plan_changes(&m, &profiles, &custom);
        let std = p
            .changes
            .iter()
            .find(|c| c.kind == "routing" && c.target == "standard")
            .unwrap();
        assert_eq!(
            (std.from.as_deref(), std.to.as_str()),
            (Some("opus"), "sonnet")
        );
    }

    #[test]
    fn application_ecrit_profils_et_routage() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::settings::init(&conn).unwrap();
        crate::profiles::init(&conn, "claude").unwrap();
        let plan = ApplyPlan {
            cli_id: "claude".into(),
            changes: vec![],
            skipped: vec![],
        };
        // Un plan vide ne touche à rien.
        assert_eq!(apply(&conn, &plan).unwrap(), 0);
        let dev = crate::profiles::list(&conn)
            .unwrap()
            .into_iter()
            .find(|p| p.builtin && p.role == Role::Dev)
            .unwrap();
        let plan = ApplyPlan {
            cli_id: "claude".into(),
            changes: vec![
                Change {
                    kind: "profile".into(),
                    target: "dev".into(),
                    class: "dev".into(),
                    from: None,
                    to: "sonnet".into(),
                    profile_id: Some(dev.id),
                },
                Change {
                    kind: "routing".into(),
                    target: "light".into(),
                    class: "mechanical".into(),
                    from: None,
                    to: "sonnet".into(),
                    profile_id: None,
                },
            ],
            skipped: vec![],
        };
        assert_eq!(apply(&conn, &plan).unwrap(), 2);
        let dev = crate::profiles::get(&conn, dev.id).unwrap().unwrap();
        assert_eq!(dev.model.as_deref(), Some("sonnet"));
        let r = crate::settings::load(&conn).unwrap().routing;
        assert_eq!(r.model("claude", Tier::Light).as_deref(), Some("sonnet"));
        assert_eq!(r.model("claude", Tier::Heavy).as_deref(), Some("opus"));
    }
}
