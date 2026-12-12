//! Contexte minimal et effort par niveau des agents réels (M14). Deux réglages
//! par profil, désactivés par défaut : `context` (`off`, `lean`, `bare`) et
//! `effort_by_tier`. Les drapeaux viennent du bloc `[lean]` / `[effort]` de
//! l'adaptateur (claude seulement pour l'instant) ; rien n'est codé en dur ici.
//!
//! Garanties vérifiées avec `claude --help` : `--strict-mcp-config` ne garde que
//! les serveurs de `--mcp-config` (le MCP psas injecté par l'app reste donc
//! actif) ; `--bare` honore toujours `--settings` (statusLine de session) et
//! `--mcp-config`, mais saute CLAUDE.md (repassé par `--append-system-prompt-file`)
//! et ignore OAuth : sans `ANTHROPIC_API_KEY`, `bare` retombe sur `lean`.

use crate::routing::Tier;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContextMode {
    #[default]
    Off,
    Lean,
    Bare,
}

impl ContextMode {
    fn as_str(self) -> &'static str {
        match self {
            ContextMode::Off => "off",
            ContextMode::Lean => "lean",
            ContextMode::Bare => "bare",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "lean" => ContextMode::Lean,
            "bare" => ContextMode::Bare,
            _ => ContextMode::Off,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileContext {
    pub profile_id: i64,
    pub context: ContextMode,
    pub effort_by_tier: bool,
}

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

pub fn init(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS profile_context (
            profile_id INTEGER PRIMARY KEY,
            context TEXT NOT NULL DEFAULT 'off',
            effort_by_tier INTEGER NOT NULL DEFAULT 0
        )",
        [],
    )
    .map_err(db_err)?;
    Ok(())
}

/// Réglage d'un profil (tout désactivé s'il n'y en a pas).
pub fn get(conn: &Connection, profile_id: i64) -> Result<ProfileContext, String> {
    let row = conn.query_row(
        "SELECT context, effort_by_tier FROM profile_context WHERE profile_id = ?1",
        [profile_id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
    );
    match row {
        Ok((c, e)) => Ok(ProfileContext {
            profile_id,
            context: ContextMode::parse(&c),
            effort_by_tier: e != 0,
        }),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(ProfileContext {
            profile_id,
            ..ProfileContext::default()
        }),
        Err(e) => Err(db_err(e)),
    }
}

pub fn set(conn: &Connection, p: &ProfileContext) -> Result<(), String> {
    conn.execute(
        "INSERT INTO profile_context (profile_id, context, effort_by_tier) VALUES (?1, ?2, ?3)
         ON CONFLICT(profile_id) DO UPDATE SET context = ?2, effort_by_tier = ?3",
        params![
            p.profile_id,
            p.context.as_str(),
            i64::from(p.effort_by_tier)
        ],
    )
    .map_err(db_err)?;
    Ok(())
}

pub fn list(conn: &Connection) -> Result<Vec<ProfileContext>, String> {
    let mut stmt = conn
        .prepare("SELECT profile_id, context, effort_by_tier FROM profile_context")
        .map_err(db_err)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(ProfileContext {
                profile_id: r.get(0)?,
                context: ContextMode::parse(&r.get::<_, String>(1)?),
                effort_by_tier: r.get::<_, i64>(2)? != 0,
            })
        })
        .map_err(db_err)?;
    rows.collect::<Result<_, _>>().map_err(db_err)
}

#[tauri::command]
pub fn profile_context_list(
    db: tauri::State<crate::projects::Db>,
) -> Result<Vec<ProfileContext>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    list(&conn)
}

#[tauri::command]
pub fn profile_context_set(
    db: tauri::State<crate::projects::Db>,
    profile_id: i64,
    context: ContextMode,
    effort_by_tier: bool,
) -> Result<(), String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    set(
        &conn,
        &ProfileContext {
            profile_id,
            context,
            effort_by_tier,
        },
    )
}

/// Fichier de contexte du projet à repasser en mode bare : `CLAUDE.md`, ou
/// `AGENTS.md` quand `CLAUDE.md` ne fait qu'importer (`@AGENTS.md`).
pub fn project_context_file(dir: &Path) -> Option<PathBuf> {
    let claude = dir.join("CLAUDE.md");
    let agents = dir.join("AGENTS.md");
    match std::fs::read_to_string(&claude) {
        Ok(text) => {
            let only_import = text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .all(|l| l.starts_with('@'));
            if only_import && agents.is_file() {
                Some(agents)
            } else {
                Some(claude)
            }
        }
        Err(_) => agents.is_file().then_some(agents),
    }
}

/// Drapeaux ajoutés au lancement d'un agent. `has_env` dit si la variable
/// exigée par `bare` est définie ; `project_file` est le contexte du projet.
/// Retourne les arguments et le mode réellement appliqué (`bare` → `lean` sans clé).
pub fn launch_args(
    cli_id: &str,
    ctx: &ProfileContext,
    tier: Option<Tier>,
    has_env: &dyn Fn(&str) -> bool,
    project_file: Option<&Path>,
) -> (Vec<String>, ContextMode) {
    let mut args: Vec<String> = Vec::new();
    let Some(a) = crate::adapters::get(cli_id) else {
        return (args, ContextMode::Off);
    };
    let mut applied = ContextMode::Off;
    if ctx.context != ContextMode::Off && !a.lean.args.is_empty() {
        applied = ContextMode::Lean;
        args.extend(a.lean.args.iter().cloned());
        let bare_ok = a.lean.bare_requires_env.as_deref().is_none_or(has_env);
        if ctx.context == ContextMode::Bare && !a.lean.bare_args.is_empty() && bare_ok {
            applied = ContextMode::Bare;
            args.extend(a.lean.bare_args.iter().cloned());
            if let Some(f) = project_file {
                let path = f.to_string_lossy();
                args.extend(
                    a.lean
                        .project_file_args
                        .iter()
                        .map(|x| x.replace("{file}", &path)),
                );
            }
        }
        args.extend(a.lean.cache_args.iter().cloned());
    }
    if ctx.effort_by_tier {
        let tier = tier.unwrap_or(Tier::Standard);
        args.extend(a.effort.args(tier.as_str()));
    }
    (args, applied)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(context: ContextMode, effort: bool) -> ProfileContext {
        ProfileContext {
            profile_id: 1,
            context,
            effort_by_tier: effort,
        }
    }

    fn mem() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        c
    }

    #[test]
    fn par_defaut_tout_est_desactive() {
        let c = mem();
        let p = get(&c, 7).unwrap();
        assert_eq!((p.context, p.effort_by_tier), (ContextMode::Off, false));
        let (args, mode) = launch_args("claude", &p, Some(Tier::Light), &|_| true, None);
        assert!(args.is_empty());
        assert_eq!(mode, ContextMode::Off);
    }

    #[test]
    fn reglage_enregistre_puis_relu() {
        let c = mem();
        set(&c, &ctx(ContextMode::Bare, true)).unwrap();
        set(
            &c,
            &ProfileContext {
                profile_id: 2,
                ..ctx(ContextMode::Lean, false)
            },
        )
        .unwrap();
        assert_eq!(get(&c, 1).unwrap(), ctx(ContextMode::Bare, true));
        set(&c, &ctx(ContextMode::Off, false)).unwrap();
        assert_eq!(get(&c, 1).unwrap(), ctx(ContextMode::Off, false));
        assert_eq!(list(&c).unwrap().len(), 2);
    }

    #[test]
    fn lean_garde_strict_mcp_et_ajoute_le_cache() {
        let (args, mode) = launch_args(
            "claude",
            &ctx(ContextMode::Lean, false),
            None,
            &|_| false,
            None,
        );
        assert_eq!(mode, ContextMode::Lean);
        assert_eq!(
            args,
            [
                "--strict-mcp-config",
                "--disable-slash-commands",
                "--tools",
                "Read,Edit,Write,Bash,Grep,Glob",
                "--exclude-dynamic-system-prompt-sections"
            ]
        );
    }

    #[test]
    fn bare_repasse_le_contexte_du_projet_chemin_avec_espaces() {
        let f = Path::new("C:\\Mes projets\\app wt\\CLAUDE.md");
        let (args, mode) = launch_args(
            "claude",
            &ctx(ContextMode::Bare, false),
            None,
            &|v| v == "ANTHROPIC_API_KEY",
            Some(f),
        );
        assert_eq!(mode, ContextMode::Bare);
        let i = args.iter().position(|a| a == "--bare").unwrap();
        assert_eq!(args[i + 1], "--append-system-prompt-file");
        assert_eq!(args[i + 2], f.to_string_lossy());
        // Le MCP de l'app (`--mcp-config`, ajouté ailleurs) reste compatible.
        assert!(args.contains(&"--strict-mcp-config".to_string()));
    }

    #[test]
    fn bare_sans_cle_retombe_sur_lean() {
        let (args, mode) = launch_args(
            "claude",
            &ctx(ContextMode::Bare, false),
            None,
            &|_| false,
            None,
        );
        assert_eq!(mode, ContextMode::Lean);
        assert!(!args.contains(&"--bare".to_string()));
        assert!(args.contains(&"--strict-mcp-config".to_string()));
    }

    #[test]
    fn effort_par_niveau() {
        let eff = |t| launch_args("claude", &ctx(ContextMode::Off, true), t, &|_| true, None).0;
        assert_eq!(eff(Some(Tier::Light)), ["--effort", "low"]);
        assert_eq!(eff(Some(Tier::Standard)), ["--effort", "medium"]);
        assert_eq!(eff(None), ["--effort", "medium"]);
        assert!(eff(Some(Tier::Heavy)).is_empty());
    }

    #[test]
    fn cli_sans_levier_declare_rien_ajoute() {
        for cli in ["codex", "grok", "inconnue"] {
            let (args, mode) = launch_args(
                cli,
                &ctx(ContextMode::Bare, true),
                Some(Tier::Light),
                &|_| true,
                None,
            );
            assert!(args.is_empty(), "{cli}");
            assert_eq!(mode, ContextMode::Off);
        }
    }

    #[test]
    fn fichier_de_contexte_du_projet() {
        let d = std::env::temp_dir().join(format!("psas-lean-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(project_context_file(&d), None);
        std::fs::write(d.join("AGENTS.md"), "# map").unwrap();
        assert_eq!(project_context_file(&d), Some(d.join("AGENTS.md")));
        std::fs::write(d.join("CLAUDE.md"), "@AGENTS.md\n").unwrap();
        assert_eq!(project_context_file(&d), Some(d.join("AGENTS.md")));
        std::fs::write(d.join("CLAUDE.md"), "# règles\n@AGENTS.md\n").unwrap();
        assert_eq!(project_context_file(&d), Some(d.join("CLAUDE.md")));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
