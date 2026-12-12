//! Déduplication des caches lourds (M13.1) : les fichiers identiques des
//! dossiers gérés par l'app deviennent des liens physiques (hardlinks).
//!
//! Périmètre strict : `<app_data>/shared`, `<app_data>/stations/*/cache` et
//! les `node_modules` / `.venv` des worktrees `<app_data>/worktrees/*/*`.
//! Jamais les dépôts de l'utilisateur ni les vrais `~/.cache`. Même volume
//! uniquement, liens symboliques et jonctions ignorés, fichiers déjà liés
//! (même identifiant de fichier) comptés une seule fois.
//!
//! Seuls les liens physiques sont utilisés (pas de copie en bloc ReFS). Les
//! fichiers liés passent en lecture seule : une écriture en place échoue au
//! lieu de corrompre les autres copies. Un journal permet d'annuler.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::Metadata;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// Seuil par défaut : 1 Mo.
pub const DEFAULT_MIN_BYTES: u64 = 1024 * 1024;
const TOP: usize = 20;
const JOURNAL: &str = "dedup-journal.json";

/// Groupe de fichiers de contenu identique.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub size: u64,
    pub hash: String,
    /// Chemins, le premier est la copie canonique.
    pub paths: Vec<String>,
    /// Octets récupérables si tous les doublons deviennent des liens.
    pub reclaimable: u64,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub min_bytes: u64,
    pub files_scanned: u64,
    pub group_count: u64,
    pub reclaimable_bytes: u64,
    /// Les 20 groupes qui rapportent le plus.
    pub top: Vec<Group>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyResult {
    pub linked: u64,
    pub freed_bytes: u64,
    pub skipped: u64,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoResult {
    pub restored: u64,
    pub copied_bytes: u64,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    path: String,
    canonical: String,
    size: u64,
    /// Attribut lecture seule du doublon avant le lien.
    dup_readonly: bool,
    /// Attribut lecture seule de la copie canonique avant le premier lien.
    canon_readonly: bool,
}

// ---------- identité de fichier ----------

/// (volume, identifiant) d'un fichier ouvert.
fn file_id(path: &Path) -> Option<(u64, u64)> {
    let f = std::fs::File::open(path).ok()?;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        // SAFETY: structure de sortie initialisée à zéro, handle valide le temps de l'appel.
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        let ok = unsafe { GetFileInformationByHandle(f.as_raw_handle() as _, &mut info) };
        if ok == 0 {
            return None;
        }
        let idx = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
        Some((u64::from(info.dwVolumeSerialNumber), idx))
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = f.metadata().ok()?;
        Some((m.dev(), m.ino()))
    }
}

fn is_link(m: &Metadata) -> bool {
    if m.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    false
}

fn hash_file(path: &Path) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(h.finalize().to_hex().to_string())
}

// ---------- périmètre ----------

fn is_cache_dir_name(n: &std::ffi::OsStr) -> bool {
    n == "node_modules" || n == ".venv"
}

/// `canon` (déjà canonique) est un fichier du périmètre sous `base` (canonique).
pub fn in_scope(base: &Path, canon: &Path) -> bool {
    let Ok(rel) = canon.strip_prefix(base) else {
        return false;
    };
    let parts: Vec<&std::ffi::OsStr> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n),
            _ => None,
        })
        .collect();
    if parts.len() != rel.components().count() {
        return false;
    }
    match parts.first().and_then(|p| p.to_str()) {
        Some("shared") => parts.len() > 1,
        Some("stations") => parts.len() > 3 && parts[2] == "cache",
        Some("worktrees") => {
            parts.len() > 4
                && parts[3..parts.len() - 1]
                    .iter()
                    .any(|p| is_cache_dir_name(p))
        }
        _ => false,
    }
}

fn real_subdirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    rd.flatten()
        .filter(|e| e.metadata().is_ok_and(|m| m.is_dir() && !is_link(&m)))
        .map(|e| e.path())
        .collect()
}

/// Dossiers à parcourir (non canoniques, sous `base`).
fn scan_roots(base: &Path) -> Vec<PathBuf> {
    let mut out = vec![base.join("shared")];
    for st in real_subdirs(&base.join("stations")) {
        out.push(st.join("cache"));
    }
    for proj in real_subdirs(&base.join("worktrees")) {
        for wt in real_subdirs(&proj) {
            let mut stack = vec![wt];
            while let Some(dir) = stack.pop() {
                for sub in real_subdirs(&dir) {
                    match sub.file_name() {
                        Some(n) if n == ".git" => {}
                        Some(n) if is_cache_dir_name(n) => out.push(sub),
                        _ => stack.push(sub),
                    }
                }
            }
        }
    }
    out
}

struct Cand {
    path: PathBuf,
    size: u64,
    id: (u64, u64),
}

/// Fichiers réguliers ≥ `min` du périmètre, hors liens symboliques.
fn collect(base: &Path, min: u64) -> (Vec<Cand>, u64) {
    let mut cands = Vec::new();
    let mut scanned = 0u64;
    for root in scan_roots(base) {
        let Ok(root) = root.canonicalize() else {
            continue;
        };
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in rd.flatten() {
                let Ok(m) = e.metadata() else {
                    continue;
                };
                if is_link(&m) {
                    continue;
                }
                let p = e.path();
                if m.is_dir() {
                    stack.push(p);
                } else if m.is_file() {
                    scanned += 1;
                    if m.len() >= min.max(1)
                        && in_scope(base, &p)
                        && let Some(id) = file_id(&p)
                    {
                        cands.push(Cand {
                            path: p,
                            size: m.len(),
                            id,
                        });
                    }
                }
            }
        }
    }
    cands.sort_by(|a, b| a.path.cmp(&b.path));
    cands.dedup_by(|a, b| a.path == b.path);
    (cands, scanned)
}

/// Analyse à blanc : groupes de contenu identique (taille puis hash).
fn analyse(base: &Path, min: u64) -> (Vec<Group>, u64) {
    let (cands, scanned) = collect(base, min);
    // Même volume et même taille, sinon inutile de hasher.
    let mut by_size: HashMap<(u64, u64), Vec<Cand>> = HashMap::new();
    for c in cands {
        by_size.entry((c.id.0, c.size)).or_default().push(c);
    }
    let mut groups = Vec::new();
    for ((_, size), list) in by_size {
        let mut ids: Vec<(u64, u64)> = list.iter().map(|c| c.id).collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.len() < 2 {
            continue;
        }
        let mut by_hash: HashMap<String, Vec<Cand>> = HashMap::new();
        for c in list {
            if let Some(h) = hash_file(&c.path) {
                by_hash.entry(h).or_default().push(c);
            }
        }
        for (hash, mut members) in by_hash {
            let mut ids: Vec<(u64, u64)> = members.iter().map(|c| c.id).collect();
            ids.sort_unstable();
            ids.dedup();
            if ids.len() < 2 {
                continue;
            }
            members.sort_by(|a, b| a.path.cmp(&b.path));
            groups.push(Group {
                size,
                hash,
                paths: members
                    .iter()
                    .map(|c| c.path.to_string_lossy().into_owned())
                    .collect(),
                reclaimable: size * (ids.len() as u64 - 1),
            });
        }
    }
    groups.sort_by(|a, b| {
        b.reclaimable
            .cmp(&a.reclaimable)
            .then(a.paths.cmp(&b.paths))
    });
    (groups, scanned)
}

pub fn scan(base: &Path, min: u64) -> Result<Report, String> {
    let base = base.canonicalize().map_err(|e| e.to_string())?;
    let (groups, scanned) = analyse(&base, min);
    Ok(Report {
        min_bytes: min,
        files_scanned: scanned,
        group_count: groups.len() as u64,
        reclaimable_bytes: groups.iter().map(|g| g.reclaimable).sum(),
        top: groups
            .into_iter()
            .take(TOP)
            .map(|mut g| {
                // Affichage : sans le préfixe `\\?\` des chemins canoniques Windows.
                for p in &mut g.paths {
                    if let Some(r) = p.strip_prefix(r"\\?\") {
                        *p = r.to_string();
                    }
                }
                g
            })
            .collect(),
    })
}

// ---------- application ----------

fn tmp_name(path: &Path) -> PathBuf {
    let n = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    path.with_file_name(format!(".psas-dedup-{}-{n}.tmp", std::process::id()))
}

fn set_ro(path: &Path, ro: bool) -> std::io::Result<()> {
    let mut p = std::fs::metadata(path)?.permissions();
    if p.readonly() == ro {
        return Ok(());
    }
    #[allow(clippy::permissions_set_readonly_false)]
    p.set_readonly(ro);
    std::fs::set_permissions(path, p)
}

fn is_ro(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly())
}

fn load_journal(path: &Path) -> Vec<Entry> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_journal(path: &Path, entries: &[Entry]) -> Result<(), String> {
    if entries.is_empty() {
        let _ = std::fs::remove_file(path);
        return Ok(());
    }
    let s = serde_json::to_string_pretty(entries).map_err(|e| e.to_string())?;
    std::fs::write(path, s).map_err(|e| e.to_string())
}

/// Remplace un doublon par un lien vers `canon` (fichier temporaire + rename).
fn link_one(dup: &Path, canon: &Path) -> Result<(), String> {
    let tmp = tmp_name(dup);
    let _ = std::fs::remove_file(&tmp);
    std::fs::hard_link(canon, &tmp).map_err(|e| format!("lien impossible : {e}"))?;
    // Le doublon peut être en lecture seule : on lève l'attribut le temps du remplacement.
    let was_ro = is_ro(dup);
    if was_ro {
        let _ = set_ro(dup, false);
    }
    let res = std::fs::rename(&tmp, dup);
    if let Err(e) = res {
        let _ = std::fs::remove_file(&tmp);
        if was_ro {
            let _ = set_ro(dup, true);
        }
        return Err(format!("remplacement impossible : {e}"));
    }
    Ok(())
}

/// Applique les groupes. Chaque doublon est revérifié (périmètre, taille,
/// identifiant, hash) juste avant d'être remplacé.
pub fn apply_groups(base: &Path, groups: &[Group], journal: &Path) -> Result<ApplyResult, String> {
    let base = base.canonicalize().map_err(|e| e.to_string())?;
    let mut res = ApplyResult::default();
    let mut entries = load_journal(journal);
    for g in groups {
        let Some(first) = g.paths.first() else {
            continue;
        };
        let canon = PathBuf::from(first);
        let canon_ok = canon
            .canonicalize()
            .ok()
            .filter(|c| *c == canon && in_scope(&base, c))
            .filter(|c| std::fs::symlink_metadata(c).is_ok_and(|m| m.is_file() && !is_link(&m)));
        let Some(canon) = canon_ok else {
            res.errors
                .push(format!("{first} : hors périmètre ou introuvable"));
            res.skipped += g.paths.len() as u64 - 1;
            continue;
        };
        if hash_file(&canon).as_deref() != Some(g.hash.as_str()) {
            res.errors
                .push(format!("{first} : modifié depuis l'analyse"));
            res.skipped += g.paths.len() as u64 - 1;
            continue;
        }
        let Some(canon_id) = file_id(&canon) else {
            res.skipped += g.paths.len() as u64 - 1;
            continue;
        };
        let canon_ro_before = is_ro(&canon);
        for p in &g.paths[1..] {
            let dup = PathBuf::from(p);
            let verdict = (|| -> Result<Option<bool>, String> {
                let c = dup.canonicalize().map_err(|_| "introuvable".to_string())?;
                if c != dup || !in_scope(&base, &c) {
                    return Err("hors périmètre".into());
                }
                let m = std::fs::symlink_metadata(&c).map_err(|e| e.to_string())?;
                if !m.is_file() || is_link(&m) {
                    return Err("pas un fichier régulier".into());
                }
                let id = file_id(&c).ok_or("verrouillé ou illisible")?;
                if id == canon_id {
                    return Ok(None); // déjà lié
                }
                if id.0 != canon_id.0 {
                    return Err("autre volume".into());
                }
                if m.len() != g.size {
                    return Err("modifié depuis l'analyse".into());
                }
                if hash_file(&c).as_deref() != Some(g.hash.as_str()) {
                    return Err("modifié depuis l'analyse".into());
                }
                Ok(Some(m.permissions().readonly()))
            })();
            match verdict {
                Ok(None) => {}
                Ok(Some(dup_ro)) => match link_one(&dup, &canon) {
                    Ok(()) => {
                        res.linked += 1;
                        res.freed_bytes += g.size;
                        entries.push(Entry {
                            path: p.clone(),
                            canonical: canon.to_string_lossy().into_owned(),
                            size: g.size,
                            dup_readonly: dup_ro,
                            canon_readonly: canon_ro_before,
                        });
                        // Journal écrit au fur et à mesure : un arrêt brutal reste annulable.
                        save_journal(journal, &entries)?;
                    }
                    Err(e) => {
                        res.skipped += 1;
                        res.errors.push(format!("{p} : {e}"));
                    }
                },
                Err(e) => {
                    res.skipped += 1;
                    res.errors.push(format!("{p} : {e}"));
                }
            }
        }
        if entries.iter().any(|e| Path::new(&e.canonical) == canon)
            && let Err(e) = set_ro(&canon, true)
        {
            res.errors.push(format!("{} : {e}", canon.display()));
        }
    }
    Ok(res)
}

/// Nombre de liens journalisés et octets récupérés.
pub fn journal_stats(journal: &Path) -> (u64, u64) {
    let e = load_journal(journal);
    (e.len() as u64, e.iter().map(|x| x.size).sum())
}

/// Recopie chaque fichier lié : les copies redeviennent indépendantes.
pub fn undo(base: &Path, journal: &Path) -> Result<UndoResult, String> {
    let base = base.canonicalize().map_err(|e| e.to_string())?;
    let entries = load_journal(journal);
    let mut res = UndoResult::default();
    let mut remaining: Vec<Entry> = Vec::new();
    let mut canon_flags: Vec<(PathBuf, bool)> = Vec::new();
    for e in entries {
        let path = PathBuf::from(&e.path);
        let canon = PathBuf::from(&e.canonical);
        let step = (|| -> Result<bool, String> {
            let (Ok(cp), Ok(cc)) = (path.canonicalize(), canon.canonicalize()) else {
                return Ok(false); // fichier disparu : rien à restaurer
            };
            if cp != path || !in_scope(&base, &cp) || !in_scope(&base, &cc) {
                return Err("hors périmètre".into());
            }
            let m = std::fs::symlink_metadata(&cp).map_err(|x| x.to_string())?;
            if !m.is_file() || is_link(&m) {
                return Ok(false);
            }
            match (file_id(&cp), file_id(&cc)) {
                (Some(a), Some(b)) if a == b => {}
                _ => return Ok(false), // déjà indépendant ou remplacé par l'utilisateur
            }
            let tmp = tmp_name(&cp);
            let _ = std::fs::remove_file(&tmp);
            std::fs::copy(&cc, &tmp).map_err(|x| format!("copie impossible : {x}"))?;
            let _ = set_ro(&tmp, e.dup_readonly);
            // L'attribut est partagé par tous les liens : on le lève le temps du rename.
            let _ = set_ro(&cp, false);
            let r = std::fs::rename(&tmp, &cp);
            let _ = set_ro(&cc, true);
            if let Err(x) = r {
                let _ = set_ro(&tmp, false);
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("remplacement impossible : {x}"));
            }
            Ok(true)
        })();
        match step {
            Ok(done) => {
                if done {
                    res.restored += 1;
                    res.copied_bytes += e.size;
                }
                canon_flags.push((canon, e.canon_readonly));
            }
            Err(msg) => {
                res.errors.push(format!("{} : {msg}", e.path));
                remaining.push(e);
            }
        }
    }
    // Plus aucun lien en attente vers cette copie : on rend son attribut d'origine.
    for (canon, ro) in canon_flags {
        if !remaining.iter().any(|e| Path::new(&e.canonical) == canon) {
            let _ = set_ro(&canon, ro);
        }
    }
    save_journal(journal, &remaining)?;
    Ok(res)
}

pub fn journal_path(base: &Path) -> PathBuf {
    base.join(JOURNAL)
}

// ---------- commandes ----------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalInfo {
    pub links: u64,
    pub bytes: u64,
}

fn root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    use tauri::Manager;
    app.path().app_data_dir().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn dedup_scan(app: tauri::AppHandle, min_bytes: Option<u64>) -> Result<Report, String> {
    crate::blocking(move || scan(&root(&app)?, min_bytes.unwrap_or(DEFAULT_MIN_BYTES))).await
}

#[tauri::command]
pub async fn dedup_apply(
    app: tauri::AppHandle,
    min_bytes: Option<u64>,
) -> Result<ApplyResult, String> {
    crate::blocking(move || {
        let base = root(&app)?;
        let canon = base.canonicalize().map_err(|e| e.to_string())?;
        let (groups, _) = analyse(&canon, min_bytes.unwrap_or(DEFAULT_MIN_BYTES));
        apply_groups(&base, &groups, &journal_path(&base))
    })
    .await
}

#[tauri::command]
pub async fn dedup_undo(app: tauri::AppHandle) -> Result<UndoResult, String> {
    crate::blocking(move || {
        let base = root(&app)?;
        undo(&base, &journal_path(&base))
    })
    .await
}

#[tauri::command]
pub async fn dedup_journal(app: tauri::AppHandle) -> Result<JournalInfo, String> {
    crate::blocking(move || {
        let (links, bytes) = journal_stats(&journal_path(&root(&app)?));
        Ok(JournalInfo { links, bytes })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("psas-dedup-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    fn put(p: &Path, byte: u8, n: usize) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, vec![byte; n]).unwrap();
    }

    const MB: usize = 1024 * 1024;

    fn cleanup(d: &Path) {
        fn unlock(p: &Path) {
            if let Ok(rd) = fs::read_dir(p) {
                for e in rd.flatten() {
                    let path = e.path();
                    if path.is_dir() {
                        unlock(&path);
                    } else {
                        let _ = set_ro(&path, false);
                    }
                }
            }
        }
        unlock(d);
        let _ = fs::remove_dir_all(d);
    }

    fn setup(name: &str) -> PathBuf {
        let root = tmp(name);
        put(&root.join("stations/1/cache/hf/model.bin"), 7, 2 * MB);
        put(&root.join("stations/2/cache/hf/model.bin"), 7, 2 * MB);
        put(&root.join("shared/pip/wheel.whl"), 9, MB + 5);
        put(&root.join("worktrees/1/a/node_modules/x/big.js"), 9, MB + 5);
        // Même taille, contenu différent ; fichier trop petit ; hors cache.
        put(&root.join("shared/other.bin"), 8, 2 * MB);
        put(&root.join("stations/1/cache/small"), 7, 100);
        put(&root.join("stations/1/data/model.bin"), 7, 2 * MB);
        put(&root.join("worktrees/1/a/src/model.bin"), 7, 2 * MB);
        root
    }

    #[test]
    fn detecte_les_doublons_dans_le_perimetre() {
        let root = setup("scan");
        let r = scan(&root, DEFAULT_MIN_BYTES).unwrap();
        assert_eq!(r.group_count, 2, "{r:?}");
        assert_eq!(r.reclaimable_bytes, 2 * MB as u64 + MB as u64 + 5);
        assert_eq!(r.top[0].size, 2 * MB as u64);
        assert!(
            r.top
                .iter()
                .flat_map(|g| &g.paths)
                .all(|p| !p.contains("data") && !p.contains("src"))
        );
        // Rien n'a été modifié par l'analyse.
        assert!(!is_ro(&root.join("stations/1/cache/hf/model.bin")));
        cleanup(&root);
    }

    #[test]
    fn lie_garde_le_contenu_et_met_en_lecture_seule() {
        let root = setup("apply");
        let journal = journal_path(&root);
        let (groups, _) = analyse(&root, DEFAULT_MIN_BYTES);
        let res = apply_groups(&root, &groups, &journal).unwrap();
        assert_eq!(res.linked, 2, "{res:?}");
        assert_eq!(res.freed_bytes, 2 * MB as u64 + MB as u64 + 5);
        let a = root.join("stations/1/cache/hf/model.bin");
        let b = root.join("stations/2/cache/hf/model.bin");
        assert_eq!(file_id(&a), file_id(&b));
        assert_eq!(fs::read(&a).unwrap(), vec![7u8; 2 * MB]);
        assert_eq!(fs::read(&b).unwrap(), vec![7u8; 2 * MB]);
        assert!(is_ro(&a) && is_ro(&b));
        assert!(fs::OpenOptions::new().write(true).open(&b).is_err());
        // Les autres fichiers sont intacts.
        assert_eq!(
            fs::read(root.join("shared/other.bin")).unwrap(),
            vec![8u8; 2 * MB]
        );
        assert!(!is_ro(&root.join("stations/1/data/model.bin")));
        // Ce qui est déjà lié n'est plus proposé.
        assert_eq!(scan(&root, DEFAULT_MIN_BYTES).unwrap().group_count, 0);
        assert_eq!(journal_stats(&journal).0, 2);
        cleanup(&root);
    }

    #[test]
    fn annule_en_recopiant() {
        let root = setup("undo");
        let journal = journal_path(&root);
        let (groups, _) = analyse(&root, DEFAULT_MIN_BYTES);
        apply_groups(&root, &groups, &journal).unwrap();
        let u = undo(&root, &journal).unwrap();
        assert_eq!(u.restored, 2, "{u:?}");
        let a = root.join("stations/1/cache/hf/model.bin");
        let b = root.join("stations/2/cache/hf/model.bin");
        assert_ne!(file_id(&a), file_id(&b));
        assert_eq!(fs::read(&a).unwrap(), fs::read(&b).unwrap());
        assert!(!is_ro(&a) && !is_ro(&b));
        assert!(!journal.exists());
        assert_eq!(scan(&root, DEFAULT_MIN_BYTES).unwrap().group_count, 2);
        cleanup(&root);
    }

    #[test]
    fn refuse_hors_perimetre() {
        let root = setup("scope");
        let outside = tmp("scope-out");
        put(&outside.join("a.bin"), 3, 2 * MB);
        put(&outside.join("b.bin"), 3, 2 * MB);
        let h = hash_file(&outside.join("a.bin")).unwrap();
        let mk = |paths: Vec<PathBuf>| Group {
            size: 2 * MB as u64,
            hash: h.clone(),
            paths: paths
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
            reclaimable: 2 * MB as u64,
        };
        let journal = journal_path(&root);
        // Tout hors périmètre.
        let r = apply_groups(
            &root,
            &[mk(vec![outside.join("a.bin"), outside.join("b.bin")])],
            &journal,
        )
        .unwrap();
        assert_eq!(r.linked, 0);
        // Canonique dans le périmètre mais doublon dehors, ou dans `data`.
        put(&root.join("shared/c.bin"), 3, 2 * MB);
        let r = apply_groups(
            &root,
            &[mk(vec![
                root.join("shared/c.bin"),
                outside.join("b.bin"),
                root.join("stations/1/data/model.bin"),
                root.join("shared/../../x"),
            ])],
            &journal,
        )
        .unwrap();
        assert_eq!(r.linked, 0, "{r:?}");
        assert_ne!(
            file_id(&outside.join("a.bin")),
            file_id(&outside.join("b.bin"))
        );
        assert!(!is_ro(&outside.join("b.bin")));
        assert!(!in_scope(&root, &root.join("worktrees/1/a/src/model.bin")));
        assert!(in_scope(
            &root,
            &root.join("worktrees/1/a/node_modules/x/big.js")
        ));
        cleanup(&root);
        cleanup(&outside);
    }

    #[test]
    fn fichier_modifie_entre_analyse_et_application() {
        let root = setup("race");
        let journal = journal_path(&root);
        let (groups, _) = analyse(&root, DEFAULT_MIN_BYTES);
        // Même taille, contenu changé après l'analyse.
        let b = root.join("stations/2/cache/hf/model.bin");
        put(&b, 5, 2 * MB);
        let r = apply_groups(&root, &groups, &journal).unwrap();
        assert_eq!(r.linked, 1, "seul l'autre groupe est lié : {r:?}");
        assert_eq!(fs::read(&b).unwrap(), vec![5u8; 2 * MB]);
        assert_ne!(
            file_id(&b),
            file_id(&root.join("stations/1/cache/hf/model.bin"))
        );
        // Canonique modifié : tout le groupe est ignoré.
        let root2 = setup("race2");
        let (groups2, _) = analyse(&root2, DEFAULT_MIN_BYTES);
        put(&root2.join("shared/pip/wheel.whl"), 1, MB + 5);
        put(
            &root2.join("worktrees/1/a/node_modules/x/big.js"),
            1,
            MB + 5,
        );
        let r2 = apply_groups(&root2, &groups2, &journal_path(&root2)).unwrap();
        assert_eq!(r2.linked, 1, "{r2:?}");
        cleanup(&root);
        cleanup(&root2);
    }

    #[test]
    fn ignore_les_liens_symboliques_et_jonctions() {
        let root = setup("junction");
        let out = tmp("junction-out");
        put(&out.join("big.bin"), 7, 2 * MB);
        #[cfg(windows)]
        let linked = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(root.join("shared/lnk"))
            .arg(&out)
            .output()
            .is_ok_and(|o| o.status.success());
        #[cfg(not(windows))]
        let linked = std::os::unix::fs::symlink(&out, root.join("shared/lnk")).is_ok();
        let r = scan(&root, DEFAULT_MIN_BYTES).unwrap();
        if linked {
            assert!(
                r.top
                    .iter()
                    .flat_map(|g| &g.paths)
                    .all(|p| !p.contains("lnk"))
            );
            #[cfg(windows)]
            let _ = fs::remove_dir(root.join("shared/lnk"));
        }
        cleanup(&root);
        cleanup(&out);
    }
}
