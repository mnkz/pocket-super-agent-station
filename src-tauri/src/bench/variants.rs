//! Variantes comparées et leviers d'économie. Une variante est une liste de
//! leviers ; en ajouter un = une entrée dans `LEVERS` et sa fonction.
//!
//! Drapeaux non interactifs (vérifiés avec `--help`) :
//! - claude : `<prompt> -p --output-format json --permission-mode acceptEdits`
//!   (`--max-turns` absent de l'aide : non utilisé) ;
//! - codex : `exec --json --skip-git-repo-check -s workspace-write <prompt>` ;
//! - grok : `-p <prompt> --output-format json --permission-mode acceptEdits`,
//!   `--max-turns N` disponible ;
//! - gemini (absent ici, non vérifié) : `-p <prompt> --output-format json
//!   --approval-mode auto_edit`.

use super::tasks::{FileSpec, Task};
use crate::profiles::{self, PermissionMode, Profile, Role};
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
}

pub struct Lever {
    pub id: &'static str,
    pub apply: fn(&Ctx, &mut RunPlan),
}

/// Leviers de la station. Ajouter une ligne ici suffit à l'inclure dans
/// la variante `optimized`.
pub const LEVERS: &[Lever] = &[
    Lever {
        id: "concise",
        apply: concise,
    },
    Lever {
        id: "projectMap",
        apply: project_map,
    },
    Lever {
        id: "maxTurns",
        apply: max_turns,
    },
];

#[derive(Debug, Clone, Serialize)]
pub struct VariantDef {
    pub id: &'static str,
    pub levers: Vec<&'static str>,
}

pub fn variants() -> Vec<VariantDef> {
    vec![
        VariantDef {
            id: "baseline",
            levers: vec![],
        },
        VariantDef {
            id: "optimized",
            levers: LEVERS.iter().map(|l| l.id).collect(),
        },
    ]
}

/// Arguments communs aux deux variantes : mode non interactif, sortie JSON,
/// édition autorisée dans le dépôt de test.
fn base_args(cli: &str, prompt: &str) -> Result<Vec<String>, String> {
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let mut args = match cli {
        "claude" | "fake" => vec![prompt.to_string()],
        "codex" => v(&["exec"]),
        "grok" | "gemini" => v(&["-p"]),
        other => return Err(format!("CLI non gérée par le banc : {other}")),
    };
    match cli {
        "claude" | "fake" => args.extend(v(&[
            "-p",
            "--output-format",
            "json",
            "--permission-mode",
            "acceptEdits",
        ])),
        "codex" => {
            args.extend(v(&[
                "--json",
                "--skip-git-repo-check",
                "-s",
                "workspace-write",
            ]));
            args.push(prompt.to_string());
        }
        "grok" => {
            args.push(prompt.to_string());
            args.extend(v(&[
                "--output-format",
                "json",
                "--permission-mode",
                "acceptEdits",
            ]));
        }
        _ => {
            args.push(prompt.to_string());
            args.extend(v(&[
                "--output-format",
                "json",
                "--approval-mode",
                "auto_edit",
            ]));
        }
    }
    Ok(args)
}

/// Plan d'exécution d'une variante pour une tâche et une CLI.
pub fn plan(variant: &str, cli: &str, task: &Task) -> Result<RunPlan, String> {
    let mut p = RunPlan {
        cli: cli.to_string(),
        args: base_args(cli, &task.prompt)?,
        files: Vec::new(),
    };
    let ctx = Ctx { cli, task };
    let def = variants()
        .into_iter()
        .find(|d| d.id == variant)
        .ok_or_else(|| format!("Variante inconnue : {variant}"))?;
    for id in def.levers {
        if let Some(l) = LEVERS.iter().find(|l| l.id == id) {
            (l.apply)(&ctx, &mut p);
        }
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
/// Claude et Gemini lisent leur propre fichier, qui importe `AGENTS.md`.
fn project_map(ctx: &Ctx, plan: &mut RunPlan) {
    plan.files.push(FileSpec {
        path: "AGENTS.md".into(),
        content: agents_md(ctx.task),
    });
    let own = match ctx.cli {
        "claude" | "fake" => Some("CLAUDE.md"),
        "gemini" => Some("GEMINI.md"),
        _ => None,
    };
    if let Some(name) = own
        && !plan.files.iter().any(|f| f.path == name)
    {
        plan.files.push(FileSpec {
            path: name.into(),
            content: "@AGENTS.md\n".into(),
        });
    }
}

fn max_turns(ctx: &Ctx, plan: &mut RunPlan) {
    if ctx.cli == "grok" {
        plan.args
            .extend(["--max-turns".into(), MAX_TURNS.to_string()]);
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
    use crate::bench::tasks::load_all;

    fn task() -> Task {
        load_all().unwrap().remove(0)
    }

    #[test]
    fn baseline_sans_consignes_ni_fichiers() {
        let t = task();
        for cli in ["claude", "codex", "grok"] {
            let p = plan("baseline", cli, &t).unwrap();
            assert!(p.files.is_empty(), "{cli}");
            assert!(!p.args.iter().any(|a| a.contains("developer_instructions")
                || a == "--append-system-prompt"
                || a == "--rules"));
            assert!(p.args.contains(&t.prompt));
        }
    }

    #[test]
    fn optimized_ajoute_consignes_carte_et_tours() {
        let t = task();
        let c = plan("optimized", "claude", &t).unwrap();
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

        let x = plan("optimized", "codex", &t).unwrap();
        assert!(
            x.args
                .iter()
                .any(|a| a.starts_with("developer_instructions="))
        );
        assert!(!x.args.contains(&"--max-turns".to_string()));
        assert_eq!(x.files.len(), 1);

        let g = plan("optimized", "grok", &t).unwrap();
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
        assert!(plan("baseline", "vim", &t).is_err());
        assert!(plan("turbo", "claude", &t).is_err());
    }

    #[test]
    fn liste_de_leviers_extensible() {
        let ids: Vec<_> = variants()
            .into_iter()
            .find(|v| v.id == "optimized")
            .unwrap()
            .levers;
        assert_eq!(ids.len(), LEVERS.len());
    }
}
