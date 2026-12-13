//! Presets d'agent : des profils prêts à l'emploi (rôle, CLI, modèle, consignes)
//! que l'utilisateur ajoute d'un clic. Rien n'est ajouté d'office ; le profil créé
//! est un profil normal, modifiable ensuite.

use crate::clis::{AuthState, CliInfo};
use crate::profiles::{self, PermissionMode, Profile, ProfileInput, Role};
use crate::projects::Db;
use rusqlite::Connection;
use serde::Serialize;
use tauri::Manager;

/// Preset du catalogue (consignes dont la première ligne sert de description au chef d'orchestre).
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    /// Une ligne, affichée dans la liste.
    pub description: &'static str,
    pub role: Role,
    pub cli_id: &'static str,
    pub model: Option<&'static str>,
    pub permission: PermissionMode,
    pub instructions: String,
}

const X_REDDIT: &str = "Tu cherches l'opinion et les tendances sur X (Twitter) et Reddit, tu ne modifies pas le code.\n\
- Cherche sur X et sur Reddit ; cite le lien de chaque post ou fil, avec sa date.\n\
- Signale le consensus (ce que beaucoup disent) et les avis isolés, sans les mélanger.\n\
- Distingue les faits vérifiables des opinions ; ne copie pas de gros blocs de contenu.\n\
- N'écris aucun fichier, sauf un fichier de notes si le brief le demande.\n\
- Rends un rapport de 20 lignes maximum : synthèse d'abord, puis les sources.";

pub fn catalog() -> Vec<Preset> {
    let second_opinion = format!(
        "Second avis indépendant : relis le changement avec un autre regard, sans modifier le code.\n{}",
        profiles::builtin_instructions(Role::Reviewer).unwrap_or_default()
    );
    vec![
        Preset {
            id: "web-research",
            name: "Recherche web",
            description: "Cherche sur le web et rend un rapport sourcé (Claude, modèle léger).",
            role: Role::Researcher,
            cli_id: "claude",
            model: Some("haiku"),
            permission: PermissionMode::Ask,
            instructions: profiles::researcher_instructions().to_string(),
        },
        Preset {
            id: "x-reddit-research",
            name: "Recherche X et Reddit",
            description: "Avis et tendances sur X et Reddit, liens et dates (Grok).",
            role: Role::Researcher,
            cli_id: "grok",
            model: None,
            permission: PermissionMode::Ask,
            instructions: X_REDDIT.to_string(),
        },
        Preset {
            id: "codex-second-opinion",
            name: "Second avis (Codex)",
            description: "Relecture indépendante par Codex, sans toucher au code.",
            role: Role::Reviewer,
            cli_id: "codex",
            model: None,
            permission: PermissionMode::Ask,
            instructions: second_opinion,
        },
    ]
}

/// Pourquoi un preset ne peut pas être ajouté (code traduit côté interface).
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Unavailable {
    Missing,
    Disabled,
    Disconnected,
}

/// CLI du preset introuvable, désactivée ou sans identifiants ; `None` = prête.
pub fn unavailable(cli_id: &str, clis: &[CliInfo]) -> Option<Unavailable> {
    match clis.iter().find(|c| c.id == cli_id) {
        None => Some(Unavailable::Missing),
        Some(c) if !c.installed => Some(Unavailable::Missing),
        Some(c) if !c.enabled => Some(Unavailable::Disabled),
        Some(c) if c.auth == AuthState::Disconnected => Some(Unavailable::Disconnected),
        Some(_) => None,
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub role: Role,
    pub cli_id: &'static str,
    pub cli_name: String,
    pub model: Option<&'static str>,
    pub unavailable: Option<Unavailable>,
}

pub fn infos(clis: &[CliInfo]) -> Vec<PresetInfo> {
    catalog()
        .into_iter()
        .map(|p| PresetInfo {
            id: p.id,
            name: p.name,
            description: p.description,
            role: p.role,
            cli_id: p.cli_id,
            cli_name: crate::clis::display_name(p.cli_id),
            model: p.model,
            unavailable: unavailable(p.cli_id, clis),
        })
        .collect()
}

/// Crée le profil d'un preset (nom rendu unique : `spawn_agent` choisit par nom).
pub fn create(conn: &Connection, id: &str) -> Result<Profile, String> {
    let preset = catalog()
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| format!("Preset inconnu : {id}"))?;
    let existing = profiles::list(conn)?;
    let taken = |n: &str| existing.iter().any(|p| p.name.eq_ignore_ascii_case(n));
    let mut name = preset.name.to_string();
    let mut k = 2;
    while taken(&name) {
        name = format!("{} {k}", preset.name);
        k += 1;
    }
    profiles::save(
        conn,
        &ProfileInput {
            id: None,
            name,
            role: preset.role,
            cli_id: preset.cli_id.to_string(),
            model: preset.model.map(str::to_string),
            permission_mode: preset.permission,
            extra_args: Vec::new(),
            instructions: preset.instructions,
            skills: Vec::new(),
        },
    )
}

#[tauri::command]
pub async fn list_presets(app: tauri::AppHandle) -> Result<Vec<PresetInfo>, String> {
    let clis = crate::clis::detect_clis(app, false).await?;
    Ok(infos(&clis))
}

#[tauri::command]
pub async fn add_profile_from_preset(app: tauri::AppHandle, id: String) -> Result<Profile, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        create(&conn, &id)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cli(id: &str, installed: bool, enabled: bool, auth: AuthState) -> CliInfo {
        CliInfo {
            id: id.into(),
            name: id.into(),
            installed,
            path: None,
            version: None,
            auth,
            enabled,
            custom_path: None,
            path_error: None,
        }
    }

    #[test]
    fn catalogue_coherent_avec_les_adapters() {
        let c = catalog();
        assert!(c.len() <= 4);
        for p in &c {
            let a = crate::adapters::get(p.cli_id).unwrap_or_else(|| panic!("{}", p.id));
            assert!(p.model.is_none_or(|m| a.accepts_model(m)), "{}", p.id);
            assert!(!p.description.contains('\n') && !p.instructions.is_empty());
        }
        let ids: std::collections::HashSet<_> = c.iter().map(|p| p.id).collect();
        assert_eq!(ids.len(), c.len());
    }

    #[test]
    fn cli_absente_desactivee_ou_deconnectee_grise_le_preset() {
        let ok = cli("claude", true, true, AuthState::Connected);
        assert_eq!(unavailable("claude", std::slice::from_ref(&ok)), None);
        assert_eq!(
            unavailable("grok", &[ok.clone()]),
            Some(Unavailable::Missing)
        );
        let absent = cli("grok", false, true, AuthState::Unknown);
        assert_eq!(unavailable("grok", &[absent]), Some(Unavailable::Missing));
        let off = cli("grok", true, false, AuthState::Connected);
        assert_eq!(unavailable("grok", &[off]), Some(Unavailable::Disabled));
        let out = cli("grok", true, true, AuthState::Disconnected);
        assert_eq!(unavailable("grok", &[out]), Some(Unavailable::Disconnected));
        let infos = infos(&[ok]);
        let by = |id: &str| infos.iter().find(|p| p.id == id).unwrap().unavailable;
        assert_eq!(by("web-research"), None);
        assert_eq!(by("x-reddit-research"), Some(Unavailable::Missing));
    }

    #[test]
    fn creation_depuis_un_preset_donne_un_profil_normal() {
        let c = Connection::open_in_memory().unwrap();
        profiles::init(&c, "claude").unwrap();
        let before = profiles::list(&c).unwrap().len();
        let p = create(&c, "x-reddit-research").unwrap();
        assert_eq!(
            (p.role, p.cli_id.as_str(), p.builtin),
            (Role::Researcher, "grok", false)
        );
        assert!(p.instructions.contains("Reddit") && p.model.is_none());
        let again = create(&c, "x-reddit-research").unwrap();
        assert_eq!(again.name, "Recherche X et Reddit 2");
        assert_eq!(profiles::list(&c).unwrap().len(), before + 2);
        let w = create(&c, "web-research").unwrap();
        assert_eq!(w.model.as_deref(), Some("haiku"));
        assert!(create(&c, "inconnu").is_err());
    }
}
