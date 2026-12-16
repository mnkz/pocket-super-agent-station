mod adapters;
mod agent_models;
mod agents;
mod alerts;
mod applog;
mod attachments;
mod audit;
mod backstage;
mod bench;
mod bestof;
mod budget;
mod chat;
mod cleanup;
mod clis;
mod compact;
mod conflicts;
mod dedup;
mod demo;
mod diagnostic;
mod diff_comments;
mod disk;
mod git;
mod history;
mod lean;
mod lessons;
mod mcp;
mod mission;
mod night;
mod onboarding;
mod otel;
mod presets;
mod preview;
mod profiles;
mod project_skills;
mod project_types;
mod projects;
mod recipes;
mod recommended;
mod resume;
mod routing;
mod rules;
mod secrets;
mod secretscan;
mod settings;
mod skill_packs;
mod skill_try;
mod skills;
mod skills_lib;
mod spec;
mod station;
mod stations;
mod statusline;
mod stuck;
mod taskgraph;
mod terminal;
mod toast;
mod trust;
mod update;
mod usage;
mod vault;
mod visual_quality;

use std::sync::Mutex;
use tauri::Manager;

/// Exécute un travail bloquant (base, git, disque, process) hors du thread
/// principal : la fenêtre reste réactive pendant l'appel.
pub(crate) async fn blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Dossier de données de l'app (base SQLite).
#[tauri::command]
fn data_dir(app: tauri::AppHandle) -> Result<String, String> {
    app.path()
        .app_data_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn open_data_dir(app: tauri::AppHandle) -> Result<(), String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    open_folder(dir)
}

/// Ouvre un dossier existant (worktree d'agent, dossier d'un projet).
#[tauri::command]
fn open_dir(path: String) -> Result<(), String> {
    let dir = std::path::PathBuf::from(path);
    if !dir.is_dir() {
        return Err(format!("dossier introuvable : {}", dir.display()));
    }
    open_folder(dir)
}

/// Ouvre le dossier des journaux (`<données>/logs`).
#[tauri::command]
fn open_logs_dir(app: tauri::AppHandle) -> Result<(), String> {
    let dir = applog::logs_dir()
        .map_or_else(|| app.path().app_data_dir().map(|d| d.join("logs")), Ok)
        .map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    open_folder(dir)
}

fn open_folder(dir: std::path::PathBuf) -> Result<(), String> {
    let opener = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    // `explorer` renvoie un code de sortie non nul même en cas de succès.
    std::process::Command::new(opener)
        .arg(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Ouvre la base avec WAL et une attente de 5 s sur verrou : deux instances
/// de l'app peuvent partager le fichier.
fn open_db(path: &std::path::Path) -> Result<rusqlite::Connection, String> {
    let conn = rusqlite::Connection::open(path).map_err(|e| e.to_string())?;
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    Ok(conn)
}

/// Relais `psas.exe --statusline <agentId>` : vrai s'il a tout traité (pas de
/// fenêtre à ouvrir).
pub fn relay_main() -> bool {
    statusline::relay_main() || compact::hook_main()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut context = tauri::generate_context!();
    // Debug seulement : `PSAS_INSTANCE=nom` donne à l'app un autre identifiant,
    // donc un autre dossier de données (base, worktrees) : tester sans toucher
    // à la base réelle. Ignoré dans un build release.
    // Un nom invalide arrête l'app : l'ignorer ouvrirait la base réelle.
    if cfg!(debug_assertions)
        && let Ok(name) = std::env::var("PSAS_INSTANCE")
    {
        assert!(
            !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric()),
            "PSAS_INSTANCE={name:?} invalide : lettres et chiffres ASCII seulement (pas de tiret)"
        );
        let id = format!("{}.{name}", context.config().identifier);
        context.config_mut().identifier = id;
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            applog::init(&dir);
            // Adaptateurs de CLI de l'utilisateur, avant tout chargement des réglages.
            adapters::load_dir(&dir.join("adapters"));
            let conn = open_db(&dir.join("psas.db"))?;
            projects::init(&conn)?;
            agents::init(&conn)?;
            station::init(&conn)?;
            chat::init(&conn)?;
            lessons::init(&conn)?;
            bench::init(&conn)?;
            diff_comments::init(&conn)?;
            bestof::init(&conn)?;
            stations::init(&conn)?;
            taskgraph::init(&conn)?;
            recipes::init(&conn)?;
            spec::init(&conn)?;
            history::init(&conn)?;
            night::init(&conn)?;
            settings::init(&conn)?;
            secrets::init(&conn)?;
            vault::init(&conn)?;
            project_types::init(&conn)?;
            project_skills::init(&conn)?;
            demo::init(&conn)?;
            let default_cli = settings::load(&conn)?
                .default_cli_id
                .unwrap_or_else(|| "claude".to_string());
            profiles::init(&conn, &default_cli)?;
            lean::init(&conn)?;
            lean::migrate_defaults(&conn)?;
            usage::store::init(&conn)?;
            // Agents dont l'app s'est arrêtée en cours de session : interrompus.
            resume::mark_interrupted(&conn, std::process::id(), &resume::pid_alive)?;
            let initial = settings::load(&conn)?;
            app.manage(alerts::Alerts::new(dir.join("psas.db")));
            app.manage(budget::BudgetState::new(dir.join("psas.db")));
            app.manage(otel::OtelState::default());
            app.manage(conflicts::ConflictsState::default());
            app.manage(preview::PreviewState::default());
            usage::start(app.handle().clone(), dir.join("psas.db"));
            alerts::start(app.handle().clone());
            app.manage(projects::Db(Mutex::new(conn)));
            app.manage(demo::DemoRuntime::default());
            // Une démo laissée par une session précédente est effacée avant toute reprise.
            demo::purge_leftover(app.handle());
            app.manage(terminal::Terminals::default());
            app.manage(cleanup::CloseReports::default());
            app.manage(clis::CliCache::default());
            app.manage(disk::DiskState::default());
            app.manage(mcp::McpState::default());
            app.manage(bench::BenchState::default());
            app.manage(night::NightState::new(dir.join("psas.db")));
            night::start(app.handle().clone());
            mcp::start(app.handle().clone());
            conflicts::start(app.handle().clone());
            preview::start(app.handle().clone());
            resume::auto_resume_on_start(app.handle());
            recipes::resume_on_start(app.handle());
            // Ménage des agents fusionnés laissés par une session précédente.
            cleanup::run_all_in_background(app.handle());
            // Pièces jointes du chat de plus de 30 jours : supprimées au démarrage.
            let attach_root = dir.join("attachments");
            std::thread::spawn(move || {
                attachments::purge_old(
                    &attach_root,
                    attachments::MAX_AGE,
                    std::time::SystemTime::now(),
                );
            });
            app.manage(update::UpdateRuntime::default());
            update::start(app.handle());
            // Détection des CLI en arrière-plan : l'interface ne l'attend jamais.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                let list = clis::detect_all(&initial.clis);
                if let Ok(mut cache) = handle.state::<clis::CliCache>().0.lock()
                    && cache.is_none()
                {
                    *cache = Some(list);
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app_version,
            update::update_state,
            update::update_check,
            update::update_debug_inject,
            update::update_install,
            data_dir,
            open_data_dir,
            open_dir,
            open_logs_dir,
            diagnostic::diagnostic_report,
            diagnostic::diagnostic_save,
            settings::get_settings,
            settings::update_settings,
            clis::test_cli,
            adapters::adapters_state,
            adapters::reload_adapters,
            adapters::new_adapter,
            projects::list_projects,
            projects::add_project,
            projects::remove_project,
            projects::git_available,
            projects::project_default_parent,
            projects::project_create,
            projects::project_clone,
            stations::preset::presets_list,
            stations::preset::preset_get,
            stations::preset::preset_set,
            stations::station_restore,
            stations::station_archive,
            stations::stations_list,
            stations::station_create,
            stations::station_update,
            stations::station_get,
            stations::station_set_preset,
            station::get_project_settings,
            station::update_project_settings,
            station::get_station_env,
            disk::disk_usage,
            disk::cleanup_plan,
            disk::cleanup_run,
            dedup::dedup_scan,
            dedup::dedup_apply,
            dedup::dedup_undo,
            dedup::dedup_journal,
            lean::profile_context_list,
            lean::profile_context_set,
            profiles::list_profiles,
            profiles::save_profile,
            profiles::delete_profile,
            profiles::reset_builtin_profiles,
            presets::list_presets,
            presets::add_profile_from_preset,
            adapters::model_catalog,
            skills::list_skills,
            skills_lib::skills_lib_config,
            skills_lib::skills_lib_set_config,
            skills_lib::skills_lib_set_token,
            skills_lib::skills_lib_search,
            skills_lib::skills_lib_detail,
            skills_lib::skills_lib_skill_doc,
            skills_lib::skills_lib_install,
            skills_lib::skills_lib_target,
            skills_lib::skills_lib_inspect,
            skills_lib::skills_lib_installed,
            skills_lib::skills_lib_audit,
            skills_lib::skills_lib_activate,
            skills_lib::skills_lib_deactivate,
            skills_lib::skills_lib_remove,
            project_skills::project_skills_list,
            project_skills::project_skills_set,
            project_skills::project_skills_set_column,
            project_skills::project_skill_remove_personal,
            skill_try::skills_lib_try,
            recommended::recommended_pack,
            recommended::recommended_pack_set,
            skill_packs::skill_packs_list,
            skill_packs::skill_pack_install,
            project_types::project_types_list,
            project_types::project_type_get,
            project_types::project_type_preview,
            project_types::project_type_apply,
            project_types::project_type_clear,
            visual_quality::visual_quality_get,
            visual_quality::visual_quality_set,
            audit::audit_all,
            audit::audit_folder,
            routing::routing_info,
            terminal::agent_launch_preview,
            backstage::agent_backstage,
            mcp::mcp_info,
            mcp::mcp_debug_token,
            chat::list_chat,
            chat::chat_thread,
            chat::send_chat,
            chat::new_request,
            chat::close_agents,
            cleanup::close_request,
            cleanup::last_close_report,
            cleanup::dismiss_close_report,
            cleanup::discard_preview,
            cleanup::discard_and_remove,
            chat::clear_chat,
            chat::chat_status,
            chat::answer_ask,
            chat::chat_always_set,
            chat::open_chat_file,
            attachments::attachment_data,
            toast::debug_toast_click,
            demo::demo_status,
            demo::demo_start,
            demo::demo_stop,
            onboarding::onboarding_first_task,
            bench::bench_list_tasks,
            bench::bench_estimate,
            bench::bench_start,
            bench::bench_cancel,
            bench::bench_results,
            bench::bench_delete_run,
            bench::bench_export,
            bench::bench_matrix_plan,
            bench::bench_matrix_apply,
            bestof::bestof_start,
            bestof::bestof_list,
            bestof::bestof_compare,
            bestof::bestof_pick,
            agents::create_agent,
            agents::list_agents,
            history::agent_history,
            agents::remove_agent,
            agents::agent_diff_stats,
            agents::agent_diff,
            secretscan::agent_secret_scan,
            secrets::secrets_list,
            secrets::secrets_set,
            secrets::secrets_delete,
            vault::vault_overview,
            vault::vault_injections,
            vault::vault_denials,
            vault::vault_rules_get,
            vault::vault_rules_set,
            conflicts::conflicts,
            preview::list_previews,
            diff_comments::list_diff_comments,
            diff_comments::add_diff_comment,
            diff_comments::delete_diff_comment,
            diff_comments::send_diff_comments,
            diff_comments::start_review,
            spec::spec_current,
            spec::spec_validate,
            spec::spec_request_changes,
            spec::spec_close,
            taskgraph::taskgraph_import,
            taskgraph::taskgraph_list,
            taskgraph::taskgraph_launch_ready,
            taskgraph::taskgraph_set_auto,
            taskgraph::taskgraph_retry,
            taskgraph::taskgraph_clear,
            taskgraph::taskgraph_add,
            taskgraph::taskgraph_delete,
            taskgraph::taskgraph_set_deps,
            taskgraph::taskgraph_edit,
            taskgraph::taskgraph_skip,
            taskgraph::taskgraph_launch_task,
            recipes::recipe_run_get,
            recipes::recipe_start,
            recipes::recipe_cancel,
            recipes::recipe_retry_step,
            recipes::recipe_save,
            recipes::recipes_list,
            recipes::recipe_delete,
            night::night_info,
            night::night_schedule,
            night::night_cancel,
            night::night_active,
            night::night_reports,
            night::night_report_dismiss,
            night::night_report_export,
            night::night_debug_clock,
            resume::resume_agent_cmd,
            resume::resume_all_cmd,
            clis::detect_clis,
            usage::query::usage_summary,
            usage::query::usage_by_agent,
            usage::query::usage_sessions,
            usage::query::quota_status,
            usage::share::usage_shares,
            usage::share::usage_share_today,
            usage::by_cli::usage_by_cli,
            usage::dashboard::dashboard_summary,
            usage::savings::savings_summary,
            alerts::list_alerts,
            alerts::mark_alerts_read,
            rules::rules_get,
            rules::rules_save,
            rules::rules_sync_preview,
            rules::rules_sync,
            lessons::list_lessons,
            lessons::accept_lesson,
            lessons::reject_lesson,
            usage::pace::usage_pace,
            usage::waste::waste_report,
            otel::live_costs,
            agent_models::agent_models,
            budget::budget_status,
            budget::set_tz_offset,
            mission::mission_overview,
            terminal::spawn_terminal,
            terminal::project_terminals,
            terminal::write_terminal,
            terminal::submit_terminal,
            terminal::trust_accept_terminal,
            terminal::resize_terminal,
            terminal::kill_terminal,
            terminal::attach_terminal,
            terminal::list_sessions,
            terminal::close_terminal
        ])
        .build(context)
        .expect("error while building tauri application")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                applog::info("Arrêt de l'application");
                resume::begin_shutdown();
                update::install_on_exit(app);
                app.state::<terminal::Terminals>().kill_all();
            }
        });
}
