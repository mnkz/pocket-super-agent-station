//! Réglage par projet « Qualité visuelle ». Actif, il coûte plus cher : les
//! tâches d'interface visible confiées à un dev passent du niveau `standard`
//! au niveau `heavy`, le dev reçoit une consigne de soin visuel et
//! l'orchestrateur sait que le projet est en qualité visuelle.
//!
//! Le choix est stocké avec les réglages du projet (`station::StationSettings`,
//! `visual_quality`) : `None` tant que l'utilisateur n'a rien choisi, ce qui
//! donne le défaut du type de projet appliqué (actif pour web / app front).

use crate::profiles::Role;
use crate::projects::Db;
use crate::routing::Tier;
use rusqlite::Connection;
use tauri::Manager;

/// Consigne ajoutée au dev quand la qualité visuelle est active.
pub const DEV_LINES: &str = "- Qualité visuelle active : si la tâche touche l'interface visible, soigne le rendu avant de t'arrêter (le build qui passe ne suffit pas). Charge la skill frontend-design si elle est disponible. Respecte la direction artistique du projet (docs/DESIGN.md s'il existe). Soigne la hiérarchie typographique, une échelle d'espacement régulière et une palette cohérente ; prévois les états hover et focus et le responsive. Pas de styles par défaut du navigateur, pas de look « template IA ».";

/// Consigne ajoutée à l'orchestrateur quand la qualité visuelle est active.
pub const ORCH_LINES: &str = "- Ce projet est en qualité visuelle : pour une tâche qui touche l'interface visible, confie-la à un dev et préfixe son titre par [UI] ; la station la lance alors au niveau heavy et le dev reçoit une consigne de soin visuel (direction artistique, typographie, espacements, états hover/focus, responsive). Ne mets pas heavy toi-même pour cela.\n- Qualité visuelle, demande d'interface : le plan commence par une tâche de rôle designer (il fixe la direction artistique dans docs/DESIGN.md et crée les tokens partagés), dont dépendent toutes les tâches front ; dans leur brief, impose de réutiliser docs/DESIGN.md et les tokens au lieu d'inventer un style. Si docs/DESIGN.md existe déjà dans le projet, ne relance le designer que si la demande change la direction artistique.";

/// Réglage effectif : le choix explicite, sinon le défaut du type de projet.
pub fn enabled(conn: &Connection, project_id: i64) -> bool {
    if let Ok(Some(v)) = crate::station::load(conn, project_id).map(|s| s.visual_quality) {
        return v;
    }
    matches!(
        crate::project_types::recall(conn, project_id),
        Ok(Some((type_id, _))) if crate::project_types::default_visual_quality(&type_id)
    )
}

/// Règle du niveau : une tâche d'interface confiée à un dev passe de
/// `standard` à `heavy` ; `light` et un `heavy` explicite ne bougent pas.
pub fn upgrade(on: bool, role: Role, tier: Tier, task: &str) -> Tier {
    // Le designer fixe la direction artistique : toujours heavy.
    if role == Role::Designer {
        return Tier::Heavy;
    }
    if on && role == Role::Dev && tier == Tier::Standard && crate::routing::is_ui_task(task) {
        Tier::Heavy
    } else {
        tier
    }
}

/// `upgrade` avec lecture du réglage du projet.
pub fn tier_for(conn: &Connection, project_id: i64, role: Role, tier: Tier, task: &str) -> Tier {
    upgrade(enabled(conn, project_id), role, tier, task)
}

/// Consignes du profil complétées selon son rôle (dev, orchestrateur).
pub fn with_instructions(base: &str, role: Role, on: bool) -> String {
    let extra = match role {
        Role::Dev if on => DEV_LINES,
        Role::Orchestrator if on => ORCH_LINES,
        _ => return base.to_string(),
    };
    if base.trim().is_empty() {
        extra.to_string()
    } else {
        format!("{}\n{extra}", base.trim_end())
    }
}

#[tauri::command]
pub async fn visual_quality_get(app: tauri::AppHandle, project_id: i64) -> Result<bool, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        Ok(enabled(&conn, project_id))
    })
    .await
}

#[tauri::command]
pub async fn visual_quality_set(
    app: tauri::AppHandle,
    project_id: i64,
    on: bool,
) -> Result<bool, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        crate::station::update(
            &conn,
            project_id,
            &crate::station::SettingsPatch {
                visual_quality: Some(on),
                ..Default::default()
            },
        )?;
        Ok(enabled(&conn, project_id))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn niveau_releve_seulement_pour_une_tache_ui_de_dev() {
        let ui = "[UI] Page d'accueil";
        assert_eq!(upgrade(true, Role::Dev, Tier::Standard, ui), Tier::Heavy);
        assert_eq!(
            upgrade(true, Role::Dev, Tier::Standard, "Ajoute le bouton Exporter"),
            Tier::Heavy
        );
        // Inactif : rien ne change.
        assert_eq!(
            upgrade(false, Role::Dev, Tier::Standard, ui),
            Tier::Standard
        );
        // Tâche sans interface, autre rôle, autre niveau.
        assert_eq!(
            upgrade(
                true,
                Role::Dev,
                Tier::Standard,
                "Ajoute la pagination de l'API"
            ),
            Tier::Standard
        );
        assert_eq!(
            upgrade(true, Role::Tester, Tier::Standard, ui),
            Tier::Standard
        );
        assert_eq!(
            upgrade(true, Role::Reviewer, Tier::Standard, ui),
            Tier::Standard
        );
        assert_eq!(upgrade(true, Role::Dev, Tier::Light, ui), Tier::Light);
        assert_eq!(upgrade(true, Role::Dev, Tier::Heavy, ui), Tier::Heavy);
    }

    #[test]
    fn consignes_selon_role_et_reglage() {
        let base = crate::profiles::builtin_instructions(Role::Dev).unwrap();
        let on = with_instructions(base, Role::Dev, true);
        assert!(on.starts_with(base));
        for mot in [
            "frontend-design",
            "docs/DESIGN.md",
            "hover",
            "responsive",
            "template IA",
        ] {
            assert!(on.contains(mot), "{mot}");
        }
        assert_eq!(with_instructions(base, Role::Dev, false), base);
        // Seuls le dev et l'orchestrateur sont concernés.
        assert_eq!(with_instructions("x", Role::Tester, true), "x");
        assert_eq!(with_instructions("x", Role::Reviewer, true), "x");
        let orch = with_instructions("x", Role::Orchestrator, true);
        assert!(orch.contains("qualité visuelle") && orch.contains("[UI]"));
        for mot in [
            "commence par une tâche de rôle designer",
            "dont dépendent toutes les tâches front",
            "réutiliser docs/DESIGN.md et les tokens",
            "existe déjà",
            "change la direction artistique",
        ] {
            assert!(orch.contains(mot), "{mot}");
        }
        assert_eq!(
            upgrade(false, Role::Designer, Tier::Light, "x"),
            Tier::Heavy
        );
        assert_eq!(with_instructions("x", Role::Orchestrator, false), "x");
        assert_eq!(with_instructions("", Role::Dev, true), DEV_LINES);
    }

    fn setup() -> (Connection, i64) {
        let c = Connection::open_in_memory().unwrap();
        crate::projects::init(&c).unwrap();
        crate::station::init(&c).unwrap();
        crate::project_types::init(&c).unwrap();
        let repo = crate::git::test_util::temp_repo("visual-quality");
        let id = crate::projects::add(&c, &repo.to_string_lossy())
            .unwrap()
            .id;
        (c, id)
    }

    #[test]
    fn defaut_selon_le_type_puis_choix_explicite() {
        let (c, p) = setup();
        // Aucun type, aucun choix : inactif.
        assert!(!enabled(&c, p));
        crate::project_types::remember(&c, p, "rust-cli", 1).unwrap();
        assert!(!enabled(&c, p));
        crate::project_types::remember(&c, p, "web-app", 2).unwrap();
        assert!(enabled(&c, p));
        // Le choix explicite l'emporte sur le défaut du type.
        let patch = |v| crate::station::SettingsPatch {
            visual_quality: Some(v),
            ..Default::default()
        };
        crate::station::update(&c, p, &patch(false)).unwrap();
        assert!(!enabled(&c, p));
        crate::station::update(&c, p, &patch(true)).unwrap();
        crate::project_types::forget(&c, p).unwrap();
        assert!(enabled(&c, p));
        assert_eq!(
            tier_for(&c, p, Role::Dev, Tier::Standard, "[UI] Barre latérale"),
            Tier::Heavy
        );
    }
}
