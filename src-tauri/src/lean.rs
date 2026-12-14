//! Contexte minimal et effort par niveau des agents réels (M14). Deux réglages
//! par profil : `context` (`off`, `lean`, `minimal`, `bare`) et `effort_by_tier`.
//! Les profils claude intégrés démarrent en `lean` + effort (`migrate_defaults`) ;
//! les autres, en `off`. `lean` garde les skills, `minimal` les coupe.
//! Les drapeaux viennent du bloc `[lean]` / `[effort]` de l'adaptateur (claude seulement pour l'instant) ; rien n'est codé en dur ici.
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
    /// MCP de la station et outils de code seulement ; skills gardées.
    Lean,
    /// Comme `lean`, skills et commandes coupées en plus.
    Minimal,
    Bare,
}

impl ContextMode {
    fn as_str(self) -> &'static str {
        match self {
            ContextMode::Off => "off",
            ContextMode::Lean => "lean",
            ContextMode::Minimal => "minimal",
            ContextMode::Bare => "bare",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "lean" => ContextMode::Lean,
            "minimal" => ContextMode::Minimal,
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

const DEFAULTS_KEY: &str = "migration.leanDefaults";

/// Migration douce unique des défauts validés au banc. D'abord, l'ancien niveau
/// `lean` (qui coupait aussi les skills) devient `minimal` : le choix de
/// l'utilisateur est conservé. Ensuite, un profil intégré claude dont les
/// réglages sont encore les valeurs d'avant (contexte `off`, effort désactivé,
/// ou aucune ligne) passe à `lean` + effort par niveau. Tout autre réglage et
/// les profils personnalisés restent intacts. Idempotente (drapeau en base).
pub fn migrate_defaults(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
        [],
    )
    .map_err(db_err)?;
    let done: bool = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![DEFAULTS_KEY],
            |_| Ok(true),
        )
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(false),
            e => Err(e),
        })
        .map_err(db_err)?;
    if done {
        return Ok(());
    }
    conn.execute(
        "UPDATE profile_context SET context = 'minimal' WHERE context = 'lean'",
        [],
    )
    .map_err(db_err)?;
    let ids: Vec<i64> = {
        let mut stmt = conn
            .prepare("SELECT id FROM profiles WHERE builtin = 1 AND cli_id = 'claude'")
            .map_err(db_err)?;
        stmt.query_map([], |r| r.get(0))
            .map_err(db_err)?
            .collect::<Result<_, _>>()
            .map_err(db_err)?
    };
    for id in ids {
        let cur = get(conn, id)?;
        if cur.context == ContextMode::Off && !cur.effort_by_tier {
            set(
                conn,
                &ProfileContext {
                    profile_id: id,
                    context: ContextMode::Lean,
                    effort_by_tier: true,
                },
            )?;
        }
    }
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, 'true')",
        params![DEFAULTS_KEY],
    )
    .map(|_| ())
    .map_err(db_err)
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
#[cfg(test)]
pub fn launch_args(
    cli_id: &str,
    ctx: &ProfileContext,
    tier: Option<Tier>,
    has_env: &dyn Fn(&str) -> bool,
    project_file: Option<&Path>,
) -> (Vec<String>, ContextMode) {
    launch_args_in(cli_id, ctx, tier, has_env, project_file, None)
}

/// Chemin du dossier de travail pour la consigne : canonique si possible, sans
/// préfixe `\\?\`, antislashs sous Windows.
pub fn clean_dir(dir: &Path) -> String {
    let p = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let s = p.to_string_lossy().into_owned();
    let s = if let Some(r) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{r}")
    } else {
        s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
    };
    if cfg!(windows) {
        s.replace('/', "\\")
    } else {
        s
    }
}

/// Consigne de cache avec le vrai dossier de travail (`{cwd}`).
pub fn cache_note_for(note: &str, cwd: &Path) -> String {
    note.replace("{cwd}", &clean_dir(cwd))
}

/// Comme `launch_args`, avec le dossier de travail de l'agent : la consigne de
/// cache (qui l'indique) n'est ajoutée que s'il est connu.
pub fn launch_args_in(
    cli_id: &str,
    ctx: &ProfileContext,
    tier: Option<Tier>,
    has_env: &dyn Fn(&str) -> bool,
    project_file: Option<&Path>,
    cwd: Option<&Path>,
) -> (Vec<String>, ContextMode) {
    let mut args: Vec<String> = Vec::new();
    let Some(a) = crate::adapters::get(cli_id) else {
        return (args, ContextMode::Off);
    };
    let mut applied = ContextMode::Off;
    if ctx.context != ContextMode::Off && !a.lean.args.is_empty() {
        let minimal: &Vec<String> = if a.lean.minimal_args.is_empty() {
            &a.lean.args
        } else {
            &a.lean.minimal_args
        };
        if ctx.context == ContextMode::Lean {
            applied = ContextMode::Lean;
            args.extend(a.lean.args.iter().cloned());
        } else {
            // `minimal` et `bare` (qui retombe sur `minimal` sans clé) coupent les skills.
            applied = ContextMode::Minimal;
            args.extend(minimal.iter().cloned());
        }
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
        if !a.lean.cache_args.is_empty() {
            args.extend(a.lean.cache_args.iter().cloned());
            if let (false, Some(cwd)) = (a.lean.cache_note.is_empty(), cwd) {
                let note = cache_note_for(&a.lean.cache_note, cwd);
                args.extend(
                    a.lean
                        .cache_note_args
                        .iter()
                        .map(|x| x.replace("{text}", &note)),
                );
            }
        }
    }
    if ctx.effort_by_tier {
        let tier = tier.unwrap_or(Tier::Standard);
        args.extend(a.effort.args(tier.as_str()));
    }
    (args, applied)
}

/// Réunit en un seul ajout à l'invite système la consigne de cache, les
/// consignes du profil et le contexte du projet (`--bare`) : la CLI n'accepte
/// pas forcément plusieurs ajouts ni le mélange texte/fichier. Sans consigne de
/// cache dans les arguments, ne change rien.
pub fn fold_append_prompts(cli_id: &str, cwd: &Path, args: &mut Vec<String>) {
    let Some(a) = crate::adapters::get(cli_id) else {
        return;
    };
    let Some(inline) = a.lean.cache_note_args.first() else {
        return;
    };
    let note = &cache_note_for(&a.lean.cache_note, cwd);
    if a.lean.cache_note.is_empty() || !args.windows(2).any(|w| w[0] == *inline && w[1] == *note) {
        return;
    }
    let file_flag = a.lean.project_file_args.first();
    let mut texts: Vec<String> = Vec::new();
    let mut first: Option<usize> = None;
    let mut out: Vec<String> = Vec::with_capacity(args.len());
    let mut it = std::mem::take(args).into_iter();
    while let Some(x) = it.next() {
        let is_inline = x == *inline;
        let is_file = file_flag.is_some_and(|f| x == *f);
        if !(is_inline || is_file) {
            out.push(x);
            continue;
        }
        let Some(v) = it.next() else {
            out.push(x);
            break;
        };
        if is_file {
            match std::fs::read_to_string(&v) {
                Ok(t) => texts.push(t.trim().to_string()),
                Err(_) => {
                    out.extend([x, v]);
                    continue;
                }
            }
        } else {
            texts.push(v);
        }
        if first.is_none() {
            first = Some(out.len());
            out.extend([x, String::new()]);
        }
    }
    if let Some(i) = first {
        // Consignes du profil d'abord, consigne de cache en dernier.
        texts.sort_by_key(|t| t == note);
        out[i + 1] = texts.join("\n\n");
    }
    *args = out;
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str =
        "Working directory: C:\\w\\run. Every file path you use must start with this directory.";

    fn wd() -> &'static Path {
        Path::new("C:\\w\\run")
    }

    #[test]
    fn consigne_de_cache_avec_le_chemin_reel() {
        let n = &crate::adapters::get("claude").unwrap().lean.cache_note;
        assert!(n.contains("{cwd}"));
        assert_eq!(cache_note_for(n, wd()), NOTE);
        assert_eq!(clean_dir(Path::new(r"\\?\C:\a/b")), r"C:\a\b");
        // Consigne en dernier, chemin réel présent.
        let ctx = ProfileContext {
            profile_id: 1,
            context: ContextMode::Lean,
            effort_by_tier: false,
        };
        let mut args = launch_args_in("claude", &ctx, None, &|_| true, None, Some(wd())).0;
        args.extend(["--append-system-prompt".into(), "Profil.".into()]);
        fold_append_prompts("claude", wd(), &mut args);
        let v = args.last().unwrap();
        assert!(v.contains("C:\\w\\run") && v.ends_with(NOTE), "{v}");
    }

    #[test]
    fn fusion_des_ajouts_a_l_invite() {
        let mut args: Vec<String> = ["--x", "--append-system-prompt", "Profil."]
            .iter()
            .map(|s| s.to_string())
            .collect();
        args.extend(["--append-system-prompt".into(), NOTE.into()]);
        fold_append_prompts("claude", wd(), &mut args);
        assert_eq!(
            args,
            [
                "--x",
                "--append-system-prompt",
                &format!("Profil.\n\n{NOTE}")
            ]
        );
        let mut seul: Vec<String> = vec!["--append-system-prompt".into(), "Profil.".into()];
        fold_append_prompts("claude", wd(), &mut seul);
        assert_eq!(seul, ["--append-system-prompt", "Profil."]);
    }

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
    fn lean_garde_les_skills_et_les_outils_mcp() {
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
                "--tools",
                "Read,Edit,Write,Bash,Grep,Glob,Skill",
                "--exclude-dynamic-system-prompt-sections",
            ]
        );
        // Skills gardées ; `--tools` ne vise que les outils intégrés : aucun
        // filtre n'écarte les outils mcp__psas__* de l'orchestrateur.
        assert!(!args.contains(&"--disable-slash-commands".to_string()));
        assert!(
            !args
                .iter()
                .any(|a| a.to_lowercase().contains("allowedtools")
                    || a.to_lowercase().contains("disallowedtools")
                    || a.contains("mcp__"))
        );
        assert!(args.contains(&"--strict-mcp-config".to_string()));
    }

    #[test]
    fn minimal_coupe_aussi_les_skills() {
        let (args, mode) = launch_args(
            "claude",
            &ctx(ContextMode::Minimal, false),
            None,
            &|_| false,
            None,
        );
        assert_eq!(mode, ContextMode::Minimal);
        assert_eq!(
            args,
            [
                "--strict-mcp-config",
                "--disable-slash-commands",
                "--tools",
                "Read,Edit,Write,Bash,Grep,Glob",
                "--exclude-dynamic-system-prompt-sections",
            ]
        );
    }

    fn migration_db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::profiles::init(&c, "claude").unwrap();
        init(&c).unwrap();
        c
    }

    fn builtin_ids(c: &Connection) -> Vec<i64> {
        let mut s = c
            .prepare("SELECT id FROM profiles WHERE builtin = 1 AND cli_id = 'claude'")
            .unwrap();
        s.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn migration_active_lean_et_effort_sur_les_profils_integres() {
        let c = migration_db();
        let ids = builtin_ids(&c);
        assert_eq!(ids.len(), 5);
        // Un profil personnalisé (non intégré) ne change pas.
        c.execute(
            "INSERT INTO profiles (name, role, cli_id, permission_mode, builtin)
             VALUES ('Perso', 'dev', 'claude', 'ask', 0)",
            [],
        )
        .unwrap();
        let custom = c.last_insert_rowid();
        // Un choix explicite de l'utilisateur est préservé ; l'ancien `lean` devient `minimal`.
        set(&c, &ctx_for(ids[0], ContextMode::Bare, false)).unwrap();
        set(&c, &ctx_for(ids[1], ContextMode::Lean, false)).unwrap();
        set(&c, &ctx_for(ids[2], ContextMode::Off, true)).unwrap();
        migrate_defaults(&c).unwrap();
        assert_eq!(
            get(&c, ids[0]).unwrap(),
            ctx_for(ids[0], ContextMode::Bare, false)
        );
        assert_eq!(
            get(&c, ids[1]).unwrap(),
            ctx_for(ids[1], ContextMode::Minimal, false)
        );
        assert_eq!(
            get(&c, ids[2]).unwrap(),
            ctx_for(ids[2], ContextMode::Off, true)
        );
        assert_eq!(
            get(&c, ids[3]).unwrap(),
            ctx_for(ids[3], ContextMode::Lean, true)
        );
        assert_eq!(
            get(&c, custom).unwrap(),
            ctx_for(custom, ContextMode::Off, false)
        );
        // Idempotente : un réglage remis à `off` ensuite n'est pas réécrasé.
        set(&c, &ctx_for(ids[3], ContextMode::Off, false)).unwrap();
        migrate_defaults(&c).unwrap();
        assert_eq!(
            get(&c, ids[3]).unwrap(),
            ctx_for(ids[3], ContextMode::Off, false)
        );
    }

    fn ctx_for(id: i64, context: ContextMode, effort: bool) -> ProfileContext {
        ProfileContext {
            profile_id: id,
            context,
            effort_by_tier: effort,
        }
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
    fn bare_sans_cle_retombe_sur_minimal() {
        let (args, mode) = launch_args(
            "claude",
            &ctx(ContextMode::Bare, false),
            None,
            &|_| false,
            None,
        );
        assert_eq!(mode, ContextMode::Minimal);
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
