//! Presets : réglages nommés (leviers, CLI, modèle) choisis pour une demande.
//! Le catalogue intégré (`src-tauri/presets/*.toml`) est aussi la source des
//! variantes du banc (`bench::variants`). Un preset choisi s'applique au
//! lancement de l'orchestrateur et de ses agents, par-dessus les réglages du
//! projet ; sans choix, rien ne change.

use crate::bench::variants::{BARE, EFFORT, LEAN, LEAN_SKILLS, LEVERS, check_levers};
use crate::lean::{ContextMode, ProfileContext};
use crate::routing::Tier;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use tauri::Manager;

/// Preset par défaut : le meilleur mesuré au banc.
#[cfg(test)]
pub const DEFAULT_ID: &str = "lean-effort-routed";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct RoutingCfg {
    pub tier_routing: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct CacheCfg {
    pub node: Option<String>,
    pub python: Option<String>,
    pub models: Option<String>,
    pub xdg: Option<String>,
    pub tmp: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Preset {
    pub id: String,
    /// Libellé du menu : clé i18n si elle commence par `preset.`.
    pub name: String,
    pub description: String,
    pub default: bool,
    pub hidden: bool,
    pub measured: Option<String>,
    /// Une seule CLI par preset.
    pub cli: Option<String>,
    /// `auto` = routage.
    pub model: Option<String>,
    /// Niveau dont le modèle est forcé (variantes « modèle fixe » du banc).
    pub tier: Option<String>,
    pub levers: Vec<String>,
    pub skills: Vec<String>,
    pub autonomy: Option<String>,
    pub recipe: Option<String>,
    pub routing: Option<RoutingCfg>,
    pub cache: Option<CacheCfg>,
}

/// Lit et valide un preset : leviers, niveau et combinaisons connus.
pub fn parse(src: &str) -> Result<Preset, String> {
    let p: Preset = toml::from_str(src).map_err(|e| format!("Preset invalide : {e}"))?;
    if p.id.is_empty() {
        return Err("Preset sans id".into());
    }
    for l in &p.levers {
        if !LEVERS.iter().any(|k| k.id == l) {
            return Err(format!("Preset {} : levier inconnu « {l} »", p.id));
        }
    }
    let levers: Vec<&str> = p.levers.iter().map(String::as_str).collect();
    check_levers(&levers).map_err(|e| format!("Preset {} : {e}", p.id))?;
    if let Some(t) = &p.tier
        && Tier::parse(t).is_none()
    {
        return Err(format!("Preset {} : niveau inconnu « {t} »", p.id));
    }
    Ok(p)
}

macro_rules! embedded {
    ($($f:literal),* $(,)?) => {
        &[$(include_str!(concat!("../../presets/", $f, ".toml"))),*]
    };
}

/// Fichiers intégrés, dans l'ordre d'affichage du banc.
const EMBEDDED: &[&str] = embedded!(
    "baseline",
    "optimized",
    "routed",
    "lean",
    "bare",
    "lean-effort",
    "lean-skills",
    "lean-effort-routed",
    "short-prompt",
    "ponytail",
    "lean-effort-routed-ponytail",
    "lean-effort-routed-compact",
    "model-light",
    "model-standard",
    "model-heavy",
);

/// Catalogue intégré (tous les presets, cachés compris).
pub fn catalog() -> &'static [Preset] {
    static CAT: OnceLock<Vec<Preset>> = OnceLock::new();
    CAT.get_or_init(|| {
        EMBEDDED
            .iter()
            .map(|s| parse(s).unwrap_or_else(|e| panic!("preset intégré : {e}")))
            .collect()
    })
}

pub fn get(id: &str) -> Option<&'static Preset> {
    catalog().iter().find(|p| p.id == id)
}

pub fn default_preset() -> &'static Preset {
    catalog()
        .iter()
        .find(|p| p.default)
        .expect("un preset par défaut")
}

/// Leviers que le lancement applique réellement (contexte, effort, cache et
/// routage, déjà gérés au niveau du projet).
const APPLIED: &[&str] = &[
    BARE,
    LEAN,
    LEAN_SKILLS,
    EFFORT,
    "sharedCache",
    "tierRouting",
];

/// Un preset se choisit au menu s'il n'est pas caché et si tous ses leviers
/// sont appliqués au lancement.
pub fn selectable(p: &Preset) -> bool {
    !p.hidden && p.levers.iter().all(|l| APPLIED.contains(&l.as_str()))
}

/// Contexte et effort imposés par un preset choisi aux agents lancés (`None`
/// pour un preset inconnu ou non sélectionnable).
pub fn context_override(id: &str, profile_id: i64) -> Option<ProfileContext> {
    let p = get(id).filter(|p| selectable(p))?;
    let has = |l: &str| p.levers.iter().any(|x| x == l);
    let context = if has(BARE) {
        ContextMode::Bare
    } else if has(LEAN) {
        ContextMode::Minimal
    } else if has(LEAN_SKILLS) {
        ContextMode::Lean
    } else {
        ContextMode::Off
    };
    Some(ProfileContext {
        profile_id,
        context,
        effort_by_tier: has(EFFORT),
    })
}

#[tauri::command]
pub fn presets_list() -> Vec<Preset> {
    catalog()
        .iter()
        .filter(|p| selectable(p))
        .cloned()
        .collect()
}

/// Preset choisi du projet (le défaut sans choix valide).
#[tauri::command]
pub async fn preset_get(app: tauri::AppHandle, project_id: i64) -> Result<String, String> {
    crate::blocking(move || {
        let db = app.state::<crate::projects::Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        Ok(chosen(&conn, project_id))
    })
    .await
}

pub fn chosen(conn: &rusqlite::Connection, project_id: i64) -> String {
    crate::station::load(conn, project_id)
        .ok()
        .and_then(|s| s.preset)
        .filter(|id| get(id).is_some_and(selectable))
        .unwrap_or_else(|| default_preset().id.clone())
}

#[tauri::command]
pub async fn preset_set(
    app: tauri::AppHandle,
    project_id: i64,
    id: String,
) -> Result<String, String> {
    crate::blocking(move || {
        let db = app.state::<crate::projects::Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let patch = crate::station::SettingsPatch {
            preset: Some(id.clone()),
            ..Default::default()
        };
        crate::station::update(&conn, project_id, &patch)?;
        Ok(id)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_valide_avec_un_seul_defaut() {
        assert_eq!(catalog().len(), EMBEDDED.len());
        assert_eq!(catalog().iter().filter(|p| p.default).count(), 1);
        assert_eq!(default_preset().id, DEFAULT_ID);
        assert!(!default_preset().hidden);
    }

    #[test]
    fn variantes_du_banc_cachees_hors_menu() {
        let shown: Vec<&str> = catalog()
            .iter()
            .filter(|p| !p.hidden)
            .map(|p| p.id.as_str())
            .collect();
        for h in [
            "baseline",
            "bare",
            "model-light",
            "model-standard",
            "model-heavy",
        ] {
            assert!(!shown.contains(&h), "{h}");
        }
        assert!(shown.contains(&DEFAULT_ID));
    }

    #[test]
    fn rejette_levier_inconnu_et_champ_inconnu() {
        assert!(parse("id = \"x\"\nlevers = [\"nope\"]").is_err());
        assert!(parse("id = \"x\"\nbidon = 1").is_err());
        assert!(parse("id = \"x\"\nlevers = [\"ponytail\", \"shortPrompt\"]").is_err());
        assert!(parse("id = \"x\"\ntier = \"huge\"").is_err());
    }

    #[test]
    fn defaut_et_autres_preset_change_le_contexte() {
        let d = context_override(DEFAULT_ID, 1).unwrap();
        assert_eq!(d.context, ContextMode::Minimal);
        assert!(d.effort_by_tier);
        assert!(context_override("inconnu", 1).is_none());
        assert!(context_override("ponytail", 1).is_none());
        assert!(context_override("baseline", 1).is_none());
        let c = context_override("lean-skills", 7).unwrap();
        assert_eq!(c.context, ContextMode::Lean);
        assert!(!c.effort_by_tier);
        let c = context_override("lean-effort", 7).unwrap();
        assert_eq!(c.context, ContextMode::Minimal);
        assert!(c.effort_by_tier);
        assert_eq!(c.profile_id, 7);
    }
}
