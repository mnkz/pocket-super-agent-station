//! Packs et combos de skills (M14).
//!
//! Catalogue embarqué (`skill-packs.json`, curation du 2026-12-12) : packs par
//! catégorie, combos ordonnés, règles d'exclusion. L'affichage n'a besoin
//! d'aucun réseau. L'installation réutilise la bibliothèque de skills
//! (téléchargement, AUDIT obligatoire, activation) et reste soumise à son
//! opt-in réseau. Règles bloquantes : un seul moteur de spec, un seul pack de
//! goût UI ; la proposition de remplacement désactive les packs en conflit.

use crate::skills_lib::{self as sl, Http, InstalledSkill};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tauri::Manager;

const DATA: &str = include_str!("../skill-packs.json");

// ------------------------------------------------------------------ Données

#[derive(Debug, Clone, Deserialize)]
struct L {
    fr: String,
    en: String,
}

impl L {
    fn pick(&self, lang: &str) -> String {
        if lang == "fr" {
            self.fr.clone()
        } else {
            self.en.clone()
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Source {
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, Deserialize)]
struct RawPack {
    id: String,
    repo: String,
    name: String,
    category: String,
    summary: L,
    skills: Vec<String>,
    clis: Vec<String>,
    license: String,
    stars: u64,
    source: Source,
    note: Option<L>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawStep {
    pack: String,
    #[serde(default)]
    alternatives: Vec<String>,
    #[serde(default)]
    optional: bool,
    role: L,
}

#[derive(Debug, Clone, Deserialize)]
struct RawCombo {
    id: String,
    kind: String,
    name: L,
    when: L,
    steps: Vec<RawStep>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawRule {
    id: String,
    block: bool,
    name: L,
    packs: Vec<String>,
    message: L,
}

#[derive(Debug, Clone, Deserialize)]
struct RawCaution {
    id: String,
    repo: String,
    pack: Option<String>,
    text: L,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawData {
    curated_at: String,
    categories: Vec<String>,
    packs: Vec<RawPack>,
    combos: Vec<RawCombo>,
    rules: Vec<RawRule>,
    cautions: Vec<RawCaution>,
}

impl RawPack {
    fn owner_repo(&self) -> (&str, &str) {
        self.repo.split_once('/').unwrap_or(("", ""))
    }
}

/// Dernier élément d'un dossier de skill (nom activé dans `.claude/skills`).
fn folder_of(dir: &str) -> &str {
    dir.rsplit('/').next().unwrap_or(dir)
}

/// Charge et valide le catalogue embarqué.
fn load() -> Result<RawData, String> {
    let d: RawData =
        serde_json::from_str(DATA).map_err(|e| format!("skill-packs.json invalide : {e}"))?;
    validate(&d)?;
    Ok(d)
}

fn validate(d: &RawData) -> Result<(), String> {
    let ids: BTreeSet<&str> = d.packs.iter().map(|p| p.id.as_str()).collect();
    if ids.len() != d.packs.len() {
        return Err("Identifiants de pack en double".into());
    }
    let known = |id: &str| ids.contains(id);
    for p in &d.packs {
        let (o, r) = p.owner_repo();
        if !sl::valid_part(o) || !sl::valid_part(r) || p.repo.matches('/').count() != 1 {
            return Err(format!("Dépôt invalide : {}", p.repo));
        }
        if !d.categories.contains(&p.category) {
            return Err(format!("Catégorie inconnue pour {}", p.id));
        }
        if p.skills.is_empty() || p.summary.fr.is_empty() || p.summary.en.is_empty() {
            return Err(format!("Pack incomplet : {}", p.id));
        }
        for s in &p.skills {
            if !sl::safe_rel(s) || !sl::valid_part(folder_of(s)) {
                return Err(format!("Skill invalide dans {} : {s}", p.id));
            }
        }
        if !p.source.url.starts_with("https://") || p.clis.is_empty() {
            return Err(format!("Source ou CLI manquant : {}", p.id));
        }
    }
    let mut combo_ids = BTreeSet::new();
    for c in &d.combos {
        if !combo_ids.insert(c.id.as_str()) || ids.contains(c.id.as_str()) {
            return Err(format!("Identifiant de combo en double : {}", c.id));
        }
        if !matches!(c.kind.as_str(), "combo" | "addon") {
            return Err(format!("Type de combo inconnu : {}", c.id));
        }
        if c.steps.iter().all(|s| s.optional) {
            return Err(format!("Combo sans étape obligatoire : {}", c.id));
        }
        for s in &c.steps {
            if !known(&s.pack) || s.alternatives.iter().any(|a| !known(a)) {
                return Err(format!("Combo {} : pack inconnu", c.id));
            }
        }
    }
    for r in &d.rules {
        if r.packs.len() < 2 || r.packs.iter().any(|p| !known(p)) {
            return Err(format!("Règle {} incohérente", r.id));
        }
    }
    for c in &d.cautions {
        if c.pack.as_deref().is_some_and(|p| !known(p)) || c.repo.is_empty() || c.id.is_empty() {
            return Err(format!("Mise en garde {} incohérente", c.id));
        }
    }
    // Un combo ne doit pas violer lui-même une règle bloquante.
    for c in &d.combos {
        let wanted = combo_packs(c);
        for r in d.rules.iter().filter(|r| r.block) {
            if r.packs.iter().filter(|p| wanted.contains(p)).count() > 1 {
                return Err(format!("Combo {} contredit la règle {}", c.id, r.id));
            }
        }
    }
    Ok(())
}

/// Packs installés par un combo (étapes obligatoires, dans l'ordre).
fn combo_packs(c: &RawCombo) -> Vec<String> {
    c.steps
        .iter()
        .filter(|s| !s.optional)
        .map(|s| s.pack.clone())
        .collect()
}

// ------------------------------------------------------------------ Exclusions

/// Conflit bloquant : `rule` oppose les packs déjà actifs aux packs voulus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub rule: String,
    pub active: Vec<String>,
    pub wanted: String,
}

impl Conflict {
    /// Code d'erreur lu par l'interface : `EXCLUSION:<règle>:<actifs>:<voulu>`.
    pub fn code(&self) -> String {
        format!(
            "EXCLUSION:{}:{}:{}",
            self.rule,
            self.active.join(","),
            self.wanted
        )
    }
}

/// Vérifie les règles pour `wanted` face aux packs `active` de la portée.
/// Renvoie les identifiants des règles non bloquantes violées (avertissements).
fn check_rules(
    d: &RawData,
    active: &BTreeSet<String>,
    wanted: &[String],
) -> Result<Vec<String>, Conflict> {
    let mut warnings = Vec::new();
    for r in &d.rules {
        let w: Vec<&String> = wanted.iter().filter(|p| r.packs.contains(p)).collect();
        if w.is_empty() {
            continue;
        }
        let mut others: Vec<String> = r
            .packs
            .iter()
            .filter(|p| active.contains(*p) && !wanted.contains(p))
            .cloned()
            .collect();
        others.extend(w.iter().skip(1).map(|p| (*p).clone()));
        if others.is_empty() {
            continue;
        }
        if r.block {
            return Err(Conflict {
                rule: r.id.clone(),
                active: others,
                wanted: w[0].clone(),
            });
        }
        warnings.push(r.id.clone());
    }
    Ok(warnings)
}

// ------------------------------------------------------------------ Catalogue

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackInfo {
    pub id: String,
    pub repo: String,
    pub name: String,
    pub category: String,
    pub summary: String,
    /// Noms des skills phares installées par le pack.
    pub skills: Vec<String>,
    pub clis: Vec<String>,
    pub license: Option<String>,
    pub stars: u64,
    pub source: Source,
    pub note: Option<String>,
    /// Skills phares présentes dans la bibliothèque locale.
    pub installed_count: usize,
    pub active_global: bool,
    pub active_projects: Vec<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepInfo {
    pub pack: String,
    pub alternatives: Vec<String>,
    pub optional: bool,
    pub role: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComboInfo {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub when: String,
    pub steps: Vec<StepInfo>,
    /// Le combo contient un moteur de spec (règle `spec-engine`).
    pub single_engine: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleInfo {
    pub id: String,
    pub block: bool,
    pub name: String,
    pub packs: Vec<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CautionInfo {
    pub id: String,
    pub repo: String,
    pub pack: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub curated_at: String,
    pub categories: Vec<String>,
    pub packs: Vec<PackInfo>,
    pub combos: Vec<ComboInfo>,
    pub rules: Vec<RuleInfo>,
    pub cautions: Vec<CautionInfo>,
    /// Bibliothèque en ligne activée (l'installation l'exige).
    pub online_enabled: bool,
    /// Étoiles rafraîchies depuis le cache de la bibliothèque.
    pub stars_refreshed: bool,
}

fn is_pack_skill(p: &RawPack, s: &InstalledSkill) -> bool {
    let (o, r) = p.owner_repo();
    s.owner.eq_ignore_ascii_case(o)
        && s.repo.eq_ignore_ascii_case(r)
        && p.skills.iter().any(|d| folder_of(d) == s.skill)
}

/// Catalogue localisé avec l'état installé/activé et les étoiles du cache.
fn catalog(
    d: &RawData,
    lang: &str,
    installed: &[InstalledSkill],
    cache_stars: &BTreeMap<String, u64>,
    online_enabled: bool,
) -> Catalog {
    let mut refreshed = false;
    let packs = d
        .packs
        .iter()
        .map(|p| {
            let mine: Vec<&InstalledSkill> =
                installed.iter().filter(|s| is_pack_skill(p, s)).collect();
            let mut projects: Vec<i64> = mine
                .iter()
                .flat_map(|s| s.active_projects.iter().copied())
                .collect();
            projects.sort_unstable();
            projects.dedup();
            let stars = match cache_stars.get(&p.repo.to_lowercase()) {
                Some(s) if *s > 0 => {
                    refreshed = true;
                    *s
                }
                _ => p.stars,
            };
            PackInfo {
                id: p.id.clone(),
                repo: p.repo.clone(),
                name: p.name.clone(),
                category: p.category.clone(),
                summary: p.summary.pick(lang),
                skills: p.skills.iter().map(|s| folder_of(s).to_string()).collect(),
                clis: p.clis.clone(),
                license: Some(p.license.clone()).filter(|l| !l.is_empty()),
                stars,
                source: p.source.clone(),
                note: p.note.as_ref().map(|n| n.pick(lang)),
                installed_count: mine.len(),
                active_global: mine.iter().any(|s| s.active_global),
                active_projects: projects,
            }
        })
        .collect();
    let engine = d.rules.iter().find(|r| r.id == "spec-engine");
    let combos = d
        .combos
        .iter()
        .map(|c| ComboInfo {
            id: c.id.clone(),
            kind: c.kind.clone(),
            name: c.name.pick(lang),
            when: c.when.pick(lang),
            single_engine: engine
                .is_some_and(|r| c.steps.iter().any(|s| r.packs.contains(&s.pack))),
            steps: c
                .steps
                .iter()
                .map(|s| StepInfo {
                    pack: s.pack.clone(),
                    alternatives: s.alternatives.clone(),
                    optional: s.optional,
                    role: s.role.pick(lang),
                })
                .collect(),
        })
        .collect();
    Catalog {
        curated_at: d.curated_at.clone(),
        categories: d.categories.clone(),
        packs,
        combos,
        rules: d
            .rules
            .iter()
            .map(|r| RuleInfo {
                id: r.id.clone(),
                block: r.block,
                name: r.name.pick(lang),
                packs: r.packs.clone(),
                message: r.message.pick(lang),
            })
            .collect(),
        cautions: d
            .cautions
            .iter()
            .map(|c| CautionInfo {
                id: c.id.clone(),
                repo: c.repo.clone(),
                pack: c.pack.clone(),
                text: c.text.pick(lang),
            })
            .collect(),
        online_enabled,
        stars_refreshed: refreshed,
    }
}

/// Identifiants de combo connus (vérifie le lien avec les types de projet).
#[cfg(test)]
fn combo_ids() -> Vec<String> {
    load()
        .map(|d| d.combos.into_iter().map(|c| c.id).collect())
        .unwrap_or_default()
}

// ------------------------------------------------------------------ Installation

/// Packs voulus pour un identifiant de pack ou de combo.
fn resolve(d: &RawData, id: &str) -> Result<Vec<String>, String> {
    if d.packs.iter().any(|p| p.id == id) {
        return Ok(vec![id.to_string()]);
    }
    d.combos
        .iter()
        .find(|c| c.id == id)
        .map(combo_packs)
        .ok_or_else(|| "Pack ou combo inconnu".to_string())
}

/// Packs actifs sur la portée (au moins une skill phare activée).
fn active_packs(
    d: &RawData,
    installed: &[InstalledSkill],
    project: Option<i64>,
) -> BTreeSet<String> {
    d.packs
        .iter()
        .filter(|p| {
            installed.iter().any(|s| {
                is_pack_skill(p, s)
                    && match project {
                        None => s.active_global,
                        Some(id) => s.active_projects.contains(&id),
                    }
            })
        })
        .map(|p| p.id.clone())
        .collect()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillOutcome {
    pub dir: String,
    pub name: String,
    /// `activated`, `highRisk` (confirmation requise), `missing` ou `error`.
    pub status: String,
    pub risk: Option<crate::audit::Risk>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackOutcome {
    pub pack: String,
    pub skills: Vec<SkillOutcome>,
    /// Échec du pack entier (réseau, limite d'API…) : code lisible par l'UI.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallReport {
    pub packs: Vec<PackOutcome>,
    /// Règles non bloquantes violées (ex. revue en double).
    pub warnings: Vec<String>,
    /// Packs désactivés pour faire place (remplacement demandé).
    pub replaced: Vec<String>,
}

/// Télécharge, audite puis active les skills phares de chaque pack.
#[allow(clippy::too_many_arguments)]
fn install_packs(
    http: &dyn Http,
    token: Option<&str>,
    lib: &Path,
    base: &Path,
    now: i64,
    packs: &[&RawPack],
    confirm_high: bool,
) -> Vec<PackOutcome> {
    let cache = lib.join("cache.json");
    let mut out = Vec::new();
    for p in packs {
        let (owner, repo) = p.owner_repo();
        let mut outcome = PackOutcome {
            pack: p.id.clone(),
            skills: Vec::new(),
            error: None,
        };
        let tree = match sl::tree(http, token, &cache, now, owner, repo, false) {
            Ok(t) => t.value,
            Err(e) => {
                outcome.error = Some(e);
                out.push(outcome);
                break;
            }
        };
        let refs = sl::skill_dirs(&tree, repo);
        for dir in &p.skills {
            let mut so = SkillOutcome {
                dir: dir.clone(),
                name: folder_of(dir).to_string(),
                status: "error".into(),
                risk: None,
                error: None,
            };
            if !refs.iter().any(|r| &r.dir == dir) {
                so.status = "missing".into();
                outcome.skills.push(so);
                continue;
            }
            let res = sl::install(http, token, lib, now, owner, repo, dir).and_then(|s| {
                sl::activate_checked(lib, base, now, owner, repo, &s.skill, confirm_high)
            });
            match res {
                Ok((_, audit)) => {
                    so.status = "activated".into();
                    so.risk = Some(audit.risk);
                }
                Err(e) if e == "HIGH_RISK" => {
                    so.status = "highRisk".into();
                    so.risk = Some(crate::audit::Risk::High);
                }
                Err(e) => so.error = Some(e),
            }
            outcome.skills.push(so);
        }
        let fatal = outcome.skills.iter().any(|s| {
            s.error
                .as_deref()
                .is_some_and(|e| e.starts_with("RATE_LIMIT") || e == "OFFLINE")
        });
        out.push(outcome);
        if fatal {
            break;
        }
    }
    out
}

/// Désactive (sur la portée) les skills phares des packs en conflit.
fn deactivate_packs(d: &RawData, base: &Path, ids: &[String]) -> Result<(), String> {
    for p in d.packs.iter().filter(|p| ids.contains(&p.id)) {
        let (o, r) = p.owner_repo();
        for dir in &p.skills {
            sl::deactivate(base, o, r, folder_of(dir))?;
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ Commandes

#[tauri::command]
pub async fn skill_packs_list(app: tauri::AppHandle, lang: String) -> Result<Catalog, String> {
    crate::blocking(move || {
        let d = load()?;
        let root = sl::app_root(&app)?;
        let installed = sl::installed(
            &sl::library_root(&root),
            sl::home().as_deref(),
            &sl::project_list(&app)?,
        );
        let stars = sl::cached_stars(&sl::cache_file(&root));
        let enabled = {
            let db = app.state::<crate::projects::Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            sl::load_config(&conn)?.enabled
        };
        let lang = if lang.starts_with("fr") { "fr" } else { "en" };
        Ok(catalog(&d, lang, &installed, &stars, enabled))
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn skill_pack_install(
    app: tauri::AppHandle,
    pack_or_combo: String,
    scope: String,
    project_id: Option<i64>,
    replace: bool,
    confirm_high: bool,
    agents_pointer: bool,
) -> Result<InstallReport, String> {
    crate::blocking(move || {
        sl::require_enabled(&app)?;
        let d = load()?;
        let wanted = resolve(&d, &pack_or_combo)?;
        let root = sl::app_root(&app)?;
        let lib = sl::library_root(&root);
        let base = sl::scope_base(&app, &scope, project_id)?;
        let project = if scope == "project" { project_id } else { None };
        let installed = sl::installed(&lib, sl::home().as_deref(), &sl::project_list(&app)?);
        let active = active_packs(&d, &installed, project);
        let mut replaced = Vec::new();
        let warnings = match check_rules(&d, &active, &wanted) {
            Ok(w) => w,
            Err(c) if replace => {
                // Remplacement demandé : désactive les packs en conflit puis revérifie.
                replaced = c.active.clone();
                deactivate_packs(&d, &base, &replaced)?;
                let mut now_active = active.clone();
                for id in &replaced {
                    now_active.remove(id);
                }
                check_rules(&d, &now_active, &wanted).map_err(|c| c.code())?
            }
            Err(c) => return Err(c.code()),
        };
        let packs: Vec<&RawPack> = wanted
            .iter()
            .filter_map(|id| d.packs.iter().find(|p| &p.id == id))
            .collect();
        let token = sl::get_token(&crate::secrets::default_store());
        let outcomes = install_packs(
            &sl::UreqHttp,
            token.as_deref(),
            &lib,
            &base,
            sl::now_secs(),
            &packs,
            confirm_high,
        );
        if scope == "project" && agents_pointer {
            let _ = sl::sync_pointer(&base, true);
        }
        Ok(InstallReport {
            packs: outcomes,
            warnings,
            replaced,
        })
    })
    .await
}

// ------------------------------------------------------------------ Tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skills_lib::Resp;

    fn data() -> RawData {
        load().expect("catalogue valide")
    }

    fn set(ids: &[&str]) -> BTreeSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    fn v(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn catalogue_charge_et_valide() {
        let d = data();
        assert_eq!(d.packs.len(), 25);
        assert_eq!(d.curated_at, "2026-12-12");
        for id in [
            "feature",
            "spec-versioned",
            "regulated",
            "ui-react",
            "game-threejs",
            "launch",
            "long-session",
            "less-code",
        ] {
            assert!(d.combos.iter().any(|c| c.id == id), "combo {id}");
        }
        // Toutes les catégories demandées sont utilisées.
        for c in &d.categories {
            assert!(d.packs.iter().any(|p| &p.category == c), "catégorie {c}");
        }
    }

    #[test]
    fn depots_et_skills_valides() {
        for p in &data().packs {
            let (o, r) = p.owner_repo();
            assert!(sl::valid_part(o) && sl::valid_part(r), "{}", p.repo);
            for s in &p.skills {
                assert!(sl::safe_rel(s), "{s}");
            }
        }
    }

    #[test]
    fn validation_refuse_les_incoherences() {
        let mut d = data();
        d.combos[0].steps[0].pack = "inconnu".into();
        assert!(validate(&d).is_err());
        let mut d = data();
        d.packs[0].repo = "pas-un-depot".into();
        assert!(validate(&d).is_err());
        let mut d = data();
        d.rules[0].packs.push("inconnu".into());
        assert!(validate(&d).is_err());
        // Un combo qui empile deux moteurs de spec est refusé.
        let mut d = data();
        let step = d.combos[0].steps[0].clone();
        let mut second = step.clone();
        second.pack = "superpowers".into();
        d.combos[0].steps = vec![
            RawStep {
                pack: "spec-kit".into(),
                ..step
            },
            second,
        ];
        assert!(validate(&d).is_err());
    }

    #[test]
    fn regles_coherentes() {
        let d = data();
        let engine = d.rules.iter().find(|r| r.id == "spec-engine").unwrap();
        for id in [
            "superpowers",
            "spec-kit",
            "openspec",
            "bmad",
            "gsd-core",
            "matt-pocock",
        ] {
            assert!(engine.packs.contains(&id.to_string()), "{id}");
        }
        assert!(engine.block);
        let ui = d.rules.iter().find(|r| r.id == "ui-taste").unwrap();
        assert!(ui.block && ui.packs.len() == 3);
        let rev = d.rules.iter().find(|r| r.id == "review-overlap").unwrap();
        assert!(!rev.block);
        // Aucun combo (ni ses alternatives, prises une à une) ne viole une règle bloquante.
        for c in &d.combos {
            for s in &c.steps {
                for alt in &s.alternatives {
                    let mut w = combo_packs(c);
                    w.retain(|p| p != &s.pack);
                    w.push(alt.clone());
                    assert!(check_rules(&d, &BTreeSet::new(), &w).is_ok(), "{}", c.id);
                }
            }
        }
    }

    #[test]
    fn exclusion_second_moteur_de_spec() {
        let d = data();
        let c = check_rules(&d, &set(&["superpowers"]), &v(&["spec-kit"])).unwrap_err();
        assert_eq!(c.rule, "spec-engine");
        assert_eq!(c.active, v(&["superpowers"]));
        assert_eq!(c.code(), "EXCLUSION:spec-engine:superpowers:spec-kit");
        // Le même moteur déjà actif n'est pas un conflit.
        assert!(check_rules(&d, &set(&["spec-kit"]), &v(&["spec-kit"])).is_ok());
        // Un moteur et un pack hors règle : pas de conflit.
        assert!(check_rules(&d, &set(&["superpowers"]), &v(&["planning-with-files"])).is_ok());
        // Deux moteurs demandés ensemble.
        assert!(check_rules(&d, &BTreeSet::new(), &v(&["bmad", "openspec"])).is_err());
    }

    #[test]
    fn exclusion_gout_ui_et_avertissement_revue() {
        let d = data();
        let c = check_rules(&d, &set(&["taste"]), &v(&["impeccable"])).unwrap_err();
        assert_eq!(c.rule, "ui-taste");
        // gstack + Addy Osmani : avertissement, pas un refus.
        let w = check_rules(&d, &set(&["gstack"]), &v(&["addy-osmani"])).unwrap();
        assert_eq!(w, v(&["review-overlap"]));
        assert!(
            check_rules(&d, &BTreeSet::new(), &v(&["gstack"]))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn resolution_pack_ou_combo() {
        let d = data();
        assert_eq!(resolve(&d, "gstack").unwrap(), v(&["gstack"]));
        // Les étapes optionnelles ne sont pas installées par défaut.
        let ui = resolve(&d, "ui-react").unwrap();
        assert_eq!(
            ui,
            v(&[
                "modern-web-guidance",
                "ui-ux-pro-max",
                "vercel-agent-skills"
            ])
        );
        assert_eq!(resolve(&d, "regulated").unwrap(), v(&["bmad"]));
        assert!(resolve(&d, "nimporte-quoi").is_err());
    }

    #[test]
    fn types_de_projet_recommandent_un_combo_connu() {
        let ids = combo_ids();
        let types = crate::project_types::builtin("fr");
        assert!(!types.is_empty());
        for t in &types {
            assert!(ids.contains(&t.combo), "type {} → combo {}", t.id, t.combo);
        }
        let get = |id: &str| types.iter().find(|t| t.id == id).unwrap().combo.clone();
        assert_eq!(get("web-3d-game"), "game-threejs");
        assert_eq!(get("web-app"), "ui-react");
        assert_eq!(get("spec-kit"), "spec-versioned");
        assert_eq!(get("bmad"), "regulated");
    }

    fn installed_skill(
        owner: &str,
        repo: &str,
        skill: &str,
        global: bool,
        projects: &[i64],
    ) -> InstalledSkill {
        InstalledSkill {
            owner: owner.into(),
            repo: repo.into(),
            skill: skill.into(),
            name: skill.into(),
            description: String::new(),
            dir: String::new(),
            source_dir: String::new(),
            installed_at: 0,
            active_global: global,
            active_projects: projects.to_vec(),
            skipped: 0,
        }
    }

    #[test]
    fn etat_actif_par_portee_et_etoiles_du_cache() {
        let d = data();
        let inst = vec![
            installed_skill("obra", "superpowers", "brainstorming", false, &[3]),
            installed_skill("obra", "superpowers", "autre-skill", true, &[]),
        ];
        assert_eq!(active_packs(&d, &inst, Some(3)), set(&["superpowers"]));
        assert!(active_packs(&d, &inst, Some(4)).is_empty());
        // `autre-skill` n'est pas une skill phare : la portée globale reste vide.
        assert!(active_packs(&d, &inst, None).is_empty());
        let mut stars = BTreeMap::new();
        stars.insert("obra/superpowers".to_string(), 999_999u64);
        let cat = catalog(&d, "fr", &inst, &stars, false);
        let p = cat.packs.iter().find(|p| p.id == "superpowers").unwrap();
        assert_eq!((p.stars, p.installed_count), (999_999, 1));
        assert_eq!(p.active_projects, vec![3]);
        assert!(cat.stars_refreshed && !cat.online_enabled);
        let none = catalog(&d, "en", &[], &BTreeMap::new(), true);
        assert!(!none.stars_refreshed);
        assert_eq!(
            none.packs.iter().find(|p| p.id == "taste").unwrap().stars,
            128_627
        );
        assert!(
            none.combos
                .iter()
                .find(|c| c.id == "regulated")
                .unwrap()
                .single_engine
        );
        assert!(
            !none
                .combos
                .iter()
                .find(|c| c.id == "launch")
                .unwrap()
                .single_engine
        );
        // Licence non déclarée → None.
        assert!(
            none.packs
                .iter()
                .find(|p| p.id == "anthropic-skills")
                .unwrap()
                .license
                .is_none()
        );
    }

    struct Fake(BTreeMap<String, Vec<u8>>);

    impl Http for Fake {
        fn get(&self, url: &str, _accept: &str, _token: Option<&str>) -> Result<Resp, String> {
            assert!(sl::allowed_url(url), "hôte non autorisé : {url}");
            let hit = self.0.iter().find(|(k, _)| url.contains(k.as_str()));
            Ok(match hit {
                Some((_, b)) => Resp {
                    status: 200,
                    body: b.clone(),
                    remaining: Some(50),
                    reset: None,
                },
                None => Resp {
                    status: 404,
                    body: vec![],
                    remaining: Some(50),
                    reset: None,
                },
            })
        }
    }

    #[test]
    fn installation_audit_activation_et_manquantes() {
        let root = std::env::temp_dir().join(format!("psas-packs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let lib = root.join("skills-library");
        let base = root.join("home");
        std::fs::create_dir_all(&lib).unwrap();
        let mut routes = BTreeMap::new();
        routes.insert(
            "git/trees/HEAD".to_string(),
            br#"{"truncated":false,"tree":[
                {"path":"skills/planning-with-files/SKILL.md","type":"blob","size":40}]}"#
                .to_vec(),
        );
        let md = b"---\nname: planning-with-files\ndescription: plan\n---\n# Plan\n";
        let mut tar_bytes = Vec::new();
        {
            let mut b = tar::Builder::new(&mut tar_bytes);
            let mut h = tar::Header::new_gnu();
            h.set_size(md.len() as u64);
            h.set_mode(0o644);
            b.append_data(
                &mut h,
                "planning-with-files-abc/skills/planning-with-files/SKILL.md",
                &md[..],
            )
            .unwrap();
            b.finish().unwrap();
        }
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &tar_bytes).unwrap();
        routes.insert(
            "codeload.github.com/OthmanAdi/planning-with-files/tar.gz".to_string(),
            gz.finish().unwrap(),
        );
        let d = data();
        let pack = d
            .packs
            .iter()
            .find(|p| p.id == "planning-with-files")
            .unwrap();
        let out = install_packs(
            &Fake(routes.clone()),
            None,
            &lib,
            &base,
            100,
            &[pack],
            false,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].skills[0].status, "activated");
        assert!(sl::is_active(
            &base,
            "OthmanAdi",
            "planning-with-files",
            "planning-with-files"
        ));
        // Pack dont les skills phares ne sont pas dans l'arbre : « missing », sans échec.
        let other = d.packs.iter().find(|p| p.id == "openspec").unwrap();
        let out = install_packs(&Fake(routes), None, &lib, &base, 100, &[other], false);
        assert!(out[0].skills.iter().all(|s| s.status == "missing"));
        assert!(out[0].error.is_none());
        // Remplacement : désactive les skills phares du pack.
        deactivate_packs(&d, &base, &v(&["planning-with-files"])).unwrap();
        assert!(!sl::is_active(
            &base,
            "OthmanAdi",
            "planning-with-files",
            "planning-with-files"
        ));
        let _ = std::fs::remove_dir_all(&root);
    }
}
