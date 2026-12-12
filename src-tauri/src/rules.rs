//! Source unique de règles (M6.4). Chaque projet a un fichier `rules.md` géré
//! par la station (`<app_data>/stations/<id>/data/rules.md`). Il est :
//! - injecté dans les consignes des profils d'agents (concaténation courte) ;
//! - synchronisé, à la demande, vers `AGENTS.md`, `CLAUDE.md` et `GEMINI.md` du
//!   dépôt, dans un bloc délimité. Rien n'est jamais modifié hors du bloc.

use crate::projects::Db;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::Manager;

pub const START: &str = "<!-- psas:rules:start -->";
pub const END: &str = "<!-- psas:rules:end -->";
/// Fichiers du dépôt qui peuvent recevoir le bloc.
pub const TARGETS: [&str; 3] = ["AGENTS.md", "CLAUDE.md", "GEMINI.md"];
/// Taille maximale des règles injectées dans la ligne de commande d'un agent
/// (la ligne de commande Windows est limitée à 32 000 caractères).
const MAX_INJECTED: usize = 8_000;
const MAX_RULES: usize = 200_000;

pub fn rules_path(root: &Path, project_id: i64) -> PathBuf {
    crate::station::station_dir(root, project_id)
        .join("data")
        .join("rules.md")
}

/// Règles du projet ; chaîne vide si le fichier n'existe pas.
pub fn read(root: &Path, project_id: i64) -> String {
    std::fs::read_to_string(rules_path(root, project_id)).unwrap_or_default()
}

pub fn write(root: &Path, project_id: i64, text: &str) -> Result<(), String> {
    if text.len() > MAX_RULES {
        return Err(format!(
            "Règles trop longues (maximum {MAX_RULES} caractères)"
        ));
    }
    let path = rules_path(root, project_id);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Création du dossier : {e}"))?;
    }
    std::fs::write(&path, text).map_err(|e| format!("Écriture de rules.md : {e}"))
}

/// Ajoute une règle (une ligne `- …`) à la fin des règles, sans doublon.
/// Renvoie vrai si la ligne a été ajoutée.
pub fn append_rule(root: &Path, project_id: i64, text: &str) -> Result<bool, String> {
    let line = format!(
        "- {}",
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    );
    let mut current = read(root, project_id);
    if current.lines().any(|l| l.trim() == line) {
        return Ok(false);
    }
    if !current.is_empty() && !current.ends_with('\n') {
        current.push('\n');
    }
    current.push_str(&line);
    current.push('\n');
    write(root, project_id, &current)?;
    Ok(true)
}

/// Estimation du nombre de tokens (caractères / 4), à étiqueter « estimation ».
pub fn estimate_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

/// Consignes d'un profil suivies des règles du projet (rien si pas de règles).
pub fn with_rules(base: &str, rules: &str) -> String {
    let rules = rules.trim();
    if rules.is_empty() {
        return base.to_string();
    }
    let cut: String = rules.chars().take(MAX_INJECTED).collect();
    let more = if cut.len() < rules.len() { "\n…" } else { "" };
    let block = format!("Règles du projet :\n{cut}{more}");
    if base.trim().is_empty() {
        block
    } else {
        format!("{}\n\n{block}", base.trim_end())
    }
}

// ------------------------------------------------------------ Bloc délimité

fn eol_of(text: &str) -> &'static str {
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count();
    if crlf > 0 && crlf * 2 >= lf {
        "\r\n"
    } else {
        "\n"
    }
}

/// Position du bloc existant : (début du marqueur de début, fin du marqueur de fin).
fn find_block(text: &str, start: &str, end: &str) -> Result<Option<(usize, usize)>, String> {
    let Some(s) = text.find(start) else {
        return if text.contains(end) {
            Err("Bloc incomplet : marqueur de fin sans marqueur de début".into())
        } else {
            Ok(None)
        };
    };
    match text[s + start.len()..].find(end) {
        Some(e) => Ok(Some((s, s + start.len() + e + end.len()))),
        None => Err("Bloc incomplet : marqueur de début sans marqueur de fin".into()),
    }
}

/// Texte du fichier une fois le bloc posé (vide : bloc supprimé). Le contenu
/// hors du bloc est conservé octet pour octet ; le bloc prend les fins de ligne
/// du fichier (LF pour un fichier neuf).
#[cfg_attr(not(test), allow(dead_code))]
pub fn apply_block(existing: &str, rules: &str) -> Result<String, String> {
    apply_block_with(existing, START, END, rules)
}

/// Comme `apply_block`, avec d'autres marqueurs (blocs `psas:type`, `psas:skills`).
pub fn apply_block_with(
    existing: &str,
    start: &str,
    end: &str,
    rules: &str,
) -> Result<String, String> {
    let found = find_block(existing, start, end)?;
    let rules = rules.trim();
    if rules.is_empty() {
        let Some((s, e)) = found else {
            return Ok(existing.to_string());
        };
        let eol = eol_of(existing);
        let before = &existing[..s];
        let mut after = &existing[e..];
        after = after.strip_prefix(eol).unwrap_or(after);
        // Le bloc posé en fin de fichier était précédé d'une ligne vide : on la retire aussi.
        let before = if after.is_empty() {
            let two = format!("{eol}{eol}");
            before.strip_suffix(two.as_str()).map_or(before, |b| {
                // On garde le retour à la ligne final de la dernière ligne utile.
                &before[..b.len() + eol.len()]
            })
        } else {
            before
        };
        return Ok(format!("{before}{after}"));
    }
    let eol = eol_of(existing);
    let body: Vec<&str> = rules.lines().map(|l| l.trim_end_matches('\r')).collect();
    let block = format!("{start}{eol}{}{eol}{end}", body.join(eol));
    Ok(match found {
        Some((s, e)) => format!("{}{block}{}", &existing[..s], &existing[e..]),
        None if existing.is_empty() => format!("{block}{eol}"),
        None => {
            let mut out = existing.to_string();
            if !out.ends_with('\n') {
                out.push_str(eol);
            }
            out.push_str(eol);
            out.push_str(&block);
            out.push_str(eol);
            out
        }
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDiff {
    pub file: String,
    /// Le fichier n'existe pas encore : il serait créé.
    pub created: bool,
    pub changed: bool,
    /// Numéro (à partir de 1) de la première ligne modifiée.
    pub line: usize,
    pub removed: Vec<String>,
    pub added: Vec<String>,
}

/// Différence de lignes entre `before` et `after` : préfixe et suffixe communs
/// écartés, le reste est retiré puis ajouté (une seule zone change : le bloc).
pub fn diff_lines(file: &str, created: bool, before: &str, after: &str) -> FileDiff {
    let a: Vec<&str> = before.lines().collect();
    let b: Vec<&str> = after.lines().collect();
    let mut pre = 0;
    while pre < a.len() && pre < b.len() && a[pre] == b[pre] {
        pre += 1;
    }
    let mut suf = 0;
    while suf < a.len() - pre && suf < b.len() - pre && a[a.len() - 1 - suf] == b[b.len() - 1 - suf]
    {
        suf += 1;
    }
    FileDiff {
        file: file.to_string(),
        created,
        changed: before != after,
        line: pre + 1,
        removed: a[pre..a.len() - suf]
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        added: b[pre..b.len() - suf]
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
    }
}

fn check_targets(files: &[String]) -> Result<(), String> {
    for f in files {
        if !TARGETS.contains(&f.as_str()) {
            return Err(format!("Fichier non autorisé : {f}"));
        }
    }
    Ok(())
}

/// Aperçu de la synchronisation, sans rien écrire.
pub fn preview(project_dir: &Path, rules: &str, files: &[String]) -> Result<Vec<FileDiff>, String> {
    preview_with(project_dir, START, END, rules, files)
}

pub fn preview_with(
    project_dir: &Path,
    start: &str,
    end: &str,
    rules: &str,
    files: &[String],
) -> Result<Vec<FileDiff>, String> {
    check_targets(files)?;
    files
        .iter()
        .map(|f| {
            let path = project_dir.join(f);
            let created = !path.exists();
            let before = if created {
                String::new()
            } else {
                std::fs::read_to_string(&path).map_err(|e| format!("Lecture de {f} : {e}"))?
            };
            let after =
                apply_block_with(&before, start, end, rules).map_err(|e| format!("{f} : {e}"))?;
            // Règles vides et fichier absent : rien à créer.
            let created = created && !after.is_empty();
            Ok(diff_lines(f, created, &before, &after))
        })
        .collect()
}

/// Écrit les fichiers dont le contenu change. Renvoie les fichiers modifiés ou créés.
pub fn sync(project_dir: &Path, rules: &str, files: &[String]) -> Result<Vec<String>, String> {
    sync_with(project_dir, START, END, rules, files)
}

pub fn sync_with(
    project_dir: &Path,
    start: &str,
    end: &str,
    rules: &str,
    files: &[String],
) -> Result<Vec<String>, String> {
    check_targets(files)?;
    // Tout est calculé avant la première écriture : une erreur n'en laisse aucune à moitié faite.
    let mut plan = Vec::new();
    for f in files {
        let path = project_dir.join(f);
        let before = if path.exists() {
            std::fs::read_to_string(&path).map_err(|e| format!("Lecture de {f} : {e}"))?
        } else {
            String::new()
        };
        let after =
            apply_block_with(&before, start, end, rules).map_err(|e| format!("{f} : {e}"))?;
        if after != before && !(after.is_empty() && !path.exists()) {
            plan.push((f.clone(), path, after));
        }
    }
    let mut done = Vec::new();
    for (f, path, after) in plan {
        std::fs::write(&path, after).map_err(|e| format!("Écriture de {f} : {e}"))?;
        done.push(f);
    }
    Ok(done)
}

// ------------------------------------------------------------------ Commandes

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RulesInfo {
    pub text: String,
    pub path: String,
    /// Estimation (caractères / 4), pas un décompte exact.
    pub estimated_tokens: usize,
    /// Fichiers du dépôt qui contiennent déjà le bloc.
    pub synced: Vec<String>,
}

fn root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path().app_data_dir().map_err(|e| e.to_string())
}

fn project_dir(app: &tauri::AppHandle, project_id: i64) -> Result<PathBuf, String> {
    let db = app.state::<Db>();
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    crate::projects::list(&conn)?
        .into_iter()
        .find(|p| p.id == project_id)
        .map(|p| PathBuf::from(p.path))
        .ok_or_else(|| "Projet introuvable".to_string())
}

#[tauri::command]
pub async fn rules_get(app: tauri::AppHandle, project_id: i64) -> Result<RulesInfo, String> {
    crate::blocking(move || {
        let r = root(&app)?;
        let dir = project_dir(&app, project_id)?;
        let text = read(&r, project_id);
        let synced = TARGETS
            .iter()
            .filter(|f| {
                std::fs::read_to_string(dir.join(f))
                    .is_ok_and(|t| t.contains(START) && t.contains(END))
            })
            .map(|f| (*f).to_string())
            .collect();
        Ok(RulesInfo {
            estimated_tokens: estimate_tokens(&text),
            path: rules_path(&r, project_id).to_string_lossy().into_owned(),
            text,
            synced,
        })
    })
    .await
}

#[tauri::command]
pub async fn rules_save(
    app: tauri::AppHandle,
    project_id: i64,
    text: String,
) -> Result<(), String> {
    crate::blocking(move || {
        project_dir(&app, project_id)?;
        write(&root(&app)?, project_id, &text)
    })
    .await
}

#[tauri::command]
pub async fn rules_sync_preview(
    app: tauri::AppHandle,
    project_id: i64,
    files: Vec<String>,
) -> Result<Vec<FileDiff>, String> {
    crate::blocking(move || {
        let dir = project_dir(&app, project_id)?;
        preview(&dir, &read(&root(&app)?, project_id), &files)
    })
    .await
}

#[tauri::command]
pub async fn rules_sync(
    app: tauri::AppHandle,
    project_id: i64,
    files: Vec<String>,
) -> Result<Vec<String>, String> {
    crate::blocking(move || {
        let dir = project_dir(&app, project_id)?;
        sync(&dir, &read(&root(&app)?, project_id), &files)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: &str = "- Réponds en français\n- Pas de `any`";

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("psas-rules-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn insertion_dans_un_fichier_neuf_et_existant() {
        let neuf = apply_block("", R).unwrap();
        assert_eq!(neuf, format!("{START}\n{R}\n{END}\n"));
        let user = "# Mon projet\n\nTexte à moi.\n";
        let out = apply_block(user, R).unwrap();
        assert!(out.starts_with(user));
        assert_eq!(out, format!("{user}\n{START}\n{R}\n{END}\n"));
        // Fichier sans retour à la ligne final.
        let out = apply_block("sans fin", R).unwrap();
        assert!(out.starts_with("sans fin\n\n<!-- psas:rules:start -->"));
    }

    #[test]
    fn mise_a_jour_sans_toucher_au_reste() {
        let user = "avant\n\n";
        let apres = "\n\naprès\nfin";
        let v1 = format!(
            "{user}{}{apres}",
            apply_block("", "ancienne").unwrap().trim_end()
        );
        let v2 = apply_block(&v1, R).unwrap();
        assert!(v2.starts_with(user) && v2.ends_with(apres));
        assert!(v2.contains("- Pas de `any`") && !v2.contains("ancienne"));
        // Idempotent.
        assert_eq!(apply_block(&v2, R).unwrap(), v2);
    }

    #[test]
    fn suppression_du_bloc() {
        let user = "# Titre\n\nTexte.\n";
        let avec = apply_block(user, R).unwrap();
        assert_eq!(apply_block(&avec, "  \n").unwrap(), user);
        // Bloc au milieu : seul le bloc part.
        let milieu = format!("haut\n{START}\nx\n{END}\nbas\n");
        assert_eq!(apply_block(&milieu, "").unwrap(), "haut\nbas\n");
        // Pas de bloc, pas de règles : inchangé.
        assert_eq!(apply_block(user, "").unwrap(), user);
    }

    #[test]
    fn fins_de_ligne_crlf_et_lf() {
        let crlf = "# T\r\n\r\ntexte\r\n";
        let out = apply_block(crlf, R).unwrap();
        assert!(out.starts_with(crlf));
        assert!(
            !out.replace("\r\n", "").contains('\n'),
            "LF isolé dans un fichier CRLF"
        );
        assert!(out.contains(&format!(
            "{START}\r\n- Réponds en français\r\n- Pas de `any`\r\n{END}\r\n"
        )));
        // Mise à jour puis suppression conservent le CRLF et le contenu.
        let maj = apply_block(&out, "- une seule").unwrap();
        assert!(maj.starts_with(crlf) && !maj.replace("\r\n", "").contains('\n'));
        assert_eq!(apply_block(&maj, "").unwrap(), crlf);
        // Fichier LF : pas de CR introduit.
        assert!(!apply_block("a\nb\n", R).unwrap().contains('\r'));
        // Les règles écrites en CRLF dans rules.md sont normalisées.
        let mixed = apply_block("a\n", "l1\r\nl2").unwrap();
        assert!(!mixed.contains('\r'));
    }

    #[test]
    fn bloc_incomplet_refuse() {
        assert!(apply_block(&format!("a\n{START}\nb"), R).is_err());
        assert!(apply_block(&format!("a\n{END}\nb"), R).is_err());
    }

    #[test]
    fn apercu_et_synchronisation_sur_disque() {
        let d = tmp("sync");
        let user = "# Projet\r\nRègle perso : ne rien casser.\r\n";
        std::fs::write(d.join("CLAUDE.md"), user).unwrap();
        let files: Vec<String> = ["AGENTS.md", "CLAUDE.md", "GEMINI.md"]
            .map(String::from)
            .to_vec();
        let p = preview(&d, R, &files).unwrap();
        assert!(p[0].created && p[2].created && !p[1].created);
        assert!(p.iter().all(|x| x.changed));
        assert_eq!(p[1].removed, Vec::<String>::new());
        assert!(p[1].added.contains(&START.to_string()));
        assert_eq!(p[1].line, 3);
        // L'aperçu n'écrit rien.
        assert!(!d.join("AGENTS.md").exists());
        let done = sync(&d, R, &files).unwrap();
        assert_eq!(done.len(), 3);
        let c = std::fs::read_to_string(d.join("CLAUDE.md")).unwrap();
        assert!(c.starts_with(user) && c.contains(START));
        assert!(
            std::fs::read_to_string(d.join("AGENTS.md"))
                .unwrap()
                .starts_with(START)
        );
        // Deuxième synchronisation : plus rien à faire.
        assert!(sync(&d, R, &files).unwrap().is_empty());
        // Règles vidées : le bloc part, le texte reste, les fichiers créés deviennent vides.
        sync(&d, "", &["CLAUDE.md".to_string()]).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("CLAUDE.md")).unwrap(), user);
        assert!(sync(&d, R, &["x.md".to_string()]).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn regles_vides_ne_creent_pas_de_fichier() {
        let d = tmp("vide");
        let files = vec!["GEMINI.md".to_string()];
        assert!(sync(&d, "", &files).unwrap().is_empty());
        assert!(!d.join("GEMINI.md").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn regles_injectees_dans_les_consignes() {
        assert_eq!(with_rules("Base.", "  "), "Base.");
        assert_eq!(
            with_rules("Base.\n", "- a"),
            "Base.\n\nRègles du projet :\n- a"
        );
        assert_eq!(with_rules("", "- a"), "Règles du projet :\n- a");
        let long = "x".repeat(MAX_INJECTED + 50);
        assert!(with_rules("B", &long).ends_with("\n…"));
        assert_eq!(estimate_tokens("abcdefgh"), 2);
        assert_eq!(estimate_tokens(""), 0);
    }

    #[test]
    fn ajout_de_regle_sans_doublon() {
        let d = tmp("append");
        assert!(append_rule(&d, 5, "Teste  avant\ncommit").unwrap());
        assert!(!append_rule(&d, 5, "Teste avant commit").unwrap());
        assert!(append_rule(&d, 5, "Autre").unwrap());
        assert_eq!(read(&d, 5), "- Teste avant commit\n- Autre\n");
        let _ = std::fs::remove_dir_all(&d);
    }
}
