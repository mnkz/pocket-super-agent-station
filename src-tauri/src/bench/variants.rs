//! Variantes comparées et leviers d'économie. Une variante est une liste de
//! leviers ; en ajouter un = une entrée dans `LEVERS` et sa fonction.
//!
//! Drapeaux non interactifs (vérifiés avec `--help`) :
//! - claude : `<prompt> -p --output-format json --permission-mode acceptEdits`
//!   (`--max-turns` absent de l'aide : non utilisé) ;
//! - codex : `exec --json --skip-git-repo-check -s workspace-write <prompt>` ;
//! - grok : `-p <prompt> --output-format json --permission-mode acceptEdits`,
//!   `--max-turns N` disponible ;
//! - agy (Antigravity, `agy --help`) : `-p <prompt> --output-format json
//!   --mode accept-edits`. Le levier de routage ajoute `--model` et, pour une
//!   tâche mécanique, `--effort` (ligne `agy:effort` du niveau `light`).

use super::tasks::{FileSpec, Task};
use crate::profiles::{self, PermissionMode, Profile, Role};
use crate::routing::{Routing, Tier};
use serde::Serialize;

/// Limite de tours du levier `maxTurns` (CLI qui le permettent).
pub const MAX_TURNS: u32 = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunPlan {
    pub cli: String,
    /// Arguments complets, prompt compris.
    pub args: Vec<String>,
    /// Fichiers à poser dans le dépôt avant le lancement.
    pub files: Vec<FileSpec>,
}

pub struct Ctx<'a> {
    pub cli: &'a str,
    pub task: &'a Task,
    pub routing: &'a Routing,
    /// Consigne du levier `ponytail` (texte du skill, frontmatter retiré).
    pub ponytail: Option<&'a str>,
    /// Base absolue des sorties du levier `compact` (sous le dossier de travail du banc).
    pub compact_db: Option<&'a std::path::Path>,
}

/// Ajoute la consigne du dossier de travail réel, en dernier dans l'ajout à
/// l'invite système (le préfixe commun reste en cache).
fn cache_note_last(ctx: &Ctx, plan: &mut RunPlan, cwd: &std::path::Path) {
    if let Some(l) = lean_of(ctx.cli)
        && !l.cache_args.is_empty()
        && !l.cache_note.is_empty()
    {
        let note = crate::lean::cache_note_for(&l.cache_note, cwd);
        append_prompt(plan, l, &note);
    }
}

pub struct Lever {
    pub id: &'static str,
    pub apply: fn(&Ctx, &mut RunPlan),
    /// Levier « consignes » : inclus dans `optimized` et `routed`. Les leviers
    /// de contexte (`lean`, `bare`, …) n'entrent que dans leurs variantes.
    #[cfg_attr(not(test), allow(dead_code))]
    pub core: bool,
}

/// Leviers de la station. Un levier `core` entre dans la variante `routed`
/// et, sauf `routing`, dans `optimized`.
pub const LEVERS: &[Lever] = &[
    Lever {
        id: "concise",
        apply: concise,
        core: true,
    },
    Lever {
        id: "projectMap",
        apply: project_map,
        core: true,
    },
    Lever {
        id: "maxTurns",
        apply: max_turns,
        core: true,
    },
    Lever {
        id: ROUTING,
        apply: routing,
        core: true,
    },
    // L1 : sans MCP, skills ni outils superflus.
    Lever {
        id: LEAN,
        apply: lean,
        core: false,
    },
    // L2 : `--bare` en plus de L1.
    Lever {
        id: BARE,
        apply: bare,
        core: false,
    },
    // L1' : comme L1 mais skills gardées (niveau `lean` de production).
    Lever {
        id: LEAN_SKILLS,
        apply: lean_skills,
        core: false,
    },
    // Routage de production : modèle du niveau donné par le classifieur.
    Lever {
        id: TIER_ROUTING,
        apply: tier_routing,
        core: false,
    },
    // L3 : effort de raisonnement selon le niveau de la tâche.
    Lever {
        id: EFFORT,
        apply: effort,
        core: false,
    },
    // L4 : invite système courte.
    Lever {
        id: SHORT_PROMPT,
        apply: short_prompt,
        core: false,
    },
    // Consigne ponytail ajoutée à l'invite système (`--append-system-prompt-file`).
    Lever {
        id: PONYTAIL,
        apply: ponytail,
        core: false,
    },
    // Compacteur de sorties : hook PostToolUse sur Bash (`psas --hook post-bash`).
    Lever {
        id: COMPACT,
        apply: compact,
        core: false,
    },
    // L5 : sections dynamiques hors de l'invite système (cache partagé).
    Lever {
        id: SHARED_CACHE,
        apply: shared_cache,
        core: false,
    },
];

pub const LEAN: &str = "lean";
pub const LEAN_SKILLS: &str = "leanSkills";
pub const TIER_ROUTING: &str = "tierRouting";
pub const BARE: &str = "bare";
pub const EFFORT: &str = "effort";
pub const SHORT_PROMPT: &str = "shortPrompt";
pub const SHARED_CACHE: &str = "sharedCache";
pub const PONYTAIL: &str = "ponytail";
pub const COMPACT: &str = "compact";

/// Fichiers posés dans le dépôt de test pour le levier `compact`.
const COMPACT_SETTINGS: &str = ".psas-compact-settings.json";

/// Fichier posé dans le dépôt de test pour le levier `ponytail`.
const PONYTAIL_FILE: &str = ".psas-ponytail.md";
#[cfg(test)]
const TEST_DIR: &str = "C:\\w\\run";

/// Levier du routage de modèle : réservé à la variante `routed`.
pub const ROUTING: &str = "routing";

#[derive(Debug, Clone, Serialize)]
pub struct VariantDef {
    pub id: &'static str,
    pub levers: Vec<&'static str>,
    /// Variante « modèle fixe » : niveau (`light`, `standard`, `heavy`) dont le
    /// modèle est forcé par `--model`, d'après la table de routage de la CLI
    /// (défauts de l'adaptateur).
    pub tier: Option<&'static str>,
}

/// Préfixe des variantes « modèle fixe » (`model-light`, …).
pub const FIXED_PREFIX: &str = "model-";

/// Niveau d'une variante « modèle fixe », `None` pour les autres.
pub fn fixed_tier(variant: &str) -> Option<Tier> {
    variant.strip_prefix(FIXED_PREFIX).and_then(Tier::parse)
}

/// Variantes du banc : le catalogue de presets (une seule source).
pub fn variants() -> Vec<VariantDef> {
    static CACHE: std::sync::OnceLock<Vec<VariantDef>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            crate::stations::preset::catalog()
                .iter()
                .map(|p| VariantDef {
                    // Chaîne conservée pour toute la vie du processus (catalogue fixe).
                    id: Box::leak(p.id.clone().into_boxed_str()),
                    levers: p
                        .levers
                        .iter()
                        .map(|l| {
                            LEVERS
                                .iter()
                                .find(|k| k.id == l)
                                .map(|k| k.id)
                                .expect("levier validé à la lecture du preset")
                        })
                        .collect(),
                    tier: p.tier.as_deref().and_then(Tier::parse).map(Tier::as_str),
                })
                .collect()
        })
        .clone()
}

/// Modèle forcé par une variante « modèle fixe » pour cette CLI (la CLI
/// factice suit claude), `None` si la table n'en donne pas.
fn fixed_model(variant: &str, cli: &str, routing: &Routing) -> Option<String> {
    let tier = fixed_tier(variant)?;
    routing.model(if cli == "fake" { "claude" } else { cli }, tier)
}

/// Arguments communs aux deux variantes : mode non interactif, sortie JSON,
/// édition autorisée dans le dépôt de test.
fn base_args(cli: &str, prompt: &str) -> Result<Vec<String>, String> {
    let h = adapter_of(cli)
        .and_then(|a| a.headless.as_ref())
        .ok_or_else(|| format!("CLI non gérée par le banc : {cli}"))?;
    Ok(h.args
        .iter()
        .map(|a| a.replace("{prompt}", prompt))
        .collect())
}

/// Adaptateur d'une CLI du banc ; la CLI factice suit celui de claude.
fn adapter_of(cli: &str) -> Option<&'static crate::adapters::Adapter> {
    crate::adapters::get(if cli == "fake" { "claude" } else { cli })
}

/// Plan d'exécution d'une variante pour une tâche et une CLI.
#[cfg(test)]
pub fn plan(variant: &str, cli: &str, task: &Task, routing: &Routing) -> Result<RunPlan, String> {
    plan_full(
        variant,
        cli,
        task,
        routing,
        None,
        None,
        Some(std::path::Path::new(TEST_DIR)),
    )
}

/// Une variante utilise-t-elle le levier `ponytail` (donc son texte) ?
pub fn needs_ponytail(variant: &str) -> bool {
    variants()
        .iter()
        .any(|d| d.id == variant && d.levers.contains(&PONYTAIL))
}

/// Refuse les leviers incompatibles : `ponytail` ajoute à l'invite système,
/// `shortPrompt` la remplace.
pub fn check_levers(levers: &[&str]) -> Result<(), String> {
    if levers.contains(&PONYTAIL) && levers.contains(&SHORT_PROMPT) {
        return Err(
            "Leviers incompatibles : ponytail (ajoute à l'invite système) et short-prompt (la remplace)"
                .into(),
        );
    }
    Ok(())
}

/// Comme `plan`, avec le texte du levier `ponytail` (requis s'il est actif).
#[cfg(test)]
pub fn plan_with(
    variant: &str,
    cli: &str,
    task: &Task,
    routing: &Routing,
    ponytail: Option<&str>,
) -> Result<RunPlan, String> {
    plan_full(
        variant,
        cli,
        task,
        routing,
        ponytail,
        None,
        Some(std::path::Path::new(TEST_DIR)),
    )
}

/// Comme `plan_with`, avec la base absolue du levier `compact`.
pub fn plan_full(
    variant: &str,
    cli: &str,
    task: &Task,
    routing: &Routing,
    ponytail: Option<&str>,
    compact_db: Option<&std::path::Path>,
    work_dir: Option<&std::path::Path>,
) -> Result<RunPlan, String> {
    let mut p = RunPlan {
        cli: cli.to_string(),
        args: base_args(cli, &task.prompt)?,
        files: Vec::new(),
    };
    let ctx = Ctx {
        cli,
        task,
        routing,
        ponytail,
        compact_db,
    };
    let def = variants()
        .into_iter()
        .find(|d| d.id == variant)
        .ok_or_else(|| format!("Variante inconnue : {variant}"))?;
    check_levers(&def.levers)?;
    if def.levers.contains(&PONYTAIL) && ponytail.is_none() {
        return Err("Texte du levier ponytail absent".into());
    }
    for id in &def.levers {
        if let Some(l) = LEVERS.iter().find(|l| l.id == *id) {
            (l.apply)(&ctx, &mut p);
        }
    }
    if let (true, Some(dir)) = (def.levers.contains(&SHARED_CACHE), work_dir) {
        cache_note_last(&ctx, &mut p, dir);
    }
    if let Some(m) = fixed_model(variant, cli, routing)
        && let Some(flag) = adapter_of(cli).and_then(|a| a.model.flag.clone())
    {
        p.args.extend([flag, m]);
    }
    Ok(p)
}

/// Consignes concises du profil Dev, par le drapeau natif de la CLI.
fn concise(ctx: &Ctx, plan: &mut RunPlan) {
    let Some(text) = profiles::builtin_instructions(Role::Dev) else {
        return;
    };
    let mut profile = Profile {
        id: 0,
        name: "bench".into(),
        role: Role::Dev,
        cli_id: ctx.cli.to_string(),
        model: None,
        permission_mode: PermissionMode::Ask,
        extra_args: vec![],
        instructions: String::new(),
        skills: vec![],
        builtin: false,
    };
    let cli = if ctx.cli == "fake" { "claude" } else { ctx.cli };
    let without = profiles::build_launch(cli, &profile);
    profile.instructions = text.to_string();
    let with = profiles::build_launch(cli, &profile);
    plan.args
        .extend(with.args.into_iter().skip(without.args.len()));
    if let Some(f) = with.file {
        plan.files.push(FileSpec {
            path: f.name,
            content: f.content,
        });
    }
}

/// Carte du projet : arborescence et commande de test, dans `AGENTS.md`.
/// Claude et Antigravity lisent leur propre fichier, qui importe `AGENTS.md`.
fn project_map(ctx: &Ctx, plan: &mut RunPlan) {
    plan.files.push(FileSpec {
        path: "AGENTS.md".into(),
        content: agents_md(ctx.task),
    });
    let own = adapter_of(ctx.cli)
        .and_then(|a| a.headless.as_ref())
        .and_then(|h| h.project_file.as_deref());
    if let Some(name) = own
        && !plan.files.iter().any(|f| f.path == name)
    {
        plan.files.push(FileSpec {
            path: name.into(),
            content: "@AGENTS.md\n".into(),
        });
    }
}

/// Modèle `light` de la table pour une tâche mécanique, sinon `None` (modèle
/// par défaut de la CLI). La CLI factice suit la table de claude.
pub fn light_model(cli: &str, task: &Task, routing: &Routing) -> Option<String> {
    if task.kind != "mechanical" {
        return None;
    }
    let cli = if cli == "fake" { "claude" } else { cli };
    routing.model(cli, Tier::Light)
}

fn lean_of(cli: &str) -> Option<&'static crate::adapters::Lean> {
    adapter_of(cli).map(|a| &a.lean)
}

/// Ancien contexte minimal (skills coupées), gardé tel quel pour comparer aux runs passés.
fn lean(ctx: &Ctx, plan: &mut RunPlan) {
    if let Some(l) = lean_of(ctx.cli) {
        let a = if l.minimal_args.is_empty() {
            &l.args
        } else {
            &l.minimal_args
        };
        plan.args.extend(a.iter().cloned());
    }
}

fn lean_skills(ctx: &Ctx, plan: &mut RunPlan) {
    if let Some(l) = lean_of(ctx.cli) {
        plan.args.extend(l.args.iter().cloned());
    }
}

fn bare(ctx: &Ctx, plan: &mut RunPlan) {
    if let Some(l) = lean_of(ctx.cli) {
        plan.args.extend(l.bare_args.iter().cloned());
    }
}

fn shared_cache(ctx: &Ctx, plan: &mut RunPlan) {
    if let Some(l) = lean_of(ctx.cli) {
        // La consigne du dossier de travail est ajoutée en dernier (`plan_full`).
        plan.args.extend(l.cache_args.iter().cloned());
    }
}

/// Ajoute un texte à l'invite système par fichier. Un seul fichier d'ajout
/// (`PONYTAIL_FILE`) : s'il existe déjà, le texte y est réuni, car la CLI
/// n'accepte pas forcément plusieurs ajouts.
fn append_prompt(plan: &mut RunPlan, l: &crate::adapters::Lean, text: &str) {
    if let Some(f) = plan.files.iter_mut().find(|f| f.path == PONYTAIL_FILE) {
        f.content = format!("{}\n\n{text}", f.content);
        return;
    }
    if l.project_file_args.is_empty() {
        return;
    }
    plan.files.push(FileSpec {
        path: PONYTAIL_FILE.into(),
        content: text.to_string(),
    });
    plan.args.extend(
        l.project_file_args
            .iter()
            .map(|a| a.replace("{file}", PONYTAIL_FILE)),
    );
}

/// Niveau de la tâche d'après le classifieur du routage (comme pour un agent).
pub fn task_tier(task: &Task) -> Tier {
    crate::routing::classify(&task.prompt)
}

fn effort(ctx: &Ctx, plan: &mut RunPlan) {
    if let Some(a) = adapter_of(ctx.cli) {
        plan.args
            .extend(a.effort.args(task_tier(ctx.task).as_str()));
    }
}

/// Invite système courte : le fichier est posé dans le dépôt de test et passé
/// par son nom relatif (la CLI tourne dans ce dossier).
fn short_prompt(ctx: &Ctx, plan: &mut RunPlan) {
    let Some(l) = lean_of(ctx.cli) else { return };
    let Some(f) = &l.prompt_file else { return };
    plan.files.push(FileSpec {
        path: f.name.clone(),
        content: f.content.clone(),
    });
    plan.args
        .extend(l.prompt_args.iter().map(|a| a.replace("{file}", &f.name)));
}

/// Consigne ponytail ajoutée à l'invite système de claude (la CLI factice
/// suit claude) ; les autres CLI n'ont pas ce drapeau, rien n'est ajouté.
fn ponytail(ctx: &Ctx, plan: &mut RunPlan) {
    if !matches!(ctx.cli, "claude" | "fake") {
        return;
    }
    let Some(text) = ctx.ponytail else { return };
    if let Some(f) = plan.files.iter_mut().find(|f| f.path == PONYTAIL_FILE) {
        f.content = format!("{}\n\n{text}", f.content);
        return;
    }
    plan.files.push(FileSpec {
        path: PONYTAIL_FILE.into(),
        content: text.to_string(),
    });
    plan.args
        .extend(["--append-system-prompt-file".into(), PONYTAIL_FILE.into()]);
}

/// Hook `PostToolUse` du compacteur, passé par `--settings` (claude et la CLI
/// factice) ; la base des sorties est un chemin absolu sous le dossier de
/// travail du banc. Sans exécutable lisible ni base, rien n'est ajouté.
fn compact(ctx: &Ctx, plan: &mut RunPlan) {
    if !matches!(ctx.cli, "claude" | "fake") {
        return;
    }
    let (Ok(exe), Some(db)) = (std::env::current_exe(), ctx.compact_db) else {
        return;
    };
    let cmd = crate::compact::hook_command(&exe, db, 0, crate::compact::DEFAULT_THRESHOLD);
    plan.files.push(FileSpec {
        path: COMPACT_SETTINGS.into(),
        content: serde_json::json!({"hooks": crate::compact::hooks_json(&cmd)}).to_string(),
    });
    plan.args
        .extend(["--settings".into(), COMPACT_SETTINGS.into()]);
}

/// Variable d'environnement qu'une variante exige pour cette CLI (`bare` :
/// `ANTHROPIC_API_KEY`, car `--bare` ignore OAuth), `None` sinon.
pub fn required_env(variant: &str, cli: &str) -> Option<&'static str> {
    let uses_bare = variants()
        .iter()
        .any(|d| d.id == variant && d.levers.contains(&BARE));
    if !uses_bare || cli == "fake" {
        return None;
    }
    adapter_of(cli)?.lean.bare_requires_env.as_deref()
}

/// Modèle imposé par une variante (`None` : celui par défaut de la CLI).
pub fn variant_model(variant: &str, cli: &str, task: &Task, routing: &Routing) -> Option<String> {
    if fixed_tier(variant).is_some() {
        return fixed_model(variant, cli, routing);
    }
    let tiered = variants()
        .iter()
        .any(|d| d.id == variant && d.levers.contains(&TIER_ROUTING));
    if tiered {
        return tier_model(cli, task, routing);
    }
    let routed = variants()
        .iter()
        .any(|d| d.id == variant && d.levers.contains(&ROUTING));
    if routed {
        light_model(cli, task, routing)
    } else {
        None
    }
}

/// Modèle du niveau que le classifieur de production donne à la tâche
/// (comme `effective_model` pour un agent). La CLI factice suit claude.
fn tier_model(cli: &str, task: &Task, routing: &Routing) -> Option<String> {
    let cli = if cli == "fake" { "claude" } else { cli };
    routing.model(cli, task_tier(task))
}

fn tier_routing(ctx: &Ctx, plan: &mut RunPlan) {
    if let Some(m) = tier_model(ctx.cli, ctx.task, ctx.routing)
        && let Some(flag) = adapter_of(ctx.cli).and_then(|a| a.model.flag.clone())
    {
        plan.args.extend([flag, m]);
    }
    if let Some(flag) = adapter_of(ctx.cli).and_then(|a| a.model.effort_flag.clone())
        && let Some(e) = ctx.routing.effort(ctx.cli, task_tier(ctx.task))
    {
        plan.args.extend([flag, e]);
    }
}

fn routing(ctx: &Ctx, plan: &mut RunPlan) {
    if let Some(m) = light_model(ctx.cli, ctx.task, ctx.routing)
        && let Some(flag) = adapter_of(ctx.cli).and_then(|a| a.model.flag.clone())
    {
        plan.args.extend([flag, m]);
    }
    if ctx.task.kind == "mechanical"
        && let Some(flag) = adapter_of(ctx.cli).and_then(|a| a.model.effort_flag.clone())
        && let Some(e) = ctx.routing.effort(ctx.cli, Tier::Light)
    {
        plan.args.extend([flag, e]);
    }
}

/// Modèle demandé dans les arguments d'un plan (`--model X` ou `-m X`).
pub fn model_in_args(args: &[String]) -> Option<&str> {
    args.windows(2)
        .find(|w| w[0] == "--model" || w[0] == "-m")
        .map(|w| w[1].as_str())
}

fn max_turns(ctx: &Ctx, plan: &mut RunPlan) {
    if let Some(flag) = adapter_of(ctx.cli)
        .and_then(|a| a.headless.as_ref())
        .and_then(|h| h.max_turns_flag.clone())
    {
        plan.args.extend([flag, MAX_TURNS.to_string()]);
    }
}

/// `AGENTS.md` généré : arborescence courte et commandes de test.
pub fn agents_md(task: &Task) -> String {
    let mut paths: Vec<&str> = task.files.iter().map(|f| f.path.as_str()).collect();
    paths.sort_unstable();
    let mut s = String::from("# Project map\n\n## Files\n");
    for p in paths {
        s.push_str(&format!("- {p}\n"));
    }
    s.push_str("\n## Commands\n");
    match &task.test_command {
        Some(c) => s.push_str(&format!("- Test: `{c}`\n")),
        None => s.push_str("- No test command.\n"),
    }
    s.push_str("\nOpen only the files you need; no need to list the directory.\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    // Liste en dur d'avant les presets : le catalogue doit produire les mêmes variantes et plans.
    fn legacy_variants() -> Vec<VariantDef> {
        let mut v = vec![
            VariantDef {
                id: "baseline",
                levers: vec![],
                tier: None,
            },
            VariantDef {
                id: "optimized",
                levers: LEVERS
                    .iter()
                    .filter(|l| l.core && l.id != ROUTING)
                    .map(|l| l.id)
                    .collect(),
                tier: None,
            },
            VariantDef {
                id: "routed",
                levers: LEVERS.iter().filter(|l| l.core).map(|l| l.id).collect(),
                tier: None,
            },
            VariantDef {
                id: "lean",
                levers: vec![LEAN, SHARED_CACHE],
                tier: None,
            },
            VariantDef {
                id: "bare",
                levers: vec![LEAN, BARE, SHARED_CACHE],
                tier: None,
            },
            VariantDef {
                id: "lean-effort",
                levers: vec![LEAN, EFFORT, SHARED_CACHE],
                tier: None,
            },
            // Défaut de production : lean (skills gardées), sans effort ni routage.
            VariantDef {
                id: "lean-skills",
                levers: vec![LEAN_SKILLS, SHARED_CACHE],
                tier: None,
            },
            // Routage actuel : le modèle suit le niveau du classifieur de production.
            VariantDef {
                id: "lean-effort-routed",
                levers: vec![LEAN, EFFORT, SHARED_CACHE, TIER_ROUTING],
                tier: None,
            },
            VariantDef {
                id: "short-prompt",
                levers: vec![LEAN, SHORT_PROMPT, SHARED_CACHE],
                tier: None,
            },
            // Baseline + consigne ponytail.
            VariantDef {
                id: "ponytail",
                levers: vec![PONYTAIL],
                tier: None,
            },
            // Réglage de production + consigne ponytail.
            VariantDef {
                id: "lean-effort-routed-ponytail",
                levers: vec![LEAN, EFFORT, SHARED_CACHE, TIER_ROUTING, PONYTAIL],
                tier: None,
            },
            // Réglage de production + compacteur de sorties.
            VariantDef {
                id: "lean-effort-routed-compact",
                levers: vec![LEAN, EFFORT, SHARED_CACHE, TIER_ROUTING, COMPACT],
                tier: None,
            },
        ];
        // Mêmes leviers que baseline (aucun) : seul le modèle change.
        for (id, tier) in [
            ("model-light", Tier::Light),
            ("model-standard", Tier::Standard),
            ("model-heavy", Tier::Heavy),
        ] {
            v.push(VariantDef {
                id,
                levers: vec![],
                tier: Some(tier.as_str()),
            });
        }
        v
    }

    #[test]
    fn catalogue_equivaut_a_la_liste_en_dur() {
        let (old, new) = (legacy_variants(), variants());
        assert_eq!(old.len(), new.len());
        let task = task();
        let routing = Routing::default();
        for (o, n) in old.iter().zip(&new) {
            assert_eq!((o.id, &o.levers, o.tier), (n.id, &n.levers, n.tier));
            for cli in ["claude", "codex", "grok", "agy"] {
                let f = |v: &str| {
                    plan_full(
                        v,
                        cli,
                        &task,
                        &routing,
                        Some("p"),
                        None,
                        Some(std::path::Path::new(TEST_DIR)),
                    )
                };
                assert_eq!(f(o.id), f(n.id), "{} {cli}", o.id);
            }
        }
    }

    use crate::bench::tasks::load_all;

    fn task() -> Task {
        load_all().unwrap().remove(0)
    }

    #[test]
    fn baseline_sans_consignes_ni_fichiers() {
        let t = task();
        for cli in ["claude", "codex", "grok"] {
            let p = plan("baseline", cli, &t, &Routing::default()).unwrap();
            assert!(p.files.is_empty(), "{cli}");
            assert!(!p.args.iter().any(|a| a.contains("developer_instructions")
                || a == "--append-system-prompt"
                || a == "--rules"));
            assert!(p.args.contains(&t.prompt));
        }
    }

    #[test]
    fn agy_non_interactif_json_accept_edits() {
        let t = task();
        let b = plan("baseline", "agy", &t, &Routing::default()).unwrap();
        assert_eq!(
            b.args,
            [
                "-p",
                t.prompt.as_str(),
                "--output-format",
                "json",
                "--mode",
                "accept-edits"
            ]
        );
        let o = plan("optimized", "agy", &t, &Routing::default()).unwrap();
        assert!(o.files.iter().any(|f| f.path == "GEMINI.md"));
        let mut mech = task();
        mech.kind = "mechanical".into();
        let mut r = Routing::default();
        r.0.get_mut("agy")
            .unwrap()
            .insert("light".into(), "gemini-4-hydrogen-low".into());
        let x = plan("routed", "agy", &mech, &r).unwrap();
        assert!(
            x.args
                .windows(2)
                .any(|w| w == ["--model", "gemini-4-hydrogen-low"])
        );
        assert!(x.args.windows(2).any(|w| w == ["--effort", "low"]));
        assert!(!x.args.iter().any(|a| a == "-m"));
    }

    #[test]
    fn optimized_ajoute_consignes_carte_et_tours() {
        let t = task();
        let c = plan("optimized", "claude", &t, &Routing::default()).unwrap();
        let i = c
            .args
            .iter()
            .position(|a| a == "--append-system-prompt")
            .unwrap();
        assert!(c.args[i + 1].contains("développeur"));
        assert!(c.files.iter().any(|f| f.path == "AGENTS.md"));
        assert!(
            c.files
                .iter()
                .any(|f| f.path == "CLAUDE.md" && f.content.contains("@AGENTS.md"))
        );

        let x = plan("optimized", "codex", &t, &Routing::default()).unwrap();
        assert!(
            x.args
                .iter()
                .any(|a| a.starts_with("developer_instructions="))
        );
        assert!(!x.args.contains(&"--max-turns".to_string()));
        assert_eq!(x.files.len(), 1);

        let g = plan("optimized", "grok", &t, &Routing::default()).unwrap();
        let i = g.args.iter().position(|a| a == "--max-turns").unwrap();
        assert_eq!(g.args[i + 1], MAX_TURNS.to_string());
        assert!(g.args.iter().any(|a| a == "--rules"));
    }

    #[test]
    fn carte_du_projet_liste_les_fichiers_et_le_test() {
        let t = task();
        let m = agents_md(&t);
        assert!(m.contains("- src/math.js") && m.contains("`node test.js`"));
        assert!(m.lines().count() < 20);
    }

    #[test]
    fn cli_ou_variante_inconnue_refusee() {
        let t = task();
        assert!(plan("baseline", "vim", &t, &Routing::default()).is_err());
        assert!(plan("turbo", "claude", &t, &Routing::default()).is_err());
    }

    #[test]
    fn liste_de_leviers_extensible() {
        let ids: Vec<_> = variants()
            .into_iter()
            .find(|v| v.id == "optimized")
            .unwrap()
            .levers;
        // `optimized` = leviers « consignes » sauf le routage ; `routed` = tous les `core`.
        let core = LEVERS.iter().filter(|l| l.core).count();
        assert_eq!(ids.len(), core - 1);
        assert!(!ids.contains(&ROUTING));
        let routed = variants().into_iter().find(|v| v.id == "routed").unwrap();
        assert_eq!(routed.levers.len(), core);
        assert!(routed.levers.contains(&ROUTING));
    }

    fn by_id(id: &str) -> Task {
        load_all()
            .unwrap()
            .into_iter()
            .find(|t| t.id == id)
            .unwrap()
    }

    #[test]
    fn variantes_modele_fixe_forcent_le_modele_de_chaque_cli() {
        let t = by_id("shop-bug");
        let r = Routing::default();
        let model = |variant: &str, cli: &str, r: &Routing| {
            let p = plan(variant, cli, &t, r).unwrap();
            model_in_args(&p.args).map(str::to_string)
        };
        // claude : haiku, sonnet, opus (table de l'adaptateur), `fake` suit claude.
        for cli in ["claude", "fake"] {
            assert_eq!(model("model-light", cli, &r).as_deref(), Some("haiku"));
            assert_eq!(model("model-standard", cli, &r).as_deref(), Some("sonnet"));
            assert_eq!(model("model-heavy", cli, &r).as_deref(), Some("opus"));
        }
        // Mêmes leviers que baseline : seul `--model X` s'ajoute, à la fin.
        let base = plan("baseline", "claude", &t, &r).unwrap();
        let fixed = plan("model-heavy", "claude", &t, &r).unwrap();
        assert_eq!(fixed.files, base.files);
        assert_eq!(fixed.args[..base.args.len()], base.args[..]);
        assert_eq!(fixed.args[base.args.len()..], ["--model", "opus"]);
        assert!(
            variants()
                .iter()
                .any(|v| v.id == "model-light" && v.levers.is_empty())
        );
        // Drapeau et modèles viennent de l'adaptateur et de la table, pour toute CLI.
        let mut custom = Routing::default();
        for (cli, light) in [
            ("codex", "gpt-6-luna"),
            ("grok", "grok-5-mini"),
            ("agy", "gemini-4-low"),
        ] {
            custom
                .0
                .get_mut(cli)
                .unwrap()
                .insert("light".into(), light.into());
            let flag = adapter_of(cli).unwrap().model.flag.clone().unwrap();
            let p = plan("model-light", cli, &t, &custom).unwrap();
            assert_eq!(
                p.args[p.args.len() - 2..],
                [flag, light.to_string()],
                "{cli}"
            );
            assert_eq!(model("model-light", cli, &custom).as_deref(), Some(light));
        }
        // Table vide pour la CLI : rien n'est imposé (= baseline).
        assert_eq!(model("model-light", "codex", &r), None);
        assert_eq!(
            variant_model("model-heavy", "claude", &t, &r).as_deref(),
            Some("opus")
        );
        assert_eq!(fixed_tier("model-standard"), Some(Tier::Standard));
        assert_eq!(fixed_tier("routed"), None);
    }

    #[test]
    fn levier_routing_modele_light_pour_le_mecanique_seulement() {
        let r = Routing::default();
        let rename = by_id("shop-rename");
        let bug = by_id("shop-bug");
        let model = |variant: &str, cli: &str, t: &Task| {
            let p = plan(variant, cli, t, &r).unwrap();
            model_in_args(&p.args).map(str::to_string)
        };
        assert_eq!(model("routed", "claude", &rename).as_deref(), Some("haiku"));
        assert_eq!(model("routed", "fake", &rename).as_deref(), Some("haiku"));
        // Tâche de raisonnement : modèle par défaut de la CLI, aucun drapeau.
        assert_eq!(model("routed", "claude", &bug), None);
        // Les autres variantes ne routent jamais.
        assert_eq!(model("baseline", "claude", &rename), None);
        assert_eq!(model("optimized", "claude", &rename), None);
        // La variante routed garde les autres leviers de optimized.
        let a = plan("optimized", "claude", &rename, &r).unwrap();
        let b = plan("routed", "claude", &rename, &r).unwrap();
        assert_eq!(b.files, a.files);
        assert_eq!(b.args[..a.args.len()], a.args[..]);
        // Codex sans modèle light dans la table : rien n'est imposé.
        assert_eq!(model("routed", "codex", &rename), None);
        let mut custom = Routing::default();
        custom
            .0
            .get_mut("codex")
            .unwrap()
            .insert("light".into(), "gpt-6-luna".into());
        let p = plan("routed", "codex", &rename, &custom).unwrap();
        assert_eq!(model_in_args(&p.args), Some("gpt-6-luna"));
        assert_eq!(
            variant_model("routed", "claude", &rename, &r).as_deref(),
            Some("haiku")
        );
        assert_eq!(variant_model("optimized", "claude", &rename, &r), None);
    }

    fn args_after_prompt(variant: &str, t: &Task) -> Vec<String> {
        let p = plan(variant, "claude", t, &Routing::default()).unwrap();
        let base = base_args("claude", &t.prompt).unwrap().len();
        p.args[base..].to_vec()
    }

    const LEAN_ARGS: [&str; 4] = [
        "--strict-mcp-config",
        "--disable-slash-commands",
        "--tools",
        "Read,Edit,Write,Bash,Grep,Glob",
    ];
    const CACHE: &str = "--exclude-dynamic-system-prompt-sections";
    const NOTE_FLAG: &str = "--append-system-prompt-file";
    const NOTE: &str =
        "Working directory: C:\\w\\run. Every file path you use must start with this directory.";

    #[test]
    fn variantes_de_contexte_garde_les_anciennes() {
        let ids: Vec<&str> = variants().iter().map(|v| v.id).collect();
        for id in [
            "baseline",
            "optimized",
            "routed",
            "model-light",
            "model-standard",
            "model-heavy",
            "lean",
            "lean-skills",
            "bare",
            "lean-effort",
            "lean-effort-routed",
            "short-prompt",
            "ponytail",
            "lean-effort-routed-ponytail",
            "lean-effort-routed-compact",
        ] {
            assert!(ids.contains(&id), "{id}");
        }
        let get = |id: &str| variants().into_iter().find(|v| v.id == id).unwrap().levers;
        // Les leviers de contexte n'entrent ni dans optimized ni dans routed.
        assert_eq!(get("optimized"), ["concise", "projectMap", "maxTurns"]);
        assert_eq!(
            get("routed"),
            ["concise", "projectMap", "maxTurns", "routing"]
        );
    }

    #[test]
    fn lean_et_bare_ordre_des_drapeaux() {
        let t = task();
        let mut want: Vec<String> = LEAN_ARGS.iter().map(|s| s.to_string()).collect();
        want.push(CACHE.into());
        want.extend([NOTE_FLAG.into(), PONYTAIL_FILE.into()]);
        assert_eq!(args_after_prompt("lean", &t), want);
        let mut bare: Vec<String> = LEAN_ARGS.iter().map(|s| s.to_string()).collect();
        bare.push("--bare".into());
        bare.push(CACHE.into());
        bare.extend([NOTE_FLAG.into(), PONYTAIL_FILE.into()]);
        assert_eq!(args_after_prompt("bare", &t), bare);
        // Le prompt reste en tête (`--tools` est variadique).
        let p = plan("lean", "claude", &t, &Routing::default()).unwrap();
        assert_eq!(p.args[0], t.prompt);
        // Consigne du dossier de travail réel.
        assert_eq!(p.files.len(), 1);
        assert_eq!(p.files[0].path, PONYTAIL_FILE);
        assert_eq!(p.files[0].content, NOTE);
        assert!(p.files[0].content.contains(TEST_DIR));
    }

    #[test]
    fn effort_suit_le_niveau_de_la_tache() {
        let mut t = task();
        t.prompt = "Rename the function foo to bar everywhere".into();
        let light = args_after_prompt("lean-effort", &t);
        assert_eq!(
            light[LEAN_ARGS.len()..],
            ["--effort", "low", CACHE, NOTE_FLAG, PONYTAIL_FILE]
        );
        t.prompt =
            "Investigate why the checkout totals are wrong and fix the pricing bug across modules"
                .into();
        let tier = task_tier(&t);
        let a = args_after_prompt("lean-effort", &t);
        match tier {
            Tier::Heavy => assert_eq!(a[LEAN_ARGS.len()..], [CACHE, NOTE_FLAG, PONYTAIL_FILE]),
            Tier::Standard => assert_eq!(
                a[LEAN_ARGS.len()..],
                ["--effort", "medium", CACHE, NOTE_FLAG, PONYTAIL_FILE]
            ),
            Tier::Light => assert_eq!(
                a[LEAN_ARGS.len()..],
                ["--effort", "low", CACHE, NOTE_FLAG, PONYTAIL_FILE]
            ),
        }
    }

    #[test]
    fn lean_effort_routed_suit_le_classifieur_de_production() {
        let r = Routing::default();
        let mut t = task();
        let model = |t: &Task| {
            let a = args_after_prompt("lean-effort-routed", t);
            a.iter()
                .position(|x| x == "--model")
                .map(|i| a[i + 1].clone())
        };
        // Tâche légère (mot mécanique) : haiku, comme un agent `auto`.
        t.prompt = "Rename the function foo to bar everywhere".into();
        assert_eq!(task_tier(&t), Tier::Light);
        assert_eq!(model(&t).as_deref(), Some("haiku"));
        assert_eq!(
            variant_model("lean-effort-routed", "claude", &t, &r).as_deref(),
            Some("haiku")
        );
        // Question / lookup et rédaction de tests : légers pour le classifieur,
        // quel que soit le `kind` du banc (c'est ce qui restait en Opus au run 4).
        for id in ["shop-lookup", "shop-review", "shop-tests"] {
            let t = by_id(id);
            let tier = task_tier(&t);
            assert_eq!(
                model(&t),
                r.model("claude", tier),
                "{id} ({tier:?}, kind {})",
                t.kind
            );
            assert_eq!(
                variant_model("lean-effort-routed", "claude", &t, &r),
                r.model("claude", tier)
            );
        }
        // Tâche lourde : modèle lourd de la table (pas celui du banc).
        t.prompt = "Redesign the pricing module architecture".into();
        assert_eq!(task_tier(&t), Tier::Heavy);
        assert_eq!(model(&t).as_deref(), Some("opus"));
    }

    #[test]
    fn lean_skills_garde_les_skills_sans_effort_ni_routage() {
        let t = task();
        let mut want: Vec<String> = [
            "--strict-mcp-config",
            "--tools",
            "Read,Edit,Write,Bash,Grep,Glob,Skill",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        want.push(CACHE.into());
        want.extend([NOTE_FLAG.into(), PONYTAIL_FILE.into()]);
        assert_eq!(args_after_prompt("lean-skills", &t), want);
        assert!(!want.contains(&"--disable-slash-commands".to_string()));
        assert_eq!(
            variant_model("lean-skills", "claude", &t, &Routing::default()),
            None
        );
    }

    #[test]
    fn short_prompt_pose_le_fichier_et_le_nomme() {
        let t = task();
        let p = plan("short-prompt", "claude", &t, &Routing::default()).unwrap();
        let f = p
            .files
            .iter()
            .find(|f| f.path == ".psas-system-prompt.md")
            .expect("fichier d'invite");
        // Court : 400 tokens au plus (≈ 4 caractères par token).
        assert!(f.content.len() / 4 <= 400, "{}", f.content.len());
        let i = p
            .args
            .iter()
            .position(|a| a == "--system-prompt-file")
            .unwrap();
        assert_eq!(p.args[i + 1], f.path);
        // Les autres CLI ne reçoivent aucun levier de contexte.
        let c = plan("short-prompt", "codex", &t, &Routing::default()).unwrap();
        assert!(c.files.is_empty());
        assert_eq!(
            c.args,
            plan("baseline", "codex", &t, &Routing::default())
                .unwrap()
                .args
        );
    }

    #[test]
    fn compact_utilise_une_base_absolue_donnee_par_le_banc() {
        let t = task();
        let db = std::env::temp_dir().join("banc").join("compact.db");
        let p = plan_full(
            "lean-effort-routed-compact",
            "claude",
            &t,
            &Routing::default(),
            None,
            Some(&db),
            Some(std::path::Path::new(TEST_DIR)),
        )
        .unwrap();
        let f = p
            .files
            .iter()
            .find(|f| f.path == COMPACT_SETTINGS)
            .expect("réglages du hook");
        assert!(f.content.contains("post-bash"));
        assert!(f.content.contains("banc/compact.db"));
        assert!(p.args.contains(&"--settings".to_string()));
        // Sans base : aucun hook.
        let p = plan(
            "lean-effort-routed-compact",
            "claude",
            &t,
            &Routing::default(),
        )
        .unwrap();
        assert!(p.files.iter().all(|f| f.path != COMPACT_SETTINGS));
    }

    #[test]
    fn ponytail_ajoute_a_l_invite_et_refuse_short_prompt() {
        let t = task();
        let p = plan_with(
            "ponytail",
            "claude",
            &t,
            &Routing::default(),
            Some("REGLES"),
        )
        .unwrap();
        let f = p.files.iter().find(|f| f.path == PONYTAIL_FILE).unwrap();
        assert_eq!(f.content, "REGLES");
        // Avec le cache partagé, un seul fichier d'ajout réunit la consigne et ponytail.
        let c = plan_with(
            "lean-effort-routed-ponytail",
            "claude",
            &t,
            &Routing::default(),
            Some("REGLES"),
        )
        .unwrap();
        assert_eq!(c.files.len(), 1);
        assert_eq!(c.files[0].content, format!("REGLES\n\n{NOTE}"));
        assert_eq!(c.args.iter().filter(|a| *a == NOTE_FLAG).count(), 1);
        let i = p
            .args
            .iter()
            .position(|a| a == "--append-system-prompt-file")
            .unwrap();
        assert_eq!(p.args[i + 1], PONYTAIL_FILE);
        assert!(plan("ponytail", "claude", &t, &Routing::default()).is_err());
        assert!(needs_ponytail("lean-effort-routed-ponytail"));
        assert!(!needs_ponytail("baseline"));
        assert!(check_levers(&[PONYTAIL, SHORT_PROMPT]).is_err());
        assert!(check_levers(&[PONYTAIL, LEAN]).is_ok());
        for v in variants() {
            assert!(check_levers(&v.levers).is_ok(), "{}", v.id);
        }
    }

    #[test]
    fn bare_exige_la_cle_api_hors_cli_factice() {
        assert_eq!(required_env("bare", "claude"), Some("ANTHROPIC_API_KEY"));
        assert_eq!(required_env("bare", "fake"), None);
        assert_eq!(required_env("lean", "claude"), None);
        assert_eq!(required_env("baseline", "claude"), None);
    }
}
