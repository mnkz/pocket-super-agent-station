//! Images jointes au chat de l'orchestrateur. Elles sont enregistrées dans le
//! dossier de données de l'instance (`attachments/<projet>/`), jamais dans le
//! dépôt ; l'orchestrateur reçoit leurs chemins absolus (une CLI lit une image
//! à partir de son chemin, sans coût tant qu'elle ne l'ouvre pas).

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Images au plus par message.
pub const MAX_IMAGES: usize = 5;
/// Taille maximale d'une image, en octets.
pub const MAX_BYTES: usize = 10 * 1024 * 1024;
/// Les pièces jointes plus vieilles sont supprimées.
pub const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);

/// Décode du base64 standard (avec ou sans préfixe `data:…;base64,`).
pub fn decode_base64(s: &str) -> Result<Vec<u8>, String> {
    let s = s.split_once(";base64,").map_or(s, |(_, rest)| rest);
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\r' | b'\n' | b' ' => continue,
            _ => return Err("Image illisible (base64 invalide)".into()),
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

/// Extension d'après les premiers octets : png, jpg, webp ou gif ; sinon refus.
pub fn image_ext(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("png")
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("webp")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("gif")
    } else {
        None
    }
}

pub fn project_dir(data: &Path, project_id: i64) -> PathBuf {
    data.join("attachments").join(project_id.to_string())
}

/// Valide toutes les images (nombre, taille, format) puis les enregistre ;
/// rien n'est écrit si une seule est refusée. Renvoie les chemins absolus.
pub fn save_all(data: &Path, project_id: i64, images: &[Vec<u8>]) -> Result<Vec<PathBuf>, String> {
    if images.len() > MAX_IMAGES {
        return Err(format!("Trop d'images (max {MAX_IMAGES} par message)"));
    }
    let mut exts = Vec::new();
    for (i, b) in images.iter().enumerate() {
        if b.len() > MAX_BYTES {
            return Err(format!(
                "Image {} trop lourde (max {} Mo)",
                i + 1,
                MAX_BYTES / 1024 / 1024
            ));
        }
        exts.push(image_ext(b).ok_or_else(|| {
            format!(
                "Image {} : format non accepté (png, jpg, webp ou gif)",
                i + 1
            )
        })?);
    }
    if images.is_empty() {
        return Ok(Vec::new());
    }
    let dir = project_dir(data, project_id);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Dossier des images : {e}"))?;
    let stamp = crate::usage::ingest::now_ms();
    let mut out = Vec::new();
    for (i, (b, ext)) in images.iter().zip(exts).enumerate() {
        let path = dir.join(format!("{stamp}-{}.{ext}", i + 1));
        std::fs::write(&path, b).map_err(|e| format!("Écriture de l'image : {e}"))?;
        out.push(path.canonicalize().map(|p| plain(&p)).unwrap_or(path));
    }
    Ok(out)
}

fn plain(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

/// Message envoyé à la session : le texte (sur une ligne), puis les chemins.
pub fn compose(text: &str, paths: &[PathBuf]) -> String {
    let mut out = text.replace(['\r', '\n'], " ").trim().to_string();
    for p in paths {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&format!("Image jointe : \"{}\"", p.display()));
    }
    out
}

/// `compose` seulement s'il y a des images (sinon le texte tel quel).
pub fn compose_if(text: &str, paths: &[PathBuf]) -> String {
    if paths.is_empty() {
        text.to_string()
    } else {
        compose(text, paths)
    }
}

/// Chemin d'une pièce jointe lisible par l'interface : un fichier image sous
/// `attachments/<projet>/`, rien d'autre.
pub fn check(data: &Path, project_id: i64, path: &Path) -> Result<PathBuf, String> {
    let root = project_dir(data, project_id)
        .canonicalize()
        .map_err(|_| "Image introuvable".to_string())?;
    let canon = path
        .canonicalize()
        .map_err(|_| "Image introuvable".to_string())?;
    let ok_ext = canon
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e, "png" | "jpg" | "webp" | "gif"));
    if !canon.starts_with(&root) || !canon.is_file() || !ok_ext {
        return Err("Image hors des pièces jointes".into());
    }
    Ok(canon)
}

/// Supprime les pièces jointes plus vieilles que `max_age` ; renvoie leur nombre.
pub fn purge_old(root: &Path, max_age: Duration, now: SystemTime) -> usize {
    let mut n = 0;
    let Ok(projects) = std::fs::read_dir(root) else {
        return 0;
    };
    for p in projects.flatten() {
        let Ok(files) = std::fs::read_dir(p.path()) else {
            continue;
        };
        for f in files.flatten() {
            let old = f
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age > max_age);
            if old && f.path().is_file() && std::fs::remove_file(f.path()).is_ok() {
                n += 1;
            }
        }
    }
    n
}

/// Image d'un message du chat, en URL `data:` pour l'afficher (miniature, agrandissement).
#[tauri::command]
pub async fn attachment_data(
    app: tauri::AppHandle,
    project_id: i64,
    path: String,
) -> Result<String, String> {
    use tauri::Manager;
    crate::blocking(move || {
        let data = app.path().app_data_dir().map_err(|e| e.to_string())?;
        let file = check(&data, project_id, Path::new(&path))?;
        let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
        let mime = match image_ext(&bytes) {
            Some("png") => "image/png",
            Some("jpg") => "image/jpeg",
            Some("webp") => "image/webp",
            Some("gif") => "image/gif",
            _ => return Err("Format non accepté".to_string()),
        };
        Ok(format!("data:{mime};base64,{}", encode_base64(&bytes)))
    })
    .await
}

fn encode_base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: [u8; 12] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("psas-att-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn formats_acceptes_et_refuses() {
        assert_eq!(image_ext(&PNG), Some("png"));
        assert_eq!(image_ext(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
        assert_eq!(image_ext(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(image_ext(b"GIF89a.."), Some("gif"));
        assert_eq!(image_ext(b"MZ\x90\0exe"), None);
        assert_eq!(image_ext(b"<svg xmlns"), None);
        assert_eq!(image_ext(&[]), None);
    }

    #[test]
    fn plafonds_nombre_et_taille_sans_rien_ecrire() {
        let d = tmp("caps");
        let six = vec![PNG.to_vec(); MAX_IMAGES + 1];
        assert!(save_all(&d, 1, &six).unwrap_err().contains("Trop"));
        let mut big = PNG.to_vec();
        big.resize(MAX_BYTES + 1, 0);
        assert!(save_all(&d, 1, &[big]).unwrap_err().contains("lourde"));
        // Une image refusée annule tout le lot.
        let e = save_all(&d, 1, &[PNG.to_vec(), b"MZ".to_vec()]).unwrap_err();
        assert!(e.contains("Image 2"), "{e}");
        assert!(!d.exists());
        // Exactement au plafond : accepté.
        let mut ok = PNG.to_vec();
        ok.resize(MAX_BYTES, 0);
        assert_eq!(save_all(&d, 1, &[ok]).unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn chemin_sous_attachments_du_projet_et_message_envoye() {
        let d = tmp("path");
        let paths = save_all(&d, 7, &[PNG.to_vec(), PNG.to_vec()]).unwrap();
        for p in &paths {
            assert!(p.is_absolute());
            let s = p.to_string_lossy().replace('\\', "/");
            assert!(s.contains("/attachments/7/"), "{s}");
            assert!(s.ends_with(".png"));
            assert!(check(&d, 7, p).is_ok());
            // Un autre projet ne lit pas ces images.
            assert!(check(&d, 8, p).is_err());
        }
        let msg = compose("Regarde ça\nmerci", &paths);
        assert!(!msg.contains('\n'));
        assert!(msg.starts_with("Regarde ça merci Image jointe : \""));
        assert_eq!(msg.matches("Image jointe").count(), 2);
        assert!(msg.contains(&paths[1].display().to_string()));
        // Images seules : pas d'espace en tête.
        assert!(compose("", &paths[..1]).starts_with("Image jointe"));
        // Hors du dossier : refusé (autre fichier, parent).
        let other = d.join("autre.png");
        std::fs::write(&other, PNG).unwrap();
        assert!(check(&d, 7, &other).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn base64_aller_retour_et_prefixe() {
        for data in [&b""[..], b"a", b"ab", b"abc", &PNG[..]] {
            let enc = encode_base64(data);
            assert_eq!(decode_base64(&enc).unwrap(), data);
            assert_eq!(
                decode_base64(&format!("data:image/png;base64,{enc}")).unwrap(),
                data
            );
        }
        assert!(decode_base64("é!").is_err());
    }

    #[test]
    fn menage_des_pieces_jointes_de_plus_de_30_jours() {
        let d = tmp("purge");
        let paths = save_all(&d, 1, &[PNG.to_vec()]).unwrap();
        let root = d.join("attachments");
        // Récent : conservé.
        assert_eq!(purge_old(&root, MAX_AGE, SystemTime::now()), 0);
        assert!(paths[0].exists());
        // 31 jours plus tard : supprimé.
        let later = SystemTime::now() + MAX_AGE + Duration::from_secs(24 * 3600);
        assert_eq!(purge_old(&root, MAX_AGE, later), 1);
        assert!(!paths[0].exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
