//! Prise en main en 60 s (M9.2, idée 50). L'interface guide trois étapes :
//! CLI détectées (`detect_clis`, statut de connexion par existence de fichier
//! seulement), premier projet (`add_project`), première tâche. Cette dernière
//! étape est la seule qui demande du Rust : créer un agent du profil `dev` et
//! lancer sa CLI avec la tâche comme message initial. Le réglage
//! `onboardingDone` (settings) mémorise que le parcours est fait ou passé.

use crate::agents::{self, Agent};
use crate::profiles::{self, Role};
use crate::projects::Db;
use serde::Serialize;
use tauri::Manager;

/// Longueur maximale de la tâche d'exemple.
const MAX_TASK: usize = 4_000;

/// Tâche nettoyée : non vide, bornée.
pub fn clean_task(task: &str) -> Result<String, String> {
    let t = task.trim();
    if t.is_empty() {
        return Err("La tâche est vide".into());
    }
    if t.chars().count() > MAX_TASK {
        return Err(format!("Tâche trop longue (max {MAX_TASK} caractères)"));
    }
    Ok(t.to_string())
}

/// Nom d'agent tiré de la première ligne de la tâche (court, sans retour à la ligne).
pub fn agent_name(task: &str) -> String {
    let line = task.lines().next().unwrap_or("").trim();
    let short: String = line.chars().take(32).collect();
    if short.is_empty() {
        "first-task".to_string()
    } else {
        short
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FirstTask {
    pub agent: Agent,
    pub session_id: u32,
}

/// Crée un agent `dev` sur la CLI choisie et la lance avec `task`.
#[tauri::command]
pub async fn onboarding_first_task(
    app: tauri::AppHandle,
    project_id: i64,
    cli_id: String,
    task: String,
) -> Result<FirstTask, String> {
    let task = clean_task(&task)?;
    let root = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("worktrees");
    crate::blocking(move || {
        let db = app.state::<Db>();
        let profile = {
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            let all = profiles::list(&conn)?;
            // Le profil dev de la CLI choisie, sinon le premier profil dev.
            all.iter()
                .find(|p| p.role == Role::Dev && p.cli_id == cli_id)
                .or_else(|| all.iter().find(|p| p.role == Role::Dev))
                .cloned()
        };
        let agent = agents::create(
            &db.0,
            &root,
            project_id,
            &agent_name(&task),
            Some(&cli_id),
            profile.as_ref().map(|p| p.id),
        )?;
        match crate::terminal::launch(
            &app,
            project_id,
            Some(cli_id),
            Some(agent.id),
            120,
            32,
            Some(&task),
        ) {
            Ok(session_id) => Ok(FirstTask { agent, session_id }),
            Err(e) => {
                let _ = agents::remove(&db.0, agent.id, true);
                Err(format!("Démarrage de la tâche impossible : {e}"))
            }
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tache_nettoyee_et_bornee() {
        assert_eq!(clean_task("  Ajoute un test \n").unwrap(), "Ajoute un test");
        assert!(clean_task("  \n ").is_err());
        assert!(clean_task(&"x".repeat(MAX_TASK + 1)).is_err());
    }

    #[test]
    fn nom_d_agent_court() {
        assert_eq!(
            agent_name("Ajoute un test\nPuis lance-le"),
            "Ajoute un test"
        );
        assert_eq!(agent_name(&"a".repeat(80)).chars().count(), 32);
        assert_eq!(agent_name(""), "first-task");
    }
}
