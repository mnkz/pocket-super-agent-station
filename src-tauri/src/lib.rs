mod agents;
mod clis;
mod git;
mod projects;
mod terminal;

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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let conn = rusqlite::Connection::open(dir.join("psas.db"))?;
            projects::init(&conn)?;
            agents::init(&conn)?;
            app.manage(projects::Db(Mutex::new(conn)));
            app.manage(terminal::Terminals::default());
            app.manage(clis::CliCache::default());
            // Détection des CLI en arrière-plan : l'interface ne l'attend jamais.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                let list = clis::detect_all();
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
            projects::list_projects,
            projects::add_project,
            projects::remove_project,
            agents::create_agent,
            agents::list_agents,
            agents::remove_agent,
            agents::agent_diff_stats,
            agents::agent_diff,
            clis::detect_clis,
            terminal::spawn_terminal,
            terminal::write_terminal,
            terminal::resize_terminal,
            terminal::kill_terminal,
            terminal::attach_terminal,
            terminal::list_sessions,
            terminal::close_terminal
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                app.state::<terminal::Terminals>().kill_all();
            }
        });
}
