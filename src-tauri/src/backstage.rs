//! « Coulisses » d'un agent : ce qui a réellement été passé à la CLI au
//! lancement (arguments effectifs, réglages, secrets par nom), relu à plat.
//! Le lancement enregistre un `LaunchRecord` (en mémoire, sans valeur de secret) ;
//! sans enregistrement (agent jamais lancé), la vue part de l'aperçu de lancement.
//! Les réglages sont déduits des arguments réellement passés, pas des préférences.

use crate::adapters::Adapter;
use crate::profiles::Profile;
use rusqlite::Connection;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::Manager;

/// Longueur maximale d'un argument affiché (consignes longues tronquées).
const ARG_MAX: usize = 240;

/// Ce que le lancement a décidé en dehors des arguments de la CLI.
#[derive(Debug, Clone, Default)]
pub struct LaunchRecord {
    pub program: Option<String>,
    pub args: Vec<String>,
    /// Noms seulement, jamais les valeurs.
    pub secret_names: Vec<String>,
    pub web_off: bool,
    pub mcp_limited: bool,
    pub compact: bool,
    pub station_mcp: bool,
}

static RECORDS: Mutex<Option<HashMap<i64, LaunchRecord>>> = Mutex::new(None);

pub fn record(agent_id: i64, mut r: LaunchRecord) {
    r.args = r.args.iter().map(|a| clip(a)).collect();
    if let Ok(mut m) = RECORDS.lock() {
        m.get_or_insert_with(HashMap::new).insert(agent_id, r);
    }
}

fn recorded(agent_id: i64) -> Option<LaunchRecord> {
    RECORDS.lock().ok()?.as_ref()?.get(&agent_id).cloned()
}

fn clip(a: &str) -> String {
    if a.chars().count() <= ARG_MAX {
        return a.to_string();
    }
    let cut: String = a.chars().take(ARG_MAX).collect();
    format!("{cut}…")
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Setting {
    /// `context`, `skillsKept`, `effort`, `routing`, `ponytail`, `compact`, `web`, `mcp`, `stationMcp`.
    pub id: &'static str,
    pub active: bool,
    /// Précision : mode du contexte, valeur de l'effort…
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SkillItem {
    pub name: String,
    pub description: String,
    /// `global` ou `project`.
    pub source: String,
    /// Installée depuis la bibliothèque ou un pack.
    pub via_library: bool,
    /// Citée dans les consignes du profil (« à privilégier »).
    pub preferred: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Backstage {
    pub agent_id: i64,
    pub agent_name: String,
    /// Vrai si les arguments viennent d'un vrai lancement (sinon : aperçu).
    pub launched: bool,
    pub profile_name: Option<String>,
    pub cli_id: Option<String>,
    pub cli_name: Option<String>,
    pub cli_version: Option<String>,
    pub program: Option<String>,
    pub model: Option<String>,
    /// `chosen` (profil), `tier` (taille de tâche), `cliDefault` (défaut de la CLI).
    pub model_reason: &'static str,
    pub tier: Option<String>,
    pub effort: Option<String>,
    pub settings: Vec<Setting>,
    /// Les skills sont visibles par la CLI (coupées par le contexte allégé minimal).
    pub skills_visible: bool,
    pub skills: Vec<SkillItem>,
    pub secrets: Vec<String>,
    pub worktree: String,
    pub branch: String,
    pub base_branch: String,
    pub isolation: bool,
    pub ports: Vec<u16>,
    /// Mode de permission réellement appliqué (`ask|auto-edit|full-auto`).
    pub permission_mode: String,
    /// Préréglage d'autonomie du projet.
    pub autonomy: String,
    pub cost_usd: Option<f64>,
    pub quota_percent: Option<f64>,
    pub quota_label: Option<String>,
    pub pack_cost_pct: i32,
    pub pack_ok: u32,
    pub pack_total: u32,
    pub pack_date: &'static str,
    pub args: Vec<String>,
}

/// Faits réunis par la commande avant l'assemblage (testé sans base ni app).
pub struct Facts {
    pub agent: crate::agents::Agent,
    pub profile: Option<Profile>,
    pub record: LaunchRecord,
    pub launched: bool,
    pub cli_version: Option<String>,
    pub skills: Vec<SkillItem>,
    pub station: crate::station::StationSettings,
    pub permission_mode: String,
    pub ports: Vec<u16>,
    pub cost_usd: Option<f64>,
    pub quota: Option<(String, f64)>,
}

/// Suite contiguë `seq` dans `args` (vide : faux).
fn has_seq(args: &[String], seq: &[String]) -> bool {
    !seq.is_empty() && args.windows(seq.len()).any(|w| w == seq)
}

/// Valeur qui suit `flag` dans `args`.
fn value_of(args: &[String], flag: &str) -> Option<String> {
    let i = args.iter().position(|a| a == flag)?;
    args.get(i + 1).cloned()
}

/// Niveau du contexte allégé réellement passé : `bare`, `minimal`, `lean` ou `off`.
fn context_applied(a: &Adapter, args: &[String]) -> &'static str {
    if has_seq(args, &a.lean.bare_args) {
        "bare"
    } else if !a.lean.minimal_args.is_empty() && has_seq(args, &a.lean.minimal_args) {
        "minimal"
    } else if has_seq(args, &a.lean.args) {
        "lean"
    } else {
        "off"
    }
}

pub fn assemble(f: Facts) -> Backstage {
    let adapter = f.agent.cli_id.as_deref().and_then(crate::adapters::get);
    let args = &f.record.args;
    let (model, reason, effort, ctx) = match adapter {
        Some(a) => {
            let model = a.model.flag.as_deref().and_then(|fl| value_of(args, fl));
            let profile_model = f.profile.as_ref().and_then(|p| p.model.as_deref());
            let reason = match (&model, profile_model) {
                (None, _) => "cliDefault",
                (Some(_), m) if crate::routing::is_auto(m) => "tier",
                (Some(_), _) => "chosen",
            };
            let effort = a
                .effort
                .flag
                .as_deref()
                .or(a.model.effort_flag.as_deref())
                .and_then(|fl| value_of(args, fl));
            (model, reason, effort, context_applied(a, args))
        }
        None => (None, "cliDefault", None, "off"),
    };
    let routed = reason == "tier";
    let skills_visible = !matches!(ctx, "minimal" | "bare");
    let settings = vec![
        Setting {
            id: "context",
            active: ctx != "off",
            detail: (ctx != "off").then(|| ctx.to_string()),
        },
        Setting {
            id: "skillsKept",
            active: skills_visible,
            detail: None,
        },
        Setting {
            id: "routing",
            active: routed,
            detail: model.clone().filter(|_| routed),
        },
        Setting {
            id: "effort",
            active: effort.is_some(),
            detail: effort.clone(),
        },
        // Ponytail est un levier du banc d'essai : jamais ajouté à un lancement réel.
        Setting {
            id: "ponytail",
            active: false,
            detail: None,
        },
        Setting {
            id: "compact",
            active: f.record.compact,
            detail: None,
        },
        Setting {
            id: "web",
            active: f.record.web_off,
            detail: None,
        },
        Setting {
            id: "mcp",
            active: f.record.mcp_limited,
            detail: None,
        },
        Setting {
            id: "stationMcp",
            active: f.record.station_mcp,
            detail: None,
        },
    ];
    let pack = crate::recommended::definition();
    let proof = pack.primary();
    Backstage {
        agent_id: f.agent.id,
        agent_name: f.agent.name.clone(),
        launched: f.launched,
        profile_name: f.profile.as_ref().map(|p| p.name.clone()),
        cli_id: f.agent.cli_id.clone(),
        cli_name: adapter.map(|a| a.name.clone()),
        cli_version: f.cli_version,
        program: f.record.program.clone(),
        model,
        model_reason: reason,
        tier: f.agent.tier.clone(),
        effort,
        settings,
        skills_visible,
        skills: f.skills,
        secrets: f.record.secret_names.clone(),
        worktree: f.agent.worktree_path.clone(),
        branch: f.agent.branch.clone(),
        base_branch: f.agent.base_branch.clone(),
        isolation: f.station.isolation,
        ports: f.ports,
        permission_mode: f.permission_mode,
        autonomy: format!("{:?}", f.station.autonomy).to_lowercase(),
        cost_usd: f.cost_usd,
        quota_percent: f.quota.as_ref().map(|q| q.1),
        quota_label: f.quota.map(|q| q.0),
        pack_cost_pct: proof.cost_vs_baseline_pct,
        pack_ok: proof.success_ok,
        pack_total: proof.success_total,
        pack_date: proof.measured_on,
        args: f.record.args,
    }
}

/// Skills visibles par l'agent (lecture seule des dossiers), avec leur origine.
fn skills_for(
    home: Option<&Path>,
    worktree: &Path,
    library: &[String],
    preferred: &[String],
) -> Vec<SkillItem> {
    crate::skills::collect(home, Some(worktree))
        .into_iter()
        .map(|s| SkillItem {
            via_library: library.contains(&s.name),
            preferred: preferred.contains(&s.name),
            name: s.name,
            description: s.description,
            source: s.source,
        })
        .collect()
}

/// Ports de l'agent : variable `PSAS_PORTS` de la station (aucune écriture).
fn ports_of(conn: &Connection, root: &Path, agent: &crate::agents::Agent) -> Vec<u16> {
    crate::station::station_env(conn, root, agent.project_id, Some(agent.id))
        .unwrap_or_default()
        .into_iter()
        .find(|v| v.name == "PSAS_PORTS")
        .map(|v| v.value.split(',').filter_map(|p| p.parse().ok()).collect())
        .unwrap_or_default()
}

fn gather(app: &tauri::AppHandle, agent_id: i64) -> Result<Facts, String> {
    let root = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let (agent, profile, settings, station, record, launched, permission_mode, ports) = {
        let db = app.state::<crate::projects::Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let agent = crate::agents::get(&conn, agent_id)?;
        let settings = crate::settings::load(&conn)?;
        let profile = match agent.profile_id {
            Some(pid) => crate::profiles::get(&conn, pid)?,
            None => None,
        };
        let station = crate::station::load(&conn, agent.project_id)?;
        let ceiling = crate::vault::load(&conn, agent.project_id)?.max_autonomy;
        let permission_mode = profile
            .as_ref()
            .map(|p| {
                let wanted = station
                    .autonomy
                    .effective(p.permission_mode, station.isolation);
                crate::vault::cap_mode(wanted, ceiling)
            })
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
        let (record, launched) = match recorded(agent_id) {
            Some(r) => (r, true),
            None => {
                let launch = crate::terminal::agent_launch(
                    &conn,
                    &root,
                    &agent,
                    agent.cli_id.as_deref(),
                    &settings.routing,
                    false,
                )?;
                let program = agent
                    .cli_id
                    .as_deref()
                    .and_then(|id| crate::clis::cli_path(id, &settings.clis))
                    .map(|p| p.to_string_lossy().into_owned());
                (
                    LaunchRecord {
                        program,
                        args: launch.map(|l| l.args).unwrap_or_default(),
                        ..LaunchRecord::default()
                    },
                    false,
                )
            }
        };
        let ports = ports_of(&conn, &root, &agent);
        (
            agent,
            profile,
            settings,
            station,
            record,
            launched,
            permission_mode,
            ports,
        )
    };
    let cli_version = agent.cli_id.as_deref().and_then(|id| cli_version(app, id));
    let home = crate::skills_lib::home();
    let lib = crate::skills_lib::library_root(&root);
    let projects = crate::skills_lib::project_list(app).unwrap_or_default();
    let library: Vec<String> = crate::skills_lib::installed(&lib, home.as_deref(), &projects)
        .into_iter()
        .map(|s| s.name)
        .collect();
    let preferred = profile
        .as_ref()
        .map(|p| p.skills.clone())
        .unwrap_or_default();
    let skills = skills_for(
        home.as_deref(),
        &PathBuf::from(&agent.worktree_path),
        &library,
        &preferred,
    );
    let (cost_usd, quota) = {
        let db = app.state::<crate::projects::Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let now = crate::usage::ingest::now_ms();
        let cost = crate::budget::status(
            &conn,
            &app.state::<crate::otel::OtelState>(),
            agent.project_id,
            now,
        )
        .ok()
        .and_then(|b| {
            b.agents
                .into_iter()
                .find(|a| a.agent_id == agent_id)
                .map(|a| a.spent_usd)
        });
        let quota = agent.cli_id.as_deref().and_then(|id| {
            crate::usage::pace::compute(&conn, &settings, now)
                .ok()?
                .into_iter()
                .find(|c| c.cli_id == id)?
                .windows
                .into_iter()
                .max_by(|a, b| a.used_percent.total_cmp(&b.used_percent))
                .map(|w| (w.label, w.used_percent))
        });
        (cost, quota)
    };
    Ok(Facts {
        agent,
        profile,
        record,
        launched,
        cli_version,
        skills,
        station,
        permission_mode,
        ports,
        cost_usd,
        quota,
    })
}

/// Version de la CLI, du dernier résultat de détection (la détection se lance au besoin).
fn cli_version(app: &tauri::AppHandle, id: &str) -> Option<String> {
    let cache = app.state::<crate::clis::CliCache>();
    let cached = cache.0.lock().ok()?.clone();
    let list = match cached {
        Some(l) => l,
        None => {
            let db = app.state::<crate::projects::Db>();
            let conn = db.0.lock().ok()?;
            let settings = crate::settings::load(&conn).ok()?;
            drop(conn);
            let l = crate::clis::detect_all(&settings.clis);
            *cache.0.lock().ok()? = Some(l.clone());
            l
        }
    };
    list.into_iter().find(|c| c.id == id)?.version
}

#[tauri::command]
pub async fn agent_backstage(app: tauri::AppHandle, agent_id: i64) -> Result<Backstage, String> {
    crate::blocking(move || Ok(assemble(gather(&app, agent_id)?))).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::{ContextMode, ProfileContext};
    use crate::routing::Tier;

    fn agent() -> crate::agents::Agent {
        crate::agents::Agent {
            id: 3,
            project_id: 1,
            name: "Dev".into(),
            cli_id: Some("claude".into()),
            branch: "psas/dev".into(),
            base_branch: "main".into(),
            worktree_path: "C:/w".into(),
            created_at: 0,
            profile_id: Some(1),
            parent_agent_id: None,
            tier: Some("light".into()),
            review_of: None,
            review_state: None,
            session_state: None,
            resume_native: false,
            start_commit: None,
            session_exit: None,
        }
    }

    fn profile(model: &str) -> Profile {
        Profile {
            id: 1,
            name: "Dev".into(),
            role: crate::profiles::Role::Dev,
            cli_id: "claude".into(),
            model: Some(model.into()),
            permission_mode: crate::profiles::PermissionMode::AutoEdit,
            extra_args: vec![],
            instructions: String::new(),
            skills: vec!["revue".into()],
            builtin: false,
        }
    }

    fn facts(model: &str, ctx: ContextMode, effort: bool) -> Facts {
        let p = profile(model);
        let launch = crate::profiles::build_launch_routed(
            "claude",
            &p,
            Some(Tier::Light),
            &crate::routing::Routing::default(),
        );
        let mut args = launch.args;
        let c = ProfileContext {
            profile_id: 1,
            context: ctx,
            effort_by_tier: effort,
        };
        args.extend(crate::lean::launch_args("claude", &c, Some(Tier::Light), &|_| true, None).0);
        Facts {
            agent: agent(),
            profile: Some(p),
            record: LaunchRecord {
                args,
                secret_names: vec!["GH_TOKEN".into()],
                web_off: true,
                ..LaunchRecord::default()
            },
            launched: true,
            cli_version: Some("1.0".into()),
            skills: vec![],
            station: crate::station::StationSettings::default(),
            permission_mode: "auto-edit".into(),
            ports: vec![41004],
            cost_usd: Some(0.5),
            quota: Some(("5h".into(), 12.0)),
        }
    }

    fn on(b: &Backstage, id: &str) -> bool {
        b.settings.iter().find(|s| s.id == id).unwrap().active
    }

    #[test]
    fn modele_choisi_par_le_profil() {
        let b = assemble(facts("opus", ContextMode::Off, false));
        assert_eq!(b.model.as_deref(), Some("opus"));
        assert_eq!(b.model_reason, "chosen");
        assert!(!on(&b, "context") && !on(&b, "routing") && on(&b, "web"));
        assert_eq!(b.secrets, vec!["GH_TOKEN"]);
    }

    #[test]
    fn modele_adapte_a_la_taille_de_tache() {
        let b = assemble(facts("auto", ContextMode::Off, false));
        assert_eq!(b.model_reason, "tier");
        assert!(b.model.is_some() && on(&b, "routing"));
    }

    #[test]
    fn defaut_de_la_cli_sans_modele() {
        let b = assemble(facts("", ContextMode::Off, false));
        assert_eq!(b.model, None);
        assert_eq!(b.model_reason, "cliDefault");
    }

    #[test]
    fn contexte_allege_deduit_des_arguments() {
        let lean = assemble(facts("opus", ContextMode::Lean, true));
        assert!(on(&lean, "context") && on(&lean, "skillsKept") && on(&lean, "effort"));
        assert!(lean.skills_visible);
        let min = assemble(facts("opus", ContextMode::Minimal, false));
        assert_eq!(
            min.settings[0].detail.as_deref(),
            Some("minimal"),
            "{:?}",
            min.settings
        );
        assert!(!min.skills_visible && !on(&min, "skillsKept"));
    }

    #[test]
    fn arguments_longs_tronques_a_l_enregistrement() {
        record(
            9_999,
            LaunchRecord {
                args: vec!["x".repeat(1000)],
                ..LaunchRecord::default()
            },
        );
        let r = recorded(9_999).unwrap();
        assert_eq!(r.args[0].chars().count(), ARG_MAX + 1);
        assert!(recorded(9_998).is_none());
    }
}
