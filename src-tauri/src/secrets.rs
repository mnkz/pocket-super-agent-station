//! Coffre de secrets (M10.1) : les valeurs vivent dans le Gestionnaire
//! d'identifiants du système, la base ne garde que le nom et la portée.
//! Les secrets sont injectés dans l'environnement des terminaux au lancement
//! (jamais écrits dans un fichier) et masqués dans leur sortie.

use rusqlite::{Connection, params};
use serde::Serialize;
use tauri::Manager;

/// Longueur minimale d'une valeur : en dessous, le masquage noierait la sortie.
pub const MIN_LEN: usize = 4;
const MASK: &str = "••••";

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

// ---------------------------------------------------------------------------
// Stockage des valeurs

pub trait Store: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    fn delete(&self, key: &str) -> Result<(), String>;
}

/// Gestionnaire d'identifiants Windows (autre plateforme : indisponible).
pub struct KeyringStore {
    pub service: String,
}

#[cfg(windows)]
impl KeyringStore {
    fn entry(&self, key: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(&self.service, key).map_err(|e| format!("Coffre de secrets : {e}"))
    }
}

#[cfg(windows)]
impl Store for KeyringStore {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        match self.entry(key)?.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(format!("Coffre de secrets : {e}")),
        }
    }
    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.entry(key)?
            .set_password(value)
            .map_err(|e| format!("Coffre de secrets : {e}"))
    }
    fn delete(&self, key: &str) -> Result<(), String> {
        match self.entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(format!("Coffre de secrets : {e}")),
        }
    }
}

#[cfg(not(windows))]
impl Store for KeyringStore {
    fn get(&self, _: &str) -> Result<Option<String>, String> {
        Err("Coffre de secrets : disponible sous Windows seulement".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<(), String> {
        self.get("").map(|_| ())
    }
    fn delete(&self, _: &str) -> Result<(), String> {
        self.get("").map(|_| ())
    }
}

/// Nom de service : `psas`, ou `psas-<instance>` pour une instance de debug
/// (`PSAS_INSTANCE`), afin que deux instances ne partagent pas leurs secrets.
pub fn service_name() -> String {
    if cfg!(debug_assertions)
        && let Some(n) = std::env::var("PSAS_INSTANCE")
            .ok()
            .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric()))
    {
        return format!("psas-{n}");
    }
    "psas".to_string()
}

pub fn default_store() -> KeyringStore {
    KeyringStore {
        service: service_name(),
    }
}

/// Coffre en mémoire (tests).
#[cfg(test)]
#[derive(Default)]
pub struct MemStore(pub std::sync::Mutex<std::collections::HashMap<String, String>>);

#[cfg(test)]
impl Store for MemStore {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().map_err(|e| e.to_string())?.get(key).cloned())
    }
    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.0
            .lock()
            .map_err(|e| e.to_string())?
            .insert(key.into(), value.into());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<(), String> {
        self.0.lock().map_err(|e| e.to_string())?.remove(key);
        Ok(())
    }
}

fn store_key(project_id: i64, name: &str) -> String {
    format!("{project_id}:{name}")
}

// ---------------------------------------------------------------------------
// Noms et portée en base

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SecretInfo {
    pub name: String,
    pub project_id: i64,
    /// Deux derniers caractères d'une valeur d'au moins 8 caractères, sinon vide.
    pub hint: String,
}

pub fn init(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS secrets (
            project_id INTEGER NOT NULL,
            name TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            PRIMARY KEY (project_id, name)
        )",
        [],
    )
    .map(|_| ())
    .map_err(db_err)
}

fn valid_name(name: &str) -> Result<(), String> {
    let mut chars = name.chars();
    let ok = name.len() <= 64
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !ok {
        return Err("Nom de variable invalide : lettres, chiffres et _ (64 caractères max)".into());
    }
    let up = name.to_ascii_uppercase();
    if up.starts_with("PSAS_")
        || matches!(up.as_str(), "PATH" | "PATHEXT" | "SYSTEMROOT" | "COMSPEC")
    {
        return Err(format!("Nom réservé : {name}"));
    }
    Ok(())
}

pub fn list(
    conn: &Connection,
    store: &dyn Store,
    project_id: i64,
) -> Result<Vec<SecretInfo>, String> {
    let mut stmt = conn
        .prepare("SELECT name FROM secrets WHERE project_id = ?1 ORDER BY name")
        .map_err(db_err)?;
    let names: Vec<String> = stmt
        .query_map(params![project_id], |r| r.get(0))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    let mut out = Vec::new();
    for name in names {
        let hint = match store.get(&store_key(project_id, &name))? {
            Some(v) if v.chars().count() >= 8 => {
                let n = v.chars().count();
                v.chars().skip(n - 2).collect()
            }
            _ => String::new(),
        };
        out.push(SecretInfo {
            name,
            project_id,
            hint,
        });
    }
    Ok(out)
}

pub fn set(
    conn: &Connection,
    store: &dyn Store,
    project_id: i64,
    name: &str,
    value: &str,
) -> Result<(), String> {
    valid_name(name)?;
    if value.chars().count() < MIN_LEN {
        return Err(format!("Valeur trop courte ({MIN_LEN} caractères minimum)"));
    }
    store.set(&store_key(project_id, name), value)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    conn.execute(
        "INSERT INTO secrets (project_id, name, created_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(project_id, name) DO UPDATE SET created_at = excluded.created_at",
        params![project_id, name, now],
    )
    .map(|_| ())
    .map_err(db_err)
}

pub fn delete(
    conn: &Connection,
    store: &dyn Store,
    project_id: i64,
    name: &str,
) -> Result<(), String> {
    store.delete(&store_key(project_id, name))?;
    conn.execute(
        "DELETE FROM secrets WHERE project_id = ?1 AND name = ?2",
        params![project_id, name],
    )
    .map_err(db_err)?;
    if project_id == 0 {
        // Un futur secret du même nom ne doit pas hériter des autorisations.
        crate::vault::forget_global(conn, name)?;
    }
    Ok(())
}

/// Supprime tous les secrets d'un projet (coffre et noms en base), par exemple
/// à sa suppression. Les secrets globaux (projet 0) ne sont pas touchés.
pub fn purge_project(
    conn: &Connection,
    store: &dyn Store,
    project_id: i64,
) -> Result<usize, String> {
    if project_id == 0 {
        return Ok(0);
    }
    let mut stmt = conn
        .prepare("SELECT name FROM secrets WHERE project_id = ?1")
        .map_err(db_err)?;
    let names: Vec<String> = stmt
        .query_map(params![project_id], |r| r.get(0))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    drop(stmt);
    for name in &names {
        store.delete(&store_key(project_id, name))?;
    }
    conn.execute(
        "DELETE FROM secrets WHERE project_id = ?1",
        params![project_id],
    )
    .map_err(db_err)?;
    Ok(names.len())
}

/// Masque les valeurs de secret d'un texte complet (patch, diff) comme le fait
/// le flux des terminaux.
pub fn mask_text(text: &str, secrets: &[(String, String)]) -> String {
    let mut m = Masker::new(secrets);
    let mut out = m.feed(text);
    out.push_str(&m.flush());
    out
}

/// Secrets applicables à un projet : globaux, remplacés par ceux du projet de
/// même nom. Les secrets dont la valeur manque au coffre sont ignorés.
pub fn resolve(
    conn: &Connection,
    store: &dyn Store,
    project_id: i64,
) -> Result<Vec<(String, String)>, String> {
    resolve_scoped(conn, store, project_id, None).map(|r| r.0)
}

/// Couples (nom, valeur) à injecter.
pub type Env = Vec<(String, String)>;

/// Comme `resolve`, avec la liste blanche des secrets globaux du projet
/// (`None` : tous). Un secret du projet est toujours injecté. Retourne aussi les
/// noms des globaux retenus faute d'autorisation (jamais leur valeur).
pub fn resolve_scoped(
    conn: &Connection,
    store: &dyn Store,
    project_id: i64,
    allowed_globals: Option<&[String]>,
) -> Result<(Env, Vec<String>), String> {
    let mut withheld: Vec<String> = Vec::new();
    let mut stmt = conn
        .prepare(
            "SELECT project_id, name FROM secrets WHERE project_id IN (0, ?1)
             ORDER BY project_id, name",
        )
        .map_err(db_err)?;
    let rows: Vec<(i64, String)> = stmt
        .query_map(params![project_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    let mut map: Vec<(String, String)> = Vec::new();
    let project_names: Vec<&String> = rows
        .iter()
        .filter(|(p, _)| *p != 0)
        .map(|(_, n)| n)
        .collect();
    for (pid, name) in &rows {
        if *pid == 0
            && let Some(allowed) = allowed_globals
            && !allowed.contains(name)
        {
            // Un secret du projet de même nom prend la place : rien n'est retenu.
            if !project_names.contains(&name) {
                withheld.push(name.clone());
            }
            continue;
        }
        let Some(value) = store.get(&store_key(*pid, name))? else {
            continue;
        };
        match map.iter_mut().find(|(n, _)| n == name) {
            Some(slot) => slot.1 = value,
            None => map.push((name.clone(), value)),
        }
    }
    Ok((map, withheld))
}

// ---------------------------------------------------------------------------
// Masquage de la sortie des terminaux

/// Remplace chaque valeur de secret par `••••NOM`. Une fin de bloc qui pourrait
/// être le début d'une valeur est retenue jusqu'au bloc suivant (ou `flush`).
#[derive(Default)]
pub struct Masker {
    /// (nom, valeur), valeurs les plus longues d'abord.
    secrets: Vec<(String, String)>,
    carry: String,
}

impl Masker {
    pub fn new(secrets: &[(String, String)]) -> Self {
        let mut s: Vec<(String, String)> = secrets
            .iter()
            .filter(|(_, v)| v.chars().count() >= MIN_LEN)
            .cloned()
            .collect();
        s.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
        Masker {
            secrets: s,
            carry: String::new(),
        }
    }

    pub fn feed(&mut self, text: &str) -> String {
        self.run(text, false)
    }

    fn run(&mut self, text: &str, last: bool) -> String {
        if self.secrets.is_empty() {
            return text.to_string();
        }
        let s = std::mem::take(&mut self.carry) + text;
        let mut out = String::with_capacity(s.len());
        let mut i = 0;
        while i < s.len() {
            let rest = &s[i..];
            // Début d'une valeur plus longue que ce qui reste : on attend la suite.
            if !last
                && self
                    .secrets
                    .iter()
                    .any(|(_, v)| v.len() > rest.len() && v.starts_with(rest))
            {
                self.carry = rest.to_string();
                break;
            }
            if let Some((name, value)) = self
                .secrets
                .iter()
                .find(|(_, v)| rest.starts_with(v.as_str()))
            {
                out.push_str(MASK);
                out.push_str(name);
                i += value.len();
                continue;
            }
            let ch = rest.chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
        }
        out
    }

    /// Rend le texte retenu (fin de session : plus rien ne peut compléter une valeur).
    pub fn flush(&mut self) -> String {
        self.run("", true)
    }
}

// ---------------------------------------------------------------------------
// Commandes Tauri

#[tauri::command]
pub async fn secrets_list(
    app: tauri::AppHandle,
    project_id: i64,
) -> Result<Vec<SecretInfo>, String> {
    crate::blocking(move || {
        let db = app.state::<crate::projects::Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        list(&conn, &default_store(), project_id)
    })
    .await
}

#[tauri::command]
pub async fn secrets_set(
    app: tauri::AppHandle,
    project_id: i64,
    name: String,
    value: String,
) -> Result<(), String> {
    crate::blocking(move || {
        let db = app.state::<crate::projects::Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        set(&conn, &default_store(), project_id, name.trim(), &value)
    })
    .await
}

#[tauri::command]
pub async fn secrets_delete(
    app: tauri::AppHandle,
    project_id: i64,
    name: String,
) -> Result<(), String> {
    crate::blocking(move || {
        let db = app.state::<crate::projects::Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        delete(&conn, &default_store(), project_id, &name)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        c
    }

    // Valeur factice construite ici, jamais un vrai secret.
    fn fake(tag: &str) -> String {
        format!("{tag}-{}-zQ7x", "fake9KpL2")
    }

    #[test]
    fn la_base_ne_contient_aucune_valeur() {
        let c = conn();
        let st = MemStore::default();
        let v = fake("v1");
        set(&c, &st, 0, "API_TOKEN", &v).unwrap();
        set(&c, &st, 7, "DB_PASS", &fake("v2")).unwrap();
        // Tout le contenu de la table, colonne par colonne.
        let mut stmt = c
            .prepare("SELECT project_id || '|' || name || '|' || created_at FROM secrets")
            .unwrap();
        let rows: Vec<String> = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(rows.len(), 2);
        for r in rows {
            assert!(!r.contains("fake9KpL2"), "{r}");
        }
        // La valeur est bien dans le coffre.
        assert_eq!(st.get("0:API_TOKEN").unwrap().as_deref(), Some(v.as_str()));
    }

    #[test]
    fn portee_remplacement_et_suppression() {
        let c = conn();
        let st = MemStore::default();
        set(&c, &st, 0, "TOK", "global-value-1").unwrap();
        set(&c, &st, 0, "ONLY_G", "only-global").unwrap();
        set(&c, &st, 3, "TOK", "project-value-1").unwrap();
        let env = resolve(&c, &st, 3).unwrap();
        assert!(env.contains(&("TOK".into(), "project-value-1".into())));
        assert!(env.contains(&("ONLY_G".into(), "only-global".into())));
        assert_eq!(env.len(), 2);
        // Un autre projet ne voit que les globaux.
        let other = resolve(&c, &st, 4).unwrap();
        assert!(other.contains(&("TOK".into(), "global-value-1".into())));
        // Remplacer.
        set(&c, &st, 3, "TOK", "project-value-2").unwrap();
        assert_eq!(list(&c, &st, 3).unwrap().len(), 1);
        assert!(
            resolve(&c, &st, 3)
                .unwrap()
                .contains(&("TOK".into(), "project-value-2".into()))
        );
        // Supprimer.
        delete(&c, &st, 3, "TOK").unwrap();
        assert!(list(&c, &st, 3).unwrap().is_empty());
        assert!(st.get("3:TOK").unwrap().is_none());
    }

    #[test]
    fn supprimer_un_projet_purge_ses_secrets() {
        let c = conn();
        let st = MemStore::default();
        set(&c, &st, 0, "GLOBAL", "global-value-1").unwrap();
        set(&c, &st, 3, "A", "project-value-a").unwrap();
        set(&c, &st, 3, "B", "project-value-b").unwrap();
        set(&c, &st, 4, "A", "other-value-aaa").unwrap();
        assert_eq!(purge_project(&c, &st, 3).unwrap(), 2);
        assert!(st.get("3:A").unwrap().is_none() && st.get("3:B").unwrap().is_none());
        assert!(list(&c, &st, 3).unwrap().iter().all(|s| s.project_id == 0));
        // Les autres projets et les globaux restent.
        assert!(st.get("4:A").unwrap().is_some());
        assert_eq!(purge_project(&c, &st, 0).unwrap(), 0);
        assert!(st.get("0:GLOBAL").unwrap().is_some());
    }

    #[test]
    fn le_patch_brut_est_masque() {
        let v = vec![("TOKEN".to_string(), "s3cr3t-value".to_string())];
        let patch = "diff --git a/x b/x\n+key=s3cr3t-value\n+fin s3cr3t-val";
        let out = mask_text(patch, &v);
        assert!(out.contains("+key=••••TOKEN\n"));
        assert!(!out.contains("s3cr3t-value"));
        assert!(out.ends_with("s3cr3t-val"));
    }

    #[test]
    fn noms_et_valeurs_refuses() {
        let c = conn();
        let st = MemStore::default();
        assert!(set(&c, &st, 0, "1BAD", "valeur-ok").is_err());
        assert!(set(&c, &st, 0, "A B", "valeur-ok").is_err());
        assert!(set(&c, &st, 0, "PSAS_X", "valeur-ok").is_err());
        assert!(set(&c, &st, 0, "Path", "valeur-ok").is_err());
        assert!(set(&c, &st, 0, "OK_NAME", "abc").is_err());
        assert!(list(&c, &st, 0).unwrap().is_empty());
    }

    #[test]
    fn indice_limite_a_deux_caracteres() {
        let c = conn();
        let st = MemStore::default();
        set(&c, &st, 0, "LONG", "abcdefghij").unwrap();
        set(&c, &st, 0, "SHORT", "abcdef").unwrap();
        let l = list(&c, &st, 0).unwrap();
        assert_eq!(l.iter().find(|s| s.name == "LONG").unwrap().hint, "ij");
        assert_eq!(l.iter().find(|s| s.name == "SHORT").unwrap().hint, "");
    }

    fn masker() -> Masker {
        Masker::new(&[
            ("TOKEN".into(), "s3cr3t-value".into()),
            ("PIN".into(), "s3cr3t-value-longer".into()),
        ])
    }

    #[test]
    fn masque_une_valeur_entiere() {
        let mut m = masker();
        assert_eq!(m.feed("a s3cr3t-value b"), "a ••••TOKEN b");
        // La plus longue gagne.
        assert_eq!(m.feed("x s3cr3t-value-longer y"), "x ••••PIN y");
        assert_eq!(m.feed("rien"), "rien");
    }

    #[test]
    fn masque_une_valeur_coupee_entre_deux_blocs() {
        let mut m = masker();
        let mut all = String::new();
        for chunk in ["val=s3cr", "3t-va", "lue fin"] {
            all += &m.feed(chunk);
        }
        all += &m.flush();
        assert_eq!(all, "val=••••TOKEN fin");
        assert!(!all.contains("s3cr"));
    }

    #[test]
    fn coupure_en_plein_milieu_ne_fuit_pas() {
        // Toutes les coupures possibles d'un texte contenant la valeur.
        let text = "debut s3cr3t-value-longer fin";
        for cut in 1..text.len() {
            if !text.is_char_boundary(cut) {
                continue;
            }
            let mut m = masker();
            let mut out = m.feed(&text[..cut]);
            out += &m.feed(&text[cut..]);
            out += &m.flush();
            assert_eq!(out, "debut ••••PIN fin", "coupure à {cut}");
        }
    }

    #[test]
    fn debut_de_valeur_sans_suite_est_rendu_au_flush() {
        let mut m = masker();
        assert_eq!(m.feed("ok s3cr"), "ok ");
        assert_eq!(m.feed("x"), "s3crx");
        assert_eq!(m.feed("fin s3c"), "fin ");
        assert_eq!(m.flush(), "s3c");
        assert_eq!(m.flush(), "");
    }

    #[test]
    fn sans_secret_le_texte_passe_tel_quel() {
        let mut m = Masker::new(&[]);
        assert_eq!(m.feed("é ••• s3cr"), "é ••• s3cr");
    }

    #[test]
    fn utf8_preserve() {
        let mut m = Masker::new(&[("N".into(), "é-secret-é".into())]);
        assert_eq!(m.feed("ça é-secret-é là"), "ça ••••N là");
    }

    /// Un vrai passage par le Gestionnaire d'identifiants, sous un service de test,
    /// nettoyé en fin de test.
    #[cfg(windows)]
    #[test]
    fn gestionnaire_d_identifiants_aller_retour() {
        let st = KeyringStore {
            service: "psas-test".into(),
        };
        let key = format!("rt-{}", std::process::id());
        st.set(&key, "fake-round-trip-value").unwrap();
        let got = st.get(&key).unwrap();
        st.delete(&key).unwrap();
        assert_eq!(got.as_deref(), Some("fake-round-trip-value"));
        assert!(st.get(&key).unwrap().is_none());
    }
}
