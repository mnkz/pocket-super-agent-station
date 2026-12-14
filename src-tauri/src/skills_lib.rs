//! Bibliothèque de skills en ligne (M11.2, idée 73).
//!
//! Première (et seule) fonction réseau de l'app : OPT-IN (réglage
//! `skillsLib.enabled`, désactivé par défaut), requêtes `GET` vers
//! `api.github.com` et `raw.githubusercontent.com` uniquement, sans compte ni
//! donnée personnelle. User-Agent générique, aucun autre en-tête identifiant ;
//! un jeton GitHub facultatif (coffre d'identifiants) n'est envoyé qu'à l'API.
//!
//! Stratégie de recherche (limite non authentifiée : 60 requêtes/h pour l'API,
//! 10/min pour la recherche) : la recherche de code GitHub exige un compte, elle
//! n'est donc pas utilisée. On cherche les DÉPÔTS par topic (`claude-skills`,
//! `agent-skills`, `claude-code-skills`), une requête par topic, triés par
//! étoiles, fusionnés et dédoublonnés. Les skills d'un dépôt se lisent dans
//! l'arbre git (une requête) ; README, `SKILL.md` et fichiers viennent de
//! `raw.githubusercontent.com`, qui ne consomme pas la limite de l'API.
//! Tout est mis en cache (JSON dans `<app_data>/skills-library/cache.json`).

use crate::projects::Db;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use tauri::Manager;

pub const USER_AGENT: &str = "pocket-super-agent-station";
const API: &str = "https://api.github.com";
const RAW: &str = "https://raw.githubusercontent.com";
const CODELOAD: &str = "https://codeload.github.com";
const TOPICS: [&str; 3] = ["claude-skills", "agent-skills", "claude-code-skills"];
const SEARCH_TTL: i64 = 3_600;
const DETAIL_TTL: i64 = 86_400;
const MAX_CACHE_ENTRIES: usize = 80;
const MAX_TEXT: usize = 300_000;
/// Plafonds d'un skill installé (archive téléchargée en une requête).
pub const MAX_FILES: usize = 5_000;
pub const MAX_FILE_BYTES: usize = 20 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: u64 = 150 * 1024 * 1024;
/// Archive du dépôt entier (compressée) ; au-delà, on ne la lit pas.
pub const MAX_ARCHIVE_BYTES: u64 = 250 * 1024 * 1024;
/// Au-delà de l'un de ces seuils, l'UI demande confirmation avant d'installer.
pub const BIG_FILES: usize = 500;
pub const BIG_BYTES: u64 = 10 * 1024 * 1024;
/// Corps maximal d'une réponse JSON ou texte.
const MAX_BODY: u64 = 4 * 1024 * 1024 + 2048;
const MAX_SKILLS: usize = 200;
/// Marqueur posé dans chaque copie activée par la station.
pub const MARKER: &str = ".psas-skill";
const TOKEN_KEY: &str = "skills-library:github-token";
const SETTINGS_KEY: &str = "skillsLib";
pub const SKILLS_START: &str = "<!-- psas:skills:start -->";
pub const SKILLS_END: &str = "<!-- psas:skills:end -->";

// ------------------------------------------------------------------ Réglages

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct LibConfig {
    /// Bibliothèque en ligne : désactivée par défaut.
    pub enabled: bool,
    /// Seuil minimal d'étoiles de la recherche.
    pub min_stars: u32,
}

impl Default for LibConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            min_stars: 50,
        }
    }
}

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

pub fn load_config(conn: &Connection) -> Result<LibConfig, String> {
    let v: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![SETTINGS_KEY],
            |r| r.get(0),
        )
        .ok();
    Ok(v.and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default())
}

pub fn save_config(conn: &Connection, c: &LibConfig) -> Result<(), String> {
    let json = serde_json::to_string(c).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![SETTINGS_KEY, json],
    )
    .map(|_| ())
    .map_err(db_err)
}

fn valid_token(t: &str) -> Result<(), String> {
    let ok = t.len() >= 8
        && t.len() <= 255
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if ok {
        Ok(())
    } else {
        Err("Jeton invalide : lettres, chiffres, _ et - (8 à 255 caractères)".into())
    }
}

pub fn set_token(store: &dyn crate::secrets::Store, token: &str) -> Result<(), String> {
    let t = token.trim();
    valid_token(t)?;
    store.set(TOKEN_KEY, t)
}

pub fn get_token(store: &dyn crate::secrets::Store) -> Option<String> {
    store
        .get(TOKEN_KEY)
        .ok()
        .flatten()
        .filter(|t| !t.is_empty())
}

// --------------------------------------------------------------------- HTTP

pub struct Resp {
    pub status: u16,
    pub body: Vec<u8>,
    /// Requêtes API restantes (en-tête `x-ratelimit-remaining`).
    pub remaining: Option<u32>,
    /// Fin de la fenêtre (secondes epoch, `x-ratelimit-reset`).
    pub reset: Option<i64>,
}

/// Réponse en flux (archives volumineuses).
pub struct Stream {
    pub status: u16,
    /// Taille annoncée par le serveur, si connue.
    pub length: Option<u64>,
    pub reader: Box<dyn std::io::Read>,
}

pub trait Http {
    fn get(&self, url: &str, accept: &str, token: Option<&str>) -> Result<Resp, String>;

    /// Ouvre une réponse en flux, sans jeton. Par défaut : `get` en mémoire.
    fn open(&self, url: &str, accept: &str) -> Result<Stream, String> {
        let r = self.get(url, accept, None)?;
        Ok(Stream {
            status: r.status,
            length: Some(r.body.len() as u64),
            reader: Box::new(std::io::Cursor::new(r.body)),
        })
    }
}

/// Hôtes autorisés : rien d'autre n'est jamais contacté.
pub fn allowed_url(url: &str) -> bool {
    url.strip_prefix("https://").is_some_and(|rest| {
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        matches!(
            host,
            "api.github.com" | "raw.githubusercontent.com" | "codeload.github.com"
        )
    })
}

/// En-têtes envoyés (hors User-Agent, posé par le client) : aucun cookie, ni
/// referer, ni identifiant. Le jeton ne part que vers l'API.
pub fn request_headers(
    url: &str,
    accept: &str,
    token: Option<&str>,
) -> Vec<(&'static str, String)> {
    let mut h = vec![("Accept", accept.to_string())];
    if url.starts_with(API) {
        h.push(("X-GitHub-Api-Version", "2022-11-28".to_string()));
        if let Some(t) = token {
            h.push(("Authorization", format!("Bearer {t}")));
        }
    }
    h
}

pub struct UreqHttp;

impl Http for UreqHttp {
    fn open(&self, url: &str, accept: &str) -> Result<Stream, String> {
        Self::open_stream(url, accept)
    }

    fn get(&self, url: &str, accept: &str, token: Option<&str>) -> Result<Resp, String> {
        if !allowed_url(url) {
            return Err("Hôte non autorisé".into());
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .user_agent(USER_AGENT)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(25)))
            .build()
            .into();
        let mut req = agent.get(url);
        for (k, v) in request_headers(url, accept, token) {
            req = req.header(k, v);
        }
        let mut resp = req.call().map_err(|e| format!("OFFLINE:{e}"))?;
        let status = resp.status().as_u16();
        let num = |name: &str| {
            resp.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<i64>().ok())
        };
        let remaining = num("x-ratelimit-remaining").map(|n| n.max(0) as u32);
        let reset = num("x-ratelimit-reset");
        let body = resp
            .body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_vec()
            .map_err(|e| format!("OFFLINE:{e}"))?;
        Ok(Resp {
            status,
            body,
            remaining,
            reset,
        })
    }
}

impl UreqHttp {
    fn open_stream(url: &str, accept: &str) -> Result<Stream, String> {
        if !allowed_url(url) {
            return Err("Hôte non autorisé".into());
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .user_agent(USER_AGENT)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_global(Some(Duration::from_secs(900)))
            .build()
            .into();
        let mut req = agent.get(url);
        for (k, v) in request_headers(url, accept, None) {
            req = req.header(k, v);
        }
        let resp = req.call().map_err(|e| format!("OFFLINE:{e}"))?;
        let status = resp.status().as_u16();
        let length = resp
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok());
        Ok(Stream {
            status,
            length,
            reader: Box::new(resp.into_body().into_reader()),
        })
    }
}

fn status_error(r: &Resp) -> String {
    match r.status {
        429 => format!("RATE_LIMIT:{}", r.reset.unwrap_or(0)),
        403 if r.remaining == Some(0) => format!("RATE_LIMIT:{}", r.reset.unwrap_or(0)),
        401 => "BAD_TOKEN".into(),
        404 => "NOT_FOUND".into(),
        s => format!("HTTP:{s}"),
    }
}

fn get_json(http: &dyn Http, url: &str, token: Option<&str>) -> Result<Value, String> {
    let r = http.get(url, "application/vnd.github+json", token)?;
    if r.status != 200 {
        return Err(status_error(&r));
    }
    serde_json::from_slice(&r.body).map_err(|e| format!("Réponse GitHub illisible : {e}"))
}

/// Contenu texte d'un fichier brut ; `None` si le fichier n'existe pas.
fn get_raw(http: &dyn Http, owner: &str, repo: &str, path: &str) -> Result<Option<String>, String> {
    let url = format!("{RAW}/{owner}/{repo}/HEAD/{}", enc_path(path));
    let r = http.get(&url, "text/plain", None)?;
    match r.status {
        200 => Ok(Some(
            String::from_utf8_lossy(&r.body[..r.body.len().min(MAX_TEXT)]).into_owned(),
        )),
        404 => Ok(None),
        _ => Err(status_error(&r)),
    }
}

fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn enc_path(p: &str) -> String {
    p.split('/').map(enc).collect::<Vec<_>>().join("/")
}

// -------------------------------------------------------------------- Cache

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Cache {
    entries: BTreeMap<String, CacheEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CacheEntry {
    fetched_at: i64,
    value: Value,
}

impl Cache {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        while self.entries.len() > MAX_CACHE_ENTRIES {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.fetched_at)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => self.entries.remove(&k),
                None => break,
            };
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Création du cache : {e}"))?;
        }
        let json = serde_json::to_string(self).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| format!("Écriture du cache : {e}"))
    }

    fn fresh(&self, key: &str, ttl: i64, now: i64) -> Option<&CacheEntry> {
        self.entries.get(key).filter(|e| now - e.fetched_at < ttl)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cached<T> {
    pub value: T,
    /// Secondes epoch de la dernière récupération.
    pub fetched_at: i64,
    pub from_cache: bool,
    /// Réseau en échec : ancienne valeur servie.
    pub stale: bool,
}

static CACHE_LOCK: Mutex<()> = Mutex::new(());

/// Valeur en cache si elle est assez récente (et `force` faux), sinon `fetch` ;
/// si `fetch` échoue et qu'une ancienne valeur existe, elle est servie (`stale`).
pub fn cached<T: Serialize + DeserializeOwned>(
    path: &Path,
    key: &str,
    ttl: i64,
    now: i64,
    force: bool,
    fetch: impl FnOnce() -> Result<T, String>,
) -> Result<Cached<T>, String> {
    // Le verrou ne couvre que la lecture et l'écriture du fichier, jamais le réseau
    // (un appel peut en déclencher un autre, ex. le détail lit l'arbre).
    let cache = {
        let _guard = CACHE_LOCK.lock().map_err(|e| e.to_string())?;
        Cache::load(path)
    };
    if !force
        && let Some(e) = cache.fresh(key, ttl, now)
        && let Ok(value) = serde_json::from_value::<T>(e.value.clone())
    {
        return Ok(Cached {
            value,
            fetched_at: e.fetched_at,
            from_cache: true,
            stale: false,
        });
    }
    match fetch() {
        Ok(value) => {
            let v = serde_json::to_value(&value).map_err(|e| e.to_string())?;
            let _guard = CACHE_LOCK.lock().map_err(|e| e.to_string())?;
            let mut cache = Cache::load(path);
            cache.entries.insert(
                key.to_string(),
                CacheEntry {
                    fetched_at: now,
                    value: v,
                },
            );
            let _ = cache.save(path);
            Ok(Cached {
                value,
                fetched_at: now,
                from_cache: false,
                stale: false,
            })
        }
        Err(err) => match cache.entries.get(key) {
            Some(e) if serde_json::from_value::<T>(e.value.clone()).is_ok() => {
                let value =
                    serde_json::from_value::<T>(e.value.clone()).map_err(|e| e.to_string())?;
                Ok(Cached {
                    value,
                    fetched_at: e.fetched_at,
                    from_cache: true,
                    stale: true,
                })
            }
            _ => Err(err),
        },
    }
}

// ------------------------------------------------------------------- Modèles

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RepoInfo {
    pub full_name: String,
    pub owner: String,
    pub name: String,
    pub description: String,
    pub stars: u64,
    /// Dernier push (ISO 8601).
    pub updated_at: String,
    pub html_url: String,
    pub topics: Vec<String>,
}

/// Réponse de `GET /search/repositories`.
pub fn parse_search(v: &Value) -> Vec<RepoInfo> {
    let s = |x: &Value, k: &str| x.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    v.get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|it| {
                    let full_name = s(it, "full_name");
                    let owner = it
                        .get("owner")
                        .and_then(|o| o.get("login"))
                        .and_then(Value::as_str)?
                        .to_string();
                    let name = s(it, "name");
                    if full_name.is_empty()
                        || name.is_empty()
                        || !valid_part(&owner)
                        || !valid_part(&name)
                    {
                        return None;
                    }
                    let pushed = s(it, "pushed_at");
                    Some(RepoInfo {
                        html_url: format!("https://github.com/{owner}/{name}"),
                        full_name,
                        owner,
                        name,
                        description: s(it, "description"),
                        stars: it
                            .get("stargazers_count")
                            .and_then(Value::as_u64)
                            .unwrap_or(0),
                        updated_at: if pushed.is_empty() {
                            s(it, "updated_at")
                        } else {
                            pushed
                        },
                        topics: it
                            .get("topics")
                            .and_then(Value::as_array)
                            .map(|a| {
                                a.iter()
                                    .filter_map(|t| t.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TreeFile {
    pub path: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct TreeData {
    pub files: Vec<TreeFile>,
    pub truncated: bool,
}

/// Réponse de `GET /git/trees/HEAD?recursive=1` : fichiers (blobs) seulement.
pub fn parse_tree(v: &Value) -> TreeData {
    let files = v
        .get("tree")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|e| e.get("type").and_then(Value::as_str) == Some("blob"))
                .filter_map(|e| {
                    Some(TreeFile {
                        path: e.get("path")?.as_str()?.to_string(),
                        size: e.get("size").and_then(Value::as_u64).unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    TreeData {
        files,
        truncated: v.get("truncated").and_then(Value::as_bool).unwrap_or(false),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SkillRef {
    /// Dossier du skill dans le dépôt ("" = racine).
    pub dir: String,
    /// Dernier élément du dossier (nom du dépôt pour la racine).
    pub folder: String,
    /// Fichiers qui seront installés (hors `.git`, `node_modules`, fichiers système).
    #[serde(default)]
    pub files: usize,
    /// Taille de ces fichiers, en octets.
    #[serde(default)]
    pub bytes: u64,
}

/// Dossiers contenant un `SKILL.md`.
pub fn skill_dirs(tree: &TreeData, repo: &str) -> Vec<SkillRef> {
    let mut out: Vec<SkillRef> = tree
        .files
        .iter()
        .filter(|f| !f.path.split('/').any(|c| c == "node_modules"))
        .filter_map(|f| {
            let dir = if f.path == "SKILL.md" {
                ""
            } else {
                f.path.strip_suffix("/SKILL.md")?
            };
            let folder = dir
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(repo);
            let prefix = if dir.is_empty() {
                String::new()
            } else {
                format!("{dir}/")
            };
            let (mut files, mut bytes) = (0usize, 0u64);
            for g in &tree.files {
                if let Some(rel) = g.path.strip_prefix(&prefix)
                    && !ignored_path(rel)
                    && safe_rel(rel)
                {
                    files += 1;
                    bytes += g.size;
                }
            }
            Some(SkillRef {
                dir: dir.to_string(),
                folder: folder.to_string(),
                files,
                bytes,
            })
        })
        .collect();
    // Deux dossiers de même nom final s'installeraient au même endroit : on garde le chemin le plus court.
    out.sort_by(|a, b| {
        a.dir
            .len()
            .cmp(&b.dir.len())
            .then_with(|| a.dir.cmp(&b.dir))
    });
    let mut seen = std::collections::HashSet::new();
    out.retain(|r| seen.insert(r.folder.clone()));
    out.sort_by(|a, b| a.dir.cmp(&b.dir));
    out.truncate(MAX_SKILLS);
    out
}

/// Propriétaire, dépôt ou dossier de skill utilisable comme nom de dossier.
pub fn valid_part(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && !s.starts_with('.')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

// ---------------------------------------------------------------- Recherche

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub repos: Vec<RepoInfo>,
}

pub fn search(
    http: &dyn Http,
    token: Option<&str>,
    cache_path: &Path,
    now: i64,
    text: &str,
    min_stars: u32,
    force: bool,
) -> Result<Cached<SearchResult>, String> {
    let text = text.trim();
    let key = format!("search:v1:{}:{min_stars}", text.to_lowercase());
    cached(cache_path, &key, SEARCH_TTL, now, force, || {
        let mut all: Vec<RepoInfo> = Vec::new();
        for topic in TOPICS {
            let q = if text.is_empty() {
                format!("topic:{topic} stars:>={min_stars}")
            } else {
                format!("{text} topic:{topic} stars:>={min_stars}")
            };
            let url = format!(
                "{API}/search/repositories?q={}&sort=stars&order=desc&per_page=30",
                enc(&q)
            );
            for r in parse_search(&get_json(http, &url, token)?) {
                if !all.iter().any(|x| x.full_name == r.full_name) {
                    all.push(r);
                }
            }
        }
        all.sort_by(|a, b| b.stars.cmp(&a.stars).then(a.full_name.cmp(&b.full_name)));
        Ok(SearchResult { repos: all })
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    /// README du dépôt (Markdown), s'il existe.
    pub readme: Option<String>,
    pub skills: Vec<SkillRef>,
    pub truncated: bool,
}

pub(crate) fn tree(
    http: &dyn Http,
    token: Option<&str>,
    cache_path: &Path,
    now: i64,
    owner: &str,
    repo: &str,
    force: bool,
) -> Result<Cached<TreeData>, String> {
    tree_at(http, token, cache_path, now, owner, repo, "HEAD", force)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn tree_at(
    http: &dyn Http,
    token: Option<&str>,
    cache_path: &Path,
    now: i64,
    owner: &str,
    repo: &str,
    git_ref: &str,
    force: bool,
) -> Result<Cached<TreeData>, String> {
    let key = if git_ref == "HEAD" {
        format!("tree:v1:{owner}/{repo}")
    } else {
        format!("tree:v1:{owner}/{repo}@{git_ref}")
    };
    cached(cache_path, &key, DETAIL_TTL, now, force, || {
        let url = format!(
            "{API}/repos/{owner}/{repo}/git/trees/{}?recursive=1",
            enc(git_ref)
        );
        Ok(parse_tree(&get_json(http, &url, token)?))
    })
}

pub(crate) fn check_repo(owner: &str, repo: &str) -> Result<(), String> {
    if valid_part(owner) && valid_part(repo) {
        Ok(())
    } else {
        Err("Dépôt invalide".into())
    }
}

pub fn detail(
    http: &dyn Http,
    token: Option<&str>,
    cache_path: &Path,
    now: i64,
    owner: &str,
    repo: &str,
    force: bool,
) -> Result<Cached<Detail>, String> {
    check_repo(owner, repo)?;
    let key = format!("detail:v2:{owner}/{repo}");
    cached(cache_path, &key, DETAIL_TTL, now, force, || {
        let t = tree(http, token, cache_path, now, owner, repo, force)?.value;
        let mut readme = None;
        for name in [
            "README.md",
            "readme.md",
            "Readme.md",
            "README.markdown",
            "README",
        ] {
            if let Some(text) = get_raw(http, owner, repo, name)? {
                readme = Some(text);
                break;
            }
        }
        Ok(Detail {
            readme,
            skills: skill_dirs(&t, repo),
            truncated: t.truncated,
        })
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillDoc {
    pub name: String,
    pub description: String,
    pub markdown: String,
}

fn skill_md_path(dir: &str) -> String {
    if dir.is_empty() {
        "SKILL.md".to_string()
    } else {
        format!("{dir}/SKILL.md")
    }
}

pub fn skill_doc(
    http: &dyn Http,
    cache_path: &Path,
    now: i64,
    owner: &str,
    repo: &str,
    dir: &str,
    force: bool,
) -> Result<Cached<SkillDoc>, String> {
    check_repo(owner, repo)?;
    let key = format!("skill:v1:{owner}/{repo}/{dir}");
    cached(cache_path, &key, DETAIL_TTL, now, force, || {
        let text = get_raw(http, owner, repo, &skill_md_path(dir))?.ok_or("NOT_FOUND")?;
        let (name, description) = crate::skills::parse_frontmatter(&text);
        let folder = dir
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(repo);
        Ok(SkillDoc {
            name: name
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| folder.to_string()),
            description: description.unwrap_or_default(),
            markdown: text,
        })
    })
}

// ------------------------------------------------------------- Installation

pub fn library_root(app_data: &Path) -> PathBuf {
    app_data.join("skills-library")
}

pub fn cache_file(app_data: &Path) -> PathBuf {
    library_root(app_data).join("cache.json")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    owner: String,
    repo: String,
    dir: String,
    installed_at: i64,
}

fn meta_path(lib: &Path, owner: &str, repo: &str, skill: &str) -> PathBuf {
    lib.join(owner)
        .join(repo)
        .join(format!("{skill}.psas.json"))
}

pub fn skill_dir(lib: &Path, owner: &str, repo: &str, skill: &str) -> PathBuf {
    lib.join(owner).join(repo).join(skill)
}

/// Chemin relatif sûr (pas de `..`, de lecteur, de caractère interdit sous
/// Windows, ni de fichier qui usurperait le marqueur).
pub fn safe_rel(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.starts_with('/')
        && rel != MARKER
        && !rel.ends_with(&format!("/{MARKER}"))
        && rel.split('/').all(|c| {
            !c.is_empty()
                && c != "."
                && c != ".."
                && c != ".git"
                && !c.ends_with('.')
                && !c.ends_with(' ')
                && !c.chars().any(|ch| {
                    ch.is_control() || matches!(ch, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
                })
        })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledSkill {
    pub owner: String,
    pub repo: String,
    /// Nom du dossier (identifiant dans la bibliothèque et nom activé).
    pub skill: String,
    pub name: String,
    pub description: String,
    pub dir: String,
    pub source_dir: String,
    pub installed_at: i64,
    pub active_global: bool,
    pub active_projects: Vec<i64>,
    /// Fichiers ignorés à l'installation (nom non sûr).
    pub skipped: usize,
}

// ------------------------------------------------------------ Archive tar.gz

/// Progression d'une installation (événement `skills-lib-progress`).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// Octets de l'archive déjà lus.
    pub bytes: u64,
    /// Taille de l'archive si le serveur l'annonce.
    pub total: Option<u64>,
    /// Fichiers déjà écrits.
    pub files: usize,
}

/// Lecteur qui compte les octets lus et refuse d'aller au-delà du plafond.
struct Counting<R> {
    inner: R,
    bytes: std::rc::Rc<std::cell::Cell<u64>>,
    over: std::rc::Rc<std::cell::Cell<bool>>,
}

impl<R: std::io::Read> std::io::Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.bytes.set(self.bytes.get() + n as u64);
        if self.bytes.get() > MAX_ARCHIVE_BYTES {
            self.over.set(true);
            return Err(std::io::Error::other("archive trop volumineuse"));
        }
        Ok(n)
    }
}

/// Fichiers jamais copiés : métadonnées git, dépendances, fichiers système.
pub fn ignored_path(rel: &str) -> bool {
    rel.split('/').any(|c| {
        matches!(c, ".git" | "node_modules")
            || c.eq_ignore_ascii_case(".ds_store")
            || c.eq_ignore_ascii_case("thumbs.db")
            || c.eq_ignore_ascii_case("desktop.ini")
            || c.starts_with("._")
    })
}

/// Chemin d'archive hostile : absolu, lecteur Windows ou `..`.
fn hostile_path(raw: &str) -> bool {
    let p = raw.replace('\\', "/");
    p.starts_with('/') || p.as_bytes().get(1) == Some(&b':') || p.split('/').any(|c| c == "..")
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Extracted {
    /// Par cible : fichiers écrits.
    pub files: Vec<usize>,
    /// Par cible : octets écrits.
    pub bytes: Vec<u64>,
    /// Par cible : fichiers ignorés (nom non sûr).
    pub skipped: Vec<usize>,
}

fn io_err(what: &str, e: std::io::Error) -> String {
    format!("{what} : {e}")
}

/// Extrait en flux, d'une archive `tar.gz` GitHub, les dossiers demandés.
/// `targets` : (dossier dans le dépôt, destination). Un fichier va dans la cible
/// la plus profonde qui le contient. Refuse `..`, chemins absolus, liens
/// symboliques et physiques ; applique les plafonds par skill.
pub fn extract_skills<R: std::io::Read>(
    reader: R,
    total_len: Option<u64>,
    targets: &[(String, PathBuf)],
    progress: &mut dyn FnMut(Progress),
) -> Result<Extracted, String> {
    use std::io::Read;
    let bytes = std::rc::Rc::new(std::cell::Cell::new(0u64));
    let over = std::rc::Rc::new(std::cell::Cell::new(false));
    let counting = Counting {
        inner: reader,
        bytes: bytes.clone(),
        over: over.clone(),
    };
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(counting));
    let mut out = Extracted {
        files: vec![0; targets.len()],
        bytes: vec![0; targets.len()],
        skipped: vec![0; targets.len()],
    };
    let big = |over: &std::rc::Rc<std::cell::Cell<bool>>, e: std::io::Error| {
        if over.get() {
            format!("ARCHIVE_TOO_BIG:{MAX_ARCHIVE_BYTES}:{MAX_ARCHIVE_BYTES}")
        } else {
            format!("ARCHIVE_INVALID:{e}")
        }
    };
    let mut last = std::time::Instant::now();
    let entries = archive.entries().map_err(|e| big(&over, e))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| big(&over, e))?;
        let kind = entry.header().entry_type();
        if kind.is_pax_global_extensions() || kind.is_pax_local_extensions() {
            continue;
        }
        let raw = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        if hostile_path(&raw) {
            return Err(format!("UNSAFE_ARCHIVE:{raw}"));
        }
        let raw = raw.replace('\\', "/");
        // Premier composant : dossier racine `<dépôt>-<sha>/`.
        let Some((_, rel)) = raw.trim_end_matches('/').split_once('/') else {
            continue;
        };
        let best = targets
            .iter()
            .enumerate()
            .filter(|(_, (d, _))| d.is_empty() || rel.starts_with(&format!("{d}/")))
            .max_by_key(|(_, (d, _))| d.len());
        if last.elapsed() >= Duration::from_millis(150) {
            last = std::time::Instant::now();
            progress(Progress {
                bytes: bytes.get(),
                total: total_len,
                files: out.files.iter().sum(),
            });
        }
        let Some((i, (dir, dest_root))) = best else {
            continue;
        };
        if kind.is_symlink() || kind.is_hard_link() {
            return Err(format!("UNSAFE_ARCHIVE:{raw}"));
        }
        if !kind.is_file() {
            continue;
        }
        let inner = if dir.is_empty() {
            rel
        } else {
            &rel[dir.len() + 1..]
        };
        if ignored_path(inner) {
            continue;
        }
        if !safe_rel(inner) {
            out.skipped[i] += 1;
            continue;
        }
        let size = entry.header().size().map_err(|e| big(&over, e))?;
        if size > MAX_FILE_BYTES as u64 {
            return Err(format!("FILE_TOO_BIG:{inner}:{MAX_FILE_BYTES}"));
        }
        if out.files[i] + 1 > MAX_FILES {
            return Err(format!("TOO_MANY_FILES:{}:{MAX_FILES}", out.files[i] + 1));
        }
        if out.bytes[i] + size > MAX_TOTAL_BYTES {
            return Err(format!("TOO_BIG:{}:{MAX_TOTAL_BYTES}", out.bytes[i] + size));
        }
        let dest = dest_root.join(inner);
        if let Some(d) = dest.parent() {
            std::fs::create_dir_all(d).map_err(|e| io_err("Création du dossier", e))?;
        }
        let mut f = std::fs::File::create(&dest).map_err(|e| io_err(inner, e))?;
        let n = std::io::copy(&mut (&mut entry).take(size), &mut f).map_err(|e| {
            if over.get() {
                big(&over, e)
            } else {
                io_err(inner, e)
            }
        })?;
        out.files[i] += 1;
        out.bytes[i] += n;
    }
    for (_, d) in targets {
        if !d.join("SKILL.md").is_file() {
            return Err("NO_SKILL_MD".into());
        }
    }
    progress(Progress {
        bytes: bytes.get(),
        total: total_len,
        files: out.files.iter().sum(),
    });
    Ok(out)
}

/// Référence git acceptable (branche, tag, `HEAD`) : pas d'option, pas de `..`.
pub fn valid_ref(r: &str) -> bool {
    !r.is_empty()
        && r.len() <= 100
        && !r.starts_with(['-', '/', '.'])
        && !r.ends_with(['/', '.'])
        && !r.contains("..")
        && !r.contains("//")
        && r.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
}

/// Cible saisie par l'utilisateur : `owner/repo`, URL de dépôt, de dossier ou
/// de `SKILL.md`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    pub owner: String,
    pub repo: String,
    pub git_ref: String,
    /// Dossier voulu dans le dépôt ("" = tout le dépôt).
    pub path: String,
}

pub fn parse_target(input: &str) -> Result<Target, String> {
    let bad = || "BAD_TARGET".to_string();
    let s = input.trim();
    let s = s.split(['?', '#']).next().unwrap_or("");
    let s = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .map_or(s, |r| r);
    let s = match s.split_once('/') {
        Some((host, rest)) if host.contains('.') => {
            if !matches!(host, "github.com" | "www.github.com") {
                return Err(bad());
            }
            rest
        }
        _ => s,
    };
    let s = s.trim_matches('/');
    let parts: Vec<&str> = s.split('/').collect();
    if parts.len() < 2 {
        return Err(bad());
    }
    let owner = parts[0];
    let repo = parts[1].strip_suffix(".git").unwrap_or(parts[1]);
    if !valid_part(owner) || !valid_part(repo) {
        return Err(bad());
    }
    let (git_ref, mut path): (String, Vec<&str>) = match parts.get(2) {
        None => ("HEAD".into(), Vec::new()),
        Some(&("tree" | "blob")) if parts.len() >= 4 => (parts[3].to_string(), parts[4..].to_vec()),
        Some(_) => return Err(bad()),
    };
    if !valid_ref(&git_ref) {
        return Err(bad());
    }
    if path.last() == Some(&"SKILL.md") {
        path.pop();
    }
    if path.iter().any(|c| c.is_empty() || *c == "." || *c == "..") {
        return Err(bad());
    }
    Ok(Target {
        owner: owner.into(),
        repo: repo.into(),
        git_ref,
        path: path.join("/"),
    })
}

/// Skills du dépôt situés sous `path` ("" = tous).
pub fn skills_under(skills: Vec<SkillRef>, path: &str) -> Vec<SkillRef> {
    skills
        .into_iter()
        .filter(|s| path.is_empty() || s.dir == path || s.dir.starts_with(&format!("{path}/")))
        .collect()
}

/// Plafonds vérifiés d'après l'arbre git avant de télécharger quoi que ce soit.
fn preflight(s: &SkillRef) -> Result<(), String> {
    if s.files > MAX_FILES {
        return Err(format!("TOO_MANY_FILES:{}:{MAX_FILES}", s.files));
    }
    if s.bytes > MAX_TOTAL_BYTES {
        return Err(format!("TOO_BIG:{}:{MAX_TOTAL_BYTES}", s.bytes));
    }
    Ok(())
}

/// Installe un ou plusieurs skills d'un dépôt dans la bibliothèque locale, avec
/// une seule archive téléchargée.
#[allow(clippy::too_many_arguments)]
pub fn install_many(
    http: &dyn Http,
    token: Option<&str>,
    lib: &Path,
    now: i64,
    owner: &str,
    repo: &str,
    git_ref: &str,
    dirs: &[String],
    progress: &mut dyn FnMut(Progress),
) -> Result<Vec<InstalledSkill>, String> {
    check_repo(owner, repo)?;
    if !valid_ref(git_ref) {
        return Err("BAD_TARGET".into());
    }
    if dirs.is_empty() {
        return Err("Aucun skill choisi".into());
    }
    let cache = cache_file_in(lib);
    let t = tree_at(http, token, &cache, now, owner, repo, git_ref, false)?.value;
    let all = skill_dirs(&t, repo);
    let mut chosen: Vec<SkillRef> = Vec::new();
    for d in dirs {
        let s = all
            .iter()
            .find(|s| &s.dir == d)
            .ok_or("Skill introuvable dans le dépôt")?;
        if !valid_part(&s.folder) {
            return Err(format!("Nom de skill non utilisable : {}", s.folder));
        }
        if chosen.iter().any(|c| c.folder == s.folder) {
            return Err(format!("Deux skills portent le même nom : {}", s.folder));
        }
        preflight(s)?;
        chosen.push(s.clone());
    }
    let parent = lib.join(owner).join(repo);
    std::fs::create_dir_all(&parent).map_err(|e| format!("Création du dossier : {e}"))?;
    let tmps: Vec<PathBuf> = chosen
        .iter()
        .map(|s| parent.join(format!(".tmp-{}-{}", s.folder, std::process::id())))
        .collect();
    let cleanup = |tmps: &[PathBuf]| {
        for t in tmps {
            let _ = std::fs::remove_dir_all(t);
        }
    };
    cleanup(&tmps);
    let url = format!("{CODELOAD}/{owner}/{repo}/tar.gz/{}", enc_path(git_ref));
    let stream = http.open(&url, "application/x-gzip")?;
    let run = || -> Result<Extracted, String> {
        match stream.status {
            200 => {}
            404 => return Err("NOT_FOUND".into()),
            429 => return Err("RATE_LIMIT:0".into()),
            s => return Err(format!("HTTP:{s}")),
        }
        if let Some(len) = stream.length
            && len > MAX_ARCHIVE_BYTES
        {
            return Err(format!("ARCHIVE_TOO_BIG:{len}:{MAX_ARCHIVE_BYTES}"));
        }
        let targets: Vec<(String, PathBuf)> = chosen
            .iter()
            .zip(&tmps)
            .map(|(s, t)| (s.dir.clone(), t.clone()))
            .collect();
        extract_skills(stream.reader, stream.length, &targets, progress)
    };
    let extracted = match run() {
        Ok(e) => e,
        Err(e) => {
            cleanup(&tmps);
            return Err(e);
        }
    };
    let mut out = Vec::new();
    for (i, s) in chosen.iter().enumerate() {
        let dest = skill_dir(lib, owner, repo, &s.folder);
        let _ = std::fs::remove_dir_all(&dest);
        std::fs::rename(&tmps[i], &dest).map_err(|e| {
            cleanup(&tmps);
            format!("Installation : {e}")
        })?;
        let meta = Meta {
            owner: owner.into(),
            repo: repo.into(),
            dir: s.dir.clone(),
            installed_at: now,
        };
        std::fs::write(
            meta_path(lib, owner, repo, &s.folder),
            serde_json::to_string(&meta).map_err(|e| e.to_string())?,
        )
        .map_err(|e| format!("Écriture des métadonnées : {e}"))?;
        let mut one =
            read_installed_one(lib, owner, repo, &s.folder).ok_or("Installation incomplète")?;
        one.skipped = extracted.skipped[i];
        out.push(one);
    }
    Ok(out)
}

/// Télécharge le dossier d'un skill (branche par défaut) dans la bibliothèque.
pub fn install(
    http: &dyn Http,
    token: Option<&str>,
    lib: &Path,
    now: i64,
    owner: &str,
    repo: &str,
    dir: &str,
) -> Result<InstalledSkill, String> {
    install_many(
        http,
        token,
        lib,
        now,
        owner,
        repo,
        "HEAD",
        &[dir.to_string()],
        &mut |_| {},
    )?
    .pop()
    .ok_or_else(|| "Installation incomplète".to_string())
}

fn cache_file_in(lib: &Path) -> PathBuf {
    lib.join("cache.json")
}

fn read_installed_one(lib: &Path, owner: &str, repo: &str, skill: &str) -> Option<InstalledSkill> {
    let dir = skill_dir(lib, owner, repo, skill);
    let text = std::fs::read_to_string(dir.join("SKILL.md")).ok()?;
    let (name, description) = crate::skills::parse_frontmatter(&text);
    let meta: Option<Meta> = std::fs::read_to_string(meta_path(lib, owner, repo, skill))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    Some(InstalledSkill {
        owner: owner.into(),
        repo: repo.into(),
        skill: skill.into(),
        name: name
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| skill.into()),
        description: description.unwrap_or_default(),
        dir: dir.to_string_lossy().into_owned(),
        source_dir: meta.as_ref().map(|m| m.dir.clone()).unwrap_or_default(),
        installed_at: meta.map_or(0, |m| m.installed_at),
        active_global: false,
        active_projects: Vec::new(),
        skipped: 0,
    })
}

fn subdirs(p: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(p)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| valid_part(n))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// Skills installés, avec leur état d'activation (`home` et projets injectés).
pub fn installed(
    lib: &Path,
    home: Option<&Path>,
    projects: &[(i64, PathBuf)],
) -> Vec<InstalledSkill> {
    let mut out = Vec::new();
    for owner in subdirs(lib) {
        for repo in subdirs(&lib.join(&owner)) {
            for skill in subdirs(&lib.join(&owner).join(&repo)) {
                let Some(mut s) = read_installed_one(lib, &owner, &repo, &skill) else {
                    continue;
                };
                s.active_global = home.is_some_and(|h| is_active(h, &owner, &repo, &skill));
                s.active_projects = projects
                    .iter()
                    .filter(|(_, p)| is_active(p, &owner, &repo, &skill))
                    .map(|(id, _)| *id)
                    .collect();
                out.push(s);
            }
        }
    }
    out
}

/// Retire une skill de la bibliothèque (refusé tant qu'elle est activée).
pub fn remove_installed(
    lib: &Path,
    home: Option<&Path>,
    projects: &[(i64, PathBuf)],
    owner: &str,
    repo: &str,
    skill: &str,
) -> Result<(), String> {
    check_repo(owner, repo)?;
    if !valid_part(skill) {
        return Err("Nom de skill invalide".into());
    }
    if home.is_some_and(|h| is_active(h, owner, repo, skill))
        || projects
            .iter()
            .any(|(_, p)| is_active(p, owner, repo, skill))
    {
        return Err("ACTIVE".into());
    }
    let _ = std::fs::remove_dir_all(skill_dir(lib, owner, repo, skill));
    let _ = std::fs::remove_file(meta_path(lib, owner, repo, skill));
    Ok(())
}

// --------------------------------------------------------------- Activation

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Marker {
    owner: String,
    repo: String,
    skill: String,
    activated_at: i64,
}

/// Dossier d'une skill activée : `<base>/.claude/skills/<skill>`.
pub fn active_dir(base: &Path, skill: &str) -> PathBuf {
    base.join(".claude").join("skills").join(skill)
}

fn read_marker(dir: &Path) -> Option<Marker> {
    let p = dir.join(MARKER);
    if !p.is_file() {
        return None;
    }
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

/// Activée par la station (marqueur présent) depuis cette skill de la bibliothèque.
pub fn is_active(base: &Path, owner: &str, repo: &str, skill: &str) -> bool {
    read_marker(&active_dir(base, skill)).is_some_and(|m| m.owner == owner && m.repo == repo)
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("Création du dossier : {e}"))?;
    for e in std::fs::read_dir(from)
        .map_err(|e| format!("Lecture : {e}"))?
        .flatten()
    {
        let src = e.path();
        let dst = to.join(e.file_name());
        let ft = e.file_type().map_err(|e| e.to_string())?;
        if ft.is_dir() {
            copy_dir(&src, &dst)?;
        } else if ft.is_file() {
            std::fs::copy(&src, &dst).map_err(|e| format!("Copie : {e}"))?;
        }
    }
    Ok(())
}

/// Copie la skill de la bibliothèque vers `<base>/.claude/skills/<skill>` et y
/// pose le marqueur. Refuse d'écraser une skill qui n'est pas la sienne.
pub fn activate(
    lib: &Path,
    base: &Path,
    now: i64,
    owner: &str,
    repo: &str,
    skill: &str,
) -> Result<PathBuf, String> {
    check_repo(owner, repo)?;
    if !valid_part(skill) {
        return Err("Nom de skill invalide".into());
    }
    let src = skill_dir(lib, owner, repo, skill);
    if !src.join("SKILL.md").is_file() {
        return Err("Skill non installée".into());
    }
    let dest = active_dir(base, skill);
    if dest.exists() {
        match read_marker(&dest) {
            Some(m) if m.owner == owner && m.repo == repo => {
                std::fs::remove_dir_all(&dest).map_err(|e| format!("Remplacement : {e}"))?;
            }
            Some(_) => return Err("CONFLICT".into()),
            None => return Err("NOT_PSAS".into()),
        }
    }
    copy_dir(&src, &dest)?;
    let marker = Marker {
        owner: owner.into(),
        repo: repo.into(),
        skill: skill.into(),
        activated_at: now,
    };
    std::fs::write(
        dest.join(MARKER),
        serde_json::to_string(&marker).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("Marqueur : {e}"))?;
    Ok(dest)
}

/// Audit OBLIGATOIRE puis activation : un risque élevé exige `confirm_high`.
pub fn activate_checked(
    lib: &Path,
    base: &Path,
    now: i64,
    owner: &str,
    repo: &str,
    skill: &str,
    confirm_high: bool,
) -> Result<(PathBuf, crate::audit::AuditItem), String> {
    check_repo(owner, repo)?;
    if !valid_part(skill) {
        return Err("Nom de skill invalide".into());
    }
    let src = skill_dir(lib, owner, repo, skill);
    if !src.join("SKILL.md").is_file() {
        return Err("Skill non installée".into());
    }
    let audit = crate::audit::audit_skill_dir(&src, skill, "library");
    if audit.risk == crate::audit::Risk::High && !confirm_high {
        return Err("HIGH_RISK".into());
    }
    let dest = activate(lib, base, now, owner, repo, skill)?;
    Ok((dest, audit))
}

/// Étoiles connues du cache de la bibliothèque (résultats de recherche).
pub fn cached_stars(cache_path: &Path) -> BTreeMap<String, u64> {
    let cache = Cache::load(cache_path);
    let mut out = BTreeMap::new();
    for e in cache.entries.values() {
        if let Ok(r) = serde_json::from_value::<SearchResult>(e.value.clone()) {
            for repo in r.repos {
                out.insert(repo.full_name.to_lowercase(), repo.stars);
            }
        }
    }
    out
}

/// Supprime la copie activée, seulement si elle porte le marqueur de cette skill.
/// Une skill installée par l'utilisateur n'est jamais touchée. Renvoie vrai si
/// une copie a été supprimée.
pub fn deactivate(base: &Path, owner: &str, repo: &str, skill: &str) -> Result<bool, String> {
    check_repo(owner, repo)?;
    if !valid_part(skill) {
        return Err("Nom de skill invalide".into());
    }
    let dest = active_dir(base, skill);
    if !dest.exists() {
        return Ok(false);
    }
    match read_marker(&dest) {
        Some(m) if m.owner == owner && m.repo == repo => {
            std::fs::remove_dir_all(&dest).map_err(|e| format!("Suppression : {e}"))?;
            Ok(true)
        }
        Some(_) => Err("CONFLICT".into()),
        None => Err("NOT_PSAS".into()),
    }
}

/// Bloc `psas:skills` d'`AGENTS.md` : une ligne par skill activée par la station
/// dans ce projet, pour les CLI qui ne lisent pas `.claude/skills`.
pub fn pointer_body(project: &Path) -> String {
    let root = project.join(".claude").join("skills");
    let mut names: Vec<String> = std::fs::read_dir(&root)
        .map(|rd| {
            rd.flatten()
                .filter(|e| read_marker(&e.path()).is_some())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    if names.is_empty() {
        return String::new();
    }
    let mut out = String::from("Skills du projet (lis le SKILL.md avant de t'en servir) :");
    for n in names {
        let desc = std::fs::read_to_string(root.join(&n).join("SKILL.md"))
            .ok()
            .and_then(|t| crate::skills::parse_frontmatter(&t).1)
            .unwrap_or_default();
        let short: String = desc.chars().take(100).collect();
        out.push_str(&format!("\n- {n} : .claude/skills/{n}/SKILL.md"));
        if !short.is_empty() {
            out.push_str(&format!(" — {short}"));
        }
    }
    out
}

/// Met le bloc `psas:skills` d'`AGENTS.md` en accord avec les skills activées
/// (le retire s'il n'y en a plus). Rien n'est écrit hors du bloc.
pub fn sync_pointer(project: &Path, create: bool) -> Result<bool, String> {
    let path = project.join("AGENTS.md");
    let before = std::fs::read_to_string(&path).unwrap_or_default();
    if !create && !before.contains(SKILLS_START) {
        return Ok(false);
    }
    let after =
        crate::rules::apply_block_with(&before, SKILLS_START, SKILLS_END, &pointer_body(project))?;
    if after == before {
        return Ok(false);
    }
    if after.is_empty() {
        let _ = std::fs::remove_file(&path);
    } else {
        std::fs::write(&path, after).map_err(|e| format!("Écriture d'AGENTS.md : {e}"))?;
    }
    Ok(true)
}

/// CLI pour lesquelles la skill est effective.
pub fn effective_clis(project_scope: bool, pointer: bool) -> Vec<String> {
    let mut v = vec!["claude".to_string()];
    if project_scope && pointer {
        v.extend(["codex", "grok", "agy"].map(str::to_string));
    }
    v
}

// ---------------------------------------------------------------- Commandes

pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Home de l'utilisateur ; `PSAS_HOME` le remplace dans un build debug (tests et E2E).
pub fn home() -> Option<PathBuf> {
    if cfg!(debug_assertions)
        && let Some(h) = std::env::var_os("PSAS_HOME").filter(|h| !h.is_empty())
    {
        return Some(PathBuf::from(h));
    }
    crate::clis::home_dir()
}

pub(crate) fn app_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path().app_data_dir().map_err(|e| e.to_string())
}

fn config_of(app: &tauri::AppHandle) -> Result<LibConfig, String> {
    let db = app.state::<Db>();
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    load_config(&conn)
}

pub(crate) fn require_enabled(app: &tauri::AppHandle) -> Result<LibConfig, String> {
    let c = config_of(app)?;
    if c.enabled {
        Ok(c)
    } else {
        Err("DISABLED".into())
    }
}

pub(crate) fn project_list(app: &tauri::AppHandle) -> Result<Vec<(i64, PathBuf)>, String> {
    let db = app.state::<Db>();
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    Ok(crate::projects::list(&conn)?
        .into_iter()
        .map(|p| (p.id, PathBuf::from(p.path)))
        .collect())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigInfo {
    pub enabled: bool,
    pub min_stars: u32,
    pub has_token: bool,
}

fn config_info(app: &tauri::AppHandle) -> Result<ConfigInfo, String> {
    let c = config_of(app)?;
    Ok(ConfigInfo {
        enabled: c.enabled,
        min_stars: c.min_stars,
        has_token: get_token(&crate::secrets::default_store()).is_some(),
    })
}

#[tauri::command]
pub async fn skills_lib_config(app: tauri::AppHandle) -> Result<ConfigInfo, String> {
    crate::blocking(move || config_info(&app)).await
}

#[tauri::command]
pub async fn skills_lib_set_config(
    app: tauri::AppHandle,
    enabled: Option<bool>,
    min_stars: Option<u32>,
) -> Result<ConfigInfo, String> {
    crate::blocking(move || {
        {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            let mut c = load_config(&conn)?;
            if let Some(e) = enabled {
                c.enabled = e;
            }
            if let Some(m) = min_stars {
                c.min_stars = m.min(1_000_000);
            }
            save_config(&conn, &c)?;
        }
        config_info(&app)
    })
    .await
}

#[tauri::command]
pub async fn skills_lib_set_token(
    app: tauri::AppHandle,
    token: Option<String>,
) -> Result<ConfigInfo, String> {
    crate::blocking(move || {
        let store = crate::secrets::default_store();
        match token.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => set_token(&store, t)?,
            None => crate::secrets::Store::delete(&store, TOKEN_KEY)?,
        }
        config_info(&app)
    })
    .await
}

#[tauri::command]
pub async fn skills_lib_search(
    app: tauri::AppHandle,
    text: String,
    refresh: bool,
) -> Result<Cached<SearchResult>, String> {
    crate::blocking(move || {
        let c = require_enabled(&app)?;
        let token = get_token(&crate::secrets::default_store());
        search(
            &UreqHttp,
            token.as_deref(),
            &cache_file(&app_root(&app)?),
            now_secs(),
            &text,
            c.min_stars,
            refresh,
        )
    })
    .await
}

#[tauri::command]
pub async fn skills_lib_detail(
    app: tauri::AppHandle,
    owner: String,
    repo: String,
    refresh: bool,
) -> Result<Cached<Detail>, String> {
    crate::blocking(move || {
        require_enabled(&app)?;
        let token = get_token(&crate::secrets::default_store());
        detail(
            &UreqHttp,
            token.as_deref(),
            &cache_file(&app_root(&app)?),
            now_secs(),
            &owner,
            &repo,
            refresh,
        )
    })
    .await
}

#[tauri::command]
pub async fn skills_lib_skill_doc(
    app: tauri::AppHandle,
    owner: String,
    repo: String,
    dir: String,
) -> Result<Cached<SkillDoc>, String> {
    crate::blocking(move || {
        require_enabled(&app)?;
        skill_doc(
            &UreqHttp,
            &cache_file(&app_root(&app)?),
            now_secs(),
            &owner,
            &repo,
            &dir,
            false,
        )
    })
    .await
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallResult {
    pub skill: InstalledSkill,
    pub audit: crate::audit::AuditItem,
}

#[tauri::command]
pub async fn skills_lib_target(input: String) -> Result<Target, String> {
    parse_target(&input)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspect {
    pub skills: Vec<SkillRef>,
    pub truncated: bool,
    /// Seuils de confirmation pour un gros skill.
    pub big_files: usize,
    pub big_bytes: u64,
}

/// Skills d'un dépôt (arbre git, mis en cache) avec taille et nombre de fichiers.
#[tauri::command]
pub async fn skills_lib_inspect(
    app: tauri::AppHandle,
    owner: String,
    repo: String,
    git_ref: Option<String>,
    path: Option<String>,
) -> Result<Inspect, String> {
    crate::blocking(move || {
        require_enabled(&app)?;
        check_repo(&owner, &repo)?;
        let git_ref = git_ref.unwrap_or_else(|| "HEAD".into());
        if !valid_ref(&git_ref) {
            return Err("BAD_TARGET".into());
        }
        let token = get_token(&crate::secrets::default_store());
        let lib = library_root(&app_root(&app)?);
        let t = tree_at(
            &UreqHttp,
            token.as_deref(),
            &cache_file_in(&lib),
            now_secs(),
            &owner,
            &repo,
            &git_ref,
            false,
        )?
        .value;
        Ok(Inspect {
            skills: skills_under(skill_dirs(&t, &repo), path.as_deref().unwrap_or("")),
            truncated: t.truncated,
            big_files: BIG_FILES,
            big_bytes: BIG_BYTES,
        })
    })
    .await
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent<'a> {
    owner: &'a str,
    repo: &'a str,
    #[serde(flatten)]
    progress: Progress,
}

#[tauri::command]
pub async fn skills_lib_install(
    app: tauri::AppHandle,
    owner: String,
    repo: String,
    git_ref: Option<String>,
    dirs: Vec<String>,
) -> Result<Vec<InstallResult>, String> {
    use tauri::Emitter;
    crate::blocking(move || {
        require_enabled(&app)?;
        let token = get_token(&crate::secrets::default_store());
        let lib = library_root(&app_root(&app)?);
        let git_ref = git_ref.unwrap_or_else(|| "HEAD".into());
        let (o, r) = (owner.clone(), repo.clone());
        let skills = install_many(
            &UreqHttp,
            token.as_deref(),
            &lib,
            now_secs(),
            &owner,
            &repo,
            &git_ref,
            &dirs,
            &mut |progress| {
                let _ = app.emit(
                    "skills-lib-progress",
                    ProgressEvent {
                        owner: &o,
                        repo: &r,
                        progress,
                    },
                );
            },
        )?;
        Ok(skills
            .into_iter()
            .map(|skill| {
                let audit =
                    crate::audit::audit_skill_dir(Path::new(&skill.dir), &skill.name, "library");
                InstallResult { skill, audit }
            })
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn skills_lib_installed(app: tauri::AppHandle) -> Result<Vec<InstalledSkill>, String> {
    crate::blocking(move || {
        let lib = library_root(&app_root(&app)?);
        Ok(installed(&lib, home().as_deref(), &project_list(&app)?))
    })
    .await
}

#[tauri::command]
pub async fn skills_lib_audit(
    app: tauri::AppHandle,
    owner: String,
    repo: String,
    skill: String,
) -> Result<crate::audit::AuditItem, String> {
    crate::blocking(move || {
        check_repo(&owner, &repo)?;
        if !valid_part(&skill) {
            return Err("Nom de skill invalide".into());
        }
        let dir = skill_dir(&library_root(&app_root(&app)?), &owner, &repo, &skill);
        if !dir.join("SKILL.md").is_file() {
            return Err("Skill non installée".into());
        }
        Ok(crate::audit::audit_skill_dir(&dir, &skill, "library"))
    })
    .await
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivationResult {
    pub path: String,
    pub audit: crate::audit::AuditItem,
    /// CLI pour lesquelles la skill est effective.
    pub effective: Vec<String>,
    pub pointer: bool,
}

pub(crate) fn scope_base(
    app: &tauri::AppHandle,
    scope: &str,
    project_id: Option<i64>,
) -> Result<PathBuf, String> {
    match (scope, project_id) {
        ("global", _) => home().ok_or_else(|| "Dossier personnel introuvable".to_string()),
        ("project", Some(id)) => project_list(app)?
            .into_iter()
            .find(|(i, _)| *i == id)
            .map(|(_, p)| p)
            .ok_or_else(|| "Projet introuvable".to_string()),
        _ => Err("Portée invalide".into()),
    }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn skills_lib_activate(
    app: tauri::AppHandle,
    owner: String,
    repo: String,
    skill: String,
    scope: String,
    project_id: Option<i64>,
    confirm_high: bool,
    agents_pointer: bool,
) -> Result<ActivationResult, String> {
    crate::blocking(move || {
        let lib = library_root(&app_root(&app)?);
        let base = scope_base(&app, &scope, project_id)?;
        let (dest, audit) =
            activate_checked(&lib, &base, now_secs(), &owner, &repo, &skill, confirm_high)?;
        let project_scope = scope == "project";
        let pointer = project_scope && agents_pointer && sync_pointer(&base, true).is_ok();
        Ok(ActivationResult {
            path: dest.to_string_lossy().into_owned(),
            audit,
            effective: effective_clis(project_scope, pointer),
            pointer,
        })
    })
    .await
}

#[tauri::command]
pub async fn skills_lib_deactivate(
    app: tauri::AppHandle,
    owner: String,
    repo: String,
    skill: String,
    scope: String,
    project_id: Option<i64>,
) -> Result<bool, String> {
    crate::blocking(move || {
        let base = scope_base(&app, &scope, project_id)?;
        let removed = deactivate(&base, &owner, &repo, &skill)?;
        if scope == "project" {
            let _ = sync_pointer(&base, false);
        }
        Ok(removed)
    })
    .await
}

#[tauri::command]
pub async fn skills_lib_remove(
    app: tauri::AppHandle,
    owner: String,
    repo: String,
    skill: String,
) -> Result<(), String> {
    crate::blocking(move || {
        let lib = library_root(&app_root(&app)?);
        remove_installed(
            &lib,
            home().as_deref(),
            &project_list(&app)?,
            &owner,
            &repo,
            &skill,
        )
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemStore;
    use serde_json::json;
    use std::cell::RefCell;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("psas-slib-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Faux client : réponses par URL, journal des requêtes.
    #[derive(Default)]
    struct Fake {
        routes: BTreeMap<String, (u16, Vec<u8>)>,
        log: RefCell<Vec<(String, String, Option<String>)>>,
    }

    impl Fake {
        fn route(self, url_part: &str, status: u16, body: &str) -> Self {
            self.route_bytes(url_part, status, body.as_bytes())
        }

        fn route_bytes(mut self, url_part: &str, status: u16, body: &[u8]) -> Self {
            self.routes
                .insert(url_part.to_string(), (status, body.to_vec()));
            self
        }
    }

    impl Http for Fake {
        fn get(&self, url: &str, accept: &str, token: Option<&str>) -> Result<Resp, String> {
            assert!(allowed_url(url), "hôte non autorisé : {url}");
            self.log.borrow_mut().push((
                url.to_string(),
                accept.to_string(),
                token.map(str::to_string),
            ));
            // Route la plus longue qui est contenue dans l'URL.
            let hit = self
                .routes
                .iter()
                .filter(|(k, _)| url.contains(k.as_str()))
                .max_by_key(|(k, _)| k.len());
            match hit {
                Some((_, (status, body))) => Ok(Resp {
                    status: *status,
                    body: body.clone(),
                    remaining: Some(50),
                    reset: Some(1_800_000_000),
                }),
                None => Ok(Resp {
                    status: 404,
                    body: vec![],
                    remaining: Some(50),
                    reset: None,
                }),
            }
        }
    }

    /// Archive `tar.gz` construite en mémoire, avec le dossier racine de GitHub.
    /// `kind` : b'0' fichier, b'5' dossier, b'2' lien symbolique, b'1' lien physique.
    fn targz_raw(entries: &[(&str, u8, &[u8])]) -> Vec<u8> {
        let mut tar_bytes = Vec::new();
        {
            let mut b = tar::Builder::new(&mut tar_bytes);
            for (path, kind, data) in entries {
                let mut h = tar::Header::new_gnu();
                // Écriture directe du nom : `set_path` refuserait `..`.
                let name = &mut h.as_old_mut().name;
                name[..path.len()].copy_from_slice(path.as_bytes());
                if *kind == b'2' || *kind == b'1' {
                    let ln = &mut h.as_old_mut().linkname;
                    ln[..data.len()].copy_from_slice(data);
                    h.set_size(0);
                } else {
                    h.set_size(if *kind == b'5' { 0 } else { data.len() as u64 });
                }
                h.set_mode(0o644);
                h.as_old_mut().linkname[..0].fill(0);
                h.set_entry_type(tar::EntryType::new(*kind));
                h.set_cksum();
                let body: &[u8] = if *kind == b'0' { data } else { &[] };
                b.append(&h, body).unwrap();
            }
            b.finish().unwrap();
        }
        use std::io::Write;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar_bytes).unwrap();
        gz.finish().unwrap()
    }

    fn targz(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut all: Vec<(String, u8, &[u8])> = vec![("tools-abc123/".into(), b'5', &[][..])];
        all.extend(
            files
                .iter()
                .map(|(p, d)| (format!("tools-abc123/{p}"), b'0', *d)),
        );
        let refs: Vec<(&str, u8, &[u8])> =
            all.iter().map(|(p, k, d)| (p.as_str(), *k, *d)).collect();
        targz_raw(&refs)
    }

    fn search_json(items: &[(&str, &str, u64)]) -> String {
        let arr: Vec<Value> = items
            .iter()
            .map(|(owner, name, stars)| {
                json!({
                    "full_name": format!("{owner}/{name}"), "name": name,
                    "owner": {"login": owner}, "description": null,
                    "stargazers_count": stars, "pushed_at": "2026-11-02T10:00:00Z",
                    "updated_at": "2026-12-01T10:00:00Z", "topics": ["claude-skills"],
                })
            })
            .collect();
        json!({"total_count": arr.len(), "items": arr}).to_string()
    }

    const TREE: &str = r#"{"sha":"x","truncated":false,"tree":[
        {"path":"README.md","type":"blob","size":10},
        {"path":"skills","type":"tree"},
        {"path":"skills/pdf/SKILL.md","type":"blob","size":60},
        {"path":"skills/pdf/scripts/run.py","type":"blob","size":20},
        {"path":"skills/pdf/../evil.txt","type":"blob","size":5},
        {"path":"skills/pdfplus/SKILL.md","type":"blob","size":60},
        {"path":"node_modules/x/SKILL.md","type":"blob","size":9}
    ]}"#;

    const SKILL_MD: &str = "---\nname: pdf\ndescription: Lit des PDF\n---\n# PDF\n";

    // ---- parsing

    #[test]
    fn parse_search_champs_et_nuls() {
        let v: Value = serde_json::from_str(&search_json(&[("acme", "skills", 120)])).unwrap();
        let r = parse_search(&v);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].full_name, "acme/skills");
        assert_eq!(r[0].stars, 120);
        assert_eq!(r[0].description, "");
        assert_eq!(r[0].updated_at, "2026-11-02T10:00:00Z");
        assert_eq!(r[0].html_url, "https://github.com/acme/skills");
        // Réponse invalide ou nom dangereux : ignoré.
        assert!(parse_search(&json!({"message": "x"})).is_empty());
        let bad = json!({"items": [{"full_name": "a/..", "name": "..", "owner": {"login": "a"}}]});
        assert!(parse_search(&bad).is_empty());
    }

    #[test]
    fn parse_tree_et_dossiers_de_skills() {
        let t = parse_tree(&serde_json::from_str(TREE).unwrap());
        assert!(!t.truncated);
        let dirs = skill_dirs(&t, "repo");
        let names: Vec<_> = dirs.iter().map(|d| d.dir.as_str()).collect();
        assert_eq!(names, ["skills/pdf", "skills/pdfplus"]);
        assert_eq!(dirs[0].folder, "pdf");
        // SKILL.md à la racine : le dossier prend le nom du dépôt.
        let root = TreeData {
            files: vec![TreeFile {
                path: "SKILL.md".into(),
                size: 1,
            }],
            truncated: true,
        };
        assert_eq!(
            skill_dirs(&root, "mon-repo"),
            vec![SkillRef {
                dir: String::new(),
                folder: "mon-repo".into(),
                files: 1,
                bytes: 1,
            }]
        );
    }

    #[test]
    fn chemins_sans_danger() {
        for ok in ["SKILL.md", "scripts/run.py", "a/b/c.txt", ".claude/x.md"] {
            assert!(safe_rel(ok), "{ok}");
        }
        for bad in [
            "",
            "../x",
            "a/../b",
            "/abs",
            "C:/x",
            "a\\b",
            "a//b",
            ".git/config",
            MARKER,
            "d/.psas-skill",
            "con.",
            "a:b",
        ] {
            assert!(!safe_rel(bad), "{bad}");
        }
    }

    // ---- réseau : en-têtes et hôtes

    #[test]
    fn aucun_en_tete_identifiant() {
        let api = format!("{API}/search/repositories?q=x");
        let h = request_headers(&api, "application/vnd.github+json", None);
        let names: Vec<_> = h.iter().map(|(k, _)| *k).collect();
        assert_eq!(names, ["Accept", "X-GitHub-Api-Version"]);
        for forbidden in [
            "Cookie",
            "Referer",
            "Origin",
            "Authorization",
            "X-Forwarded-For",
        ] {
            assert!(!names.contains(&forbidden));
        }
        // Jeton : API seulement, jamais vers raw.
        let with = request_headers(&api, "x", Some("ghp_abcdefgh"));
        assert!(
            with.iter()
                .any(|(k, v)| *k == "Authorization" && v == "Bearer ghp_abcdefgh")
        );
        let raw = request_headers(
            &format!("{RAW}/a/b/HEAD/README.md"),
            "text/plain",
            Some("ghp_abcdefgh"),
        );
        assert_eq!(raw.len(), 1);
        assert_eq!(USER_AGENT, "pocket-super-agent-station");
        assert!(!USER_AGENT.chars().any(|c| c.is_ascii_digit()));
    }

    #[test]
    fn seuls_trois_hotes_sont_autorises() {
        assert!(allowed_url(
            "https://api.github.com/search/repositories?q=a"
        ));
        assert!(allowed_url(
            "https://raw.githubusercontent.com/a/b/HEAD/x.md"
        ));
        assert!(allowed_url("https://codeload.github.com/a/b/tar.gz/HEAD"));
        for bad in [
            "http://api.github.com/x",
            "https://github.com/a/b",
            "https://api.github.com.evil.com/x",
            "https://evil.com/api.github.com",
            "https://api.github.com@evil.com/x",
            "ftp://raw.githubusercontent.com/x",
        ] {
            assert!(!allowed_url(bad), "{bad}");
        }
        assert!(UreqHttp.get("https://example.com/", "x", None).is_err());
    }

    // ---- recherche et cache

    #[test]
    fn recherche_fusionne_trie_et_met_en_cache() {
        let dir = tmp("search");
        let cache = dir.join("cache.json");
        let http = Fake::default()
            .route(
                "topic%3Aclaude-skills",
                200,
                &search_json(&[("a", "x", 10), ("b", "y", 500)]),
            )
            .route(
                "topic%3Aagent-skills",
                200,
                &search_json(&[("b", "y", 500), ("c", "z", 90)]),
            )
            .route("topic%3Aclaude-code-skills", 200, &search_json(&[]));
        let r = search(&http, None, &cache, 1_000, "pdf", 50, false).unwrap();
        let names: Vec<_> = r.value.repos.iter().map(|x| x.full_name.as_str()).collect();
        assert_eq!(names, ["b/y", "c/z", "a/x"]);
        assert!(!r.from_cache);
        assert_eq!(http.log.borrow().len(), 3);
        assert!(http.log.borrow()[0].0.contains("stars%3A%3E%3D50"));
        assert!(http.log.borrow()[0].0.contains("pdf%20topic"));
        // Deuxième appel : cache, aucune requête.
        let r2 = search(&http, None, &cache, 1_500, "PDF", 50, false).unwrap();
        assert!(r2.from_cache && !r2.stale);
        assert_eq!(r2.fetched_at, 1_000);
        assert_eq!(http.log.borrow().len(), 3);
        // Expiré : nouvelle requête ; forcé aussi.
        search(
            &http,
            None,
            &cache,
            1_000 + SEARCH_TTL + 1,
            "pdf",
            50,
            false,
        )
        .unwrap();
        assert_eq!(http.log.borrow().len(), 6);
        search(&http, None, &cache, 1_000 + SEARCH_TTL + 2, "pdf", 50, true).unwrap();
        assert_eq!(http.log.borrow().len(), 9);
        // Autre seuil : autre clé.
        search(
            &http,
            None,
            &cache,
            1_000 + SEARCH_TTL + 3,
            "pdf",
            100,
            false,
        )
        .unwrap();
        assert_eq!(http.log.borrow().len(), 12);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_perime_servi_si_le_reseau_echoue() {
        let dir = tmp("stale");
        let cache = dir.join("c.json");
        let ok = Fake::default().route("search/repositories", 200, &search_json(&[("a", "x", 70)]));
        search(&ok, None, &cache, 0, "", 50, false).unwrap();
        let limited = Fake::default().route("search/repositories", 403, "{}");
        let r = search(&limited, None, &cache, SEARCH_TTL * 5, "", 50, false).unwrap();
        assert!(r.stale && r.from_cache);
        assert_eq!(r.value.repos.len(), 1);
        // Sans cache : l'erreur remonte, avec la fin de fenêtre pour une limite.
        let e = search(
            &Fake::default().route("search/repositories", 429, "{}"),
            None,
            &dir.join("vide.json"),
            0,
            "z",
            50,
            false,
        )
        .unwrap_err();
        assert!(e.starts_with("RATE_LIMIT:"), "{e}");
        let remaining0 = Resp {
            status: 403,
            body: vec![],
            remaining: Some(0),
            reset: Some(77),
        };
        assert_eq!(status_error(&remaining0), "RATE_LIMIT:77");
        assert_eq!(
            status_error(&Resp {
                status: 401,
                body: vec![],
                remaining: None,
                reset: None
            }),
            "BAD_TOKEN"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_borne_et_robuste() {
        let dir = tmp("prune");
        let p = dir.join("c.json");
        std::fs::write(&p, "pas du json").unwrap();
        let mut c = Cache::load(&p);
        for i in 0..(MAX_CACHE_ENTRIES + 10) {
            c.entries.insert(
                format!("k{i}"),
                CacheEntry {
                    fetched_at: i as i64,
                    value: json!(1),
                },
            );
        }
        c.save(&p).unwrap();
        let c2 = Cache::load(&p);
        assert_eq!(c2.entries.len(), MAX_CACHE_ENTRIES);
        assert!(!c2.entries.contains_key("k0"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn detail_readme_et_skills() {
        let dir = tmp("detail");
        let http = Fake::default().route("git/trees/HEAD", 200, TREE).route(
            "/acme/tools/HEAD/README.md",
            200,
            "# Tools",
        );
        let d = detail(&http, None, &dir.join("c.json"), 5, "acme", "tools", false).unwrap();
        assert_eq!(d.value.readme.as_deref(), Some("# Tools"));
        assert_eq!(d.value.skills.len(), 2);
        // Dépôt invalide : refusé sans requête.
        assert!(detail(&http, None, &dir.join("c.json"), 5, "..", "x", false).is_err());
        // Le SKILL.md d'un dossier.
        let http2 = Fake::default().route("/skills/pdf/SKILL.md", 200, SKILL_MD);
        let doc = skill_doc(
            &http2,
            &dir.join("c.json"),
            5,
            "acme",
            "tools",
            "skills/pdf",
            false,
        )
        .unwrap();
        assert_eq!(
            (doc.value.name.as_str(), doc.value.description.as_str()),
            ("pdf", "Lit des PDF")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn jeton_dans_le_coffre_seulement() {
        let store = MemStore::default();
        assert!(set_token(&store, "court").is_err());
        assert!(set_token(&store, "ghp_abc def12345").is_err());
        set_token(&store, "  ghp_abcdef123456  ").unwrap();
        assert_eq!(get_token(&store).as_deref(), Some("ghp_abcdef123456"));
        // Il part vers l'API seulement : la requête de recherche le porte.
        let dir = tmp("token");
        let http = Fake::default().route("search/repositories", 200, &search_json(&[]));
        search(
            &http,
            get_token(&store).as_deref(),
            &dir.join("c.json"),
            0,
            "",
            50,
            false,
        )
        .unwrap();
        assert_eq!(http.log.borrow()[0].2.as_deref(), Some("ghp_abcdef123456"));
        // Le fichier de cache ne contient jamais le jeton.
        let cache = std::fs::read_to_string(dir.join("c.json")).unwrap();
        assert!(!cache.contains("ghp_abcdef123456"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reglages_en_base_desactives_par_defaut() {
        let conn = Connection::open_in_memory().unwrap();
        crate::settings::init(&conn).unwrap();
        let c = load_config(&conn).unwrap();
        assert!(!c.enabled);
        assert_eq!(c.min_stars, 50);
        save_config(
            &conn,
            &LibConfig {
                enabled: true,
                min_stars: 200,
            },
        )
        .unwrap();
        assert_eq!(
            load_config(&conn).unwrap(),
            LibConfig {
                enabled: true,
                min_stars: 200
            }
        );
        // Les réglages généraux ignorent cette ligne.
        assert!(crate::settings::load(&conn).is_ok());
    }

    // ---- installation, activation, désactivation

    fn archive_pdf() -> Vec<u8> {
        targz(&[
            ("README.md", b"hello"),
            ("skills/pdf/SKILL.md", SKILL_MD.as_bytes()),
            ("skills/pdf/scripts/run.py", b"print('x')"),
            ("skills/pdf/bad:name.txt", b"x"),
            ("skills/pdf/.DS_Store", b"x"),
            ("skills/pdf/node_modules/a/b.js", b"x"),
            ("skills/pdf/.git/config", b"x"),
            ("skills/pdfplus/SKILL.md", b"---\nname: pdfplus\n---\n"),
            ("autre/SKILL.md", b"---\nname: autre\n---\n"),
        ])
    }

    fn installed_fixture(root: &Path) -> (PathBuf, PathBuf, Fake) {
        let lib = root.join("data").join("skills-library");
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let http = Fake::default()
            .route("git/trees/HEAD", 200, TREE)
            .route_bytes(
                "codeload.github.com/acme/tools/tar.gz/HEAD",
                200,
                &archive_pdf(),
            );
        (lib, home, http)
    }

    #[test]
    fn installation_dans_la_bibliotheque() {
        let root = tmp("install");
        let (lib, _home, http) = installed_fixture(&root);
        let s = install(&http, None, &lib, 42, "acme", "tools", "skills/pdf").unwrap();
        assert_eq!(s.skill, "pdf");
        assert_eq!(s.name, "pdf");
        assert_eq!(s.installed_at, 42);
        let dir = lib.join("acme").join("tools").join("pdf");
        assert!(dir.join("SKILL.md").is_file());
        assert!(dir.join("scripts").join("run.py").is_file());
        assert!(!dir.join("..").join("evil.txt").exists());
        assert_eq!(s.skipped, 1, "le nom `bad:name.txt` est ignoré");
        assert!(!dir.join(".DS_Store").exists());
        assert!(!dir.join("node_modules").exists());
        assert!(!dir.join(".git").exists());
        assert!(!lib.join("acme").join("tools").join("pdfplus").exists());
        // Aucun dossier temporaire ne reste ; les données restent sous la bibliothèque.
        assert!(
            std::fs::read_dir(lib.join("acme").join("tools"))
                .unwrap()
                .flatten()
                .all(|e| !e.file_name().to_string_lossy().starts_with(".tmp"))
        );
        // Une seule archive, sans jeton.
        let log = http.log.borrow();
        let dl: Vec<_> = log
            .iter()
            .filter(|(u, _, _)| u.starts_with(CODELOAD))
            .collect();
        assert_eq!(dl.len(), 1);
        assert!(dl.iter().all(|(_, _, t)| t.is_none()));
        assert!(log.iter().all(|(u, _, _)| !u.starts_with(RAW)));
        drop(log);
        // Dossier absent de l'arbre ou dépôt invalide : refusé.
        assert!(install(&http, None, &lib, 1, "acme", "tools", "skills/inconnu").is_err());
        assert!(install(&http, None, &lib, 1, "..", "tools", "skills/pdf").is_err());
        // Échec réseau : rien de laissé.
        let cassé = Fake::default().route("git/trees/HEAD", 200, TREE).route(
            "codeload.github.com",
            500,
            "",
        );
        assert!(install(&cassé, None, &lib, 1, "acme", "tools", "skills/pdfplus").is_err());
        assert!(!lib.join("acme").join("tools").join("pdfplus").exists());
        let list = installed(&lib, None, &[]);
        assert_eq!(list.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn activation_globale_et_projet_avec_home_simule() {
        let root = tmp("activate");
        let (lib, home, http) = installed_fixture(&root);
        install(&http, None, &lib, 1, "acme", "tools", "skills/pdf").unwrap();
        let proj = root.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let projects = vec![(7, proj.clone())];

        let g = activate(&lib, &home, 10, "acme", "tools", "pdf").unwrap();
        assert_eq!(g, home.join(".claude").join("skills").join("pdf"));
        assert!(g.join("SKILL.md").is_file() && g.join("scripts").join("run.py").is_file());
        assert!(g.join(MARKER).is_file());
        let p = activate(&lib, &proj, 11, "acme", "tools", "pdf").unwrap();
        assert!(p.starts_with(proj.join(".claude").join("skills")));

        let list = installed(&lib, Some(&home), &projects);
        assert!(list[0].active_global);
        assert_eq!(list[0].active_projects, vec![7]);
        // Réactiver remplace la copie ; la bibliothèque n'est jamais modifiée.
        activate(&lib, &home, 12, "acme", "tools", "pdf").unwrap();
        assert!(
            !lib.join("acme")
                .join("tools")
                .join("pdf")
                .join(MARKER)
                .exists()
        );
        // Retirer de la bibliothèque : refusé tant qu'activée.
        assert_eq!(
            remove_installed(&lib, Some(&home), &projects, "acme", "tools", "pdf").unwrap_err(),
            "ACTIVE"
        );

        assert!(deactivate(&home, "acme", "tools", "pdf").unwrap());
        assert!(!g.exists());
        assert!(!deactivate(&home, "acme", "tools", "pdf").unwrap());
        assert!(deactivate(&proj, "acme", "tools", "pdf").unwrap());
        remove_installed(&lib, Some(&home), &projects, "acme", "tools", "pdf").unwrap();
        assert!(installed(&lib, None, &[]).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn une_skill_de_l_utilisateur_n_est_jamais_touchee() {
        let root = tmp("protect");
        let (lib, home, http) = installed_fixture(&root);
        install(&http, None, &lib, 1, "acme", "tools", "skills/pdf").unwrap();
        // Skill installée à la main (sans marqueur), même nom.
        let mine = home.join(".claude").join("skills").join("pdf");
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::write(mine.join("SKILL.md"), "---\nname: pdf\n---\nà moi").unwrap();
        assert_eq!(
            activate(&lib, &home, 1, "acme", "tools", "pdf").unwrap_err(),
            "NOT_PSAS"
        );
        assert_eq!(
            deactivate(&home, "acme", "tools", "pdf").unwrap_err(),
            "NOT_PSAS"
        );
        assert_eq!(
            std::fs::read_to_string(mine.join("SKILL.md")).unwrap(),
            "---\nname: pdf\n---\nà moi"
        );
        // Marqueur d'un autre dépôt : conflit, rien n'est supprimé.
        std::fs::remove_dir_all(&mine).unwrap();
        activate(&lib, &home, 1, "acme", "tools", "pdf").unwrap();
        assert_eq!(
            deactivate(&home, "autre", "depot", "pdf").unwrap_err(),
            "CONFLICT"
        );
        assert!(mine.join("SKILL.md").is_file());
        // Un faux marqueur illisible ne donne aucun droit de suppression.
        std::fs::write(mine.join(MARKER), "n'importe quoi").unwrap();
        assert_eq!(
            deactivate(&home, "acme", "tools", "pdf").unwrap_err(),
            "NOT_PSAS"
        );
        assert!(!is_active(&home, "acme", "tools", "pdf"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ligne_agents_md_pour_les_autres_cli() {
        let root = tmp("pointer");
        let (lib, _home, http) = installed_fixture(&root);
        install(&http, None, &lib, 1, "acme", "tools", "skills/pdf").unwrap();
        let proj = root.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(proj.join("AGENTS.md"), "# Mon projet\nRègle perso.\n").unwrap();
        activate(&lib, &proj, 1, "acme", "tools", "pdf").unwrap();
        assert!(sync_pointer(&proj, true).unwrap());
        let t = std::fs::read_to_string(proj.join("AGENTS.md")).unwrap();
        assert!(t.starts_with("# Mon projet\nRègle perso.\n"));
        assert!(t.contains("- pdf : .claude/skills/pdf/SKILL.md — Lit des PDF"));
        assert!(t.contains(SKILLS_START) && t.contains(SKILLS_END));
        assert!(!sync_pointer(&proj, true).unwrap(), "idempotent");
        deactivate(&proj, "acme", "tools", "pdf").unwrap();
        assert!(sync_pointer(&proj, false).unwrap());
        assert_eq!(
            std::fs::read_to_string(proj.join("AGENTS.md")).unwrap(),
            "# Mon projet\nRègle perso.\n"
        );
        // Sans AGENTS.md ni demande : rien n'est créé ; fichier créé puis retiré s'il est vide.
        let vide = root.join("vide");
        std::fs::create_dir_all(&vide).unwrap();
        assert!(!sync_pointer(&vide, false).unwrap());
        assert!(!vide.join("AGENTS.md").exists());
        assert_eq!(effective_clis(false, true), ["claude"]);
        assert!(effective_clis(true, true).contains(&"codex".to_string()));
        assert_eq!(effective_clis(true, false), ["claude"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    // ---- archive tar.gz

    fn targets(dirs: &[&str], root: &Path) -> Vec<(String, PathBuf)> {
        dirs.iter()
            .map(|d| (d.to_string(), root.join(d.replace('/', "_"))))
            .collect()
    }

    fn run(data: Vec<u8>, dirs: &[&str], root: &Path) -> Result<Extracted, String> {
        extract_skills(
            std::io::Cursor::new(data),
            None,
            &targets(dirs, root),
            &mut |_| {},
        )
    }

    #[test]
    fn extrait_seulement_le_bon_sous_dossier() {
        let root = tmp("extract");
        let r = run(archive_pdf(), &["skills/pdf"], &root).unwrap();
        let d = root.join("skills_pdf");
        assert!(d.join("SKILL.md").is_file());
        assert!(d.join("scripts").join("run.py").is_file());
        assert!(!d.join("README.md").exists());
        assert!(!root.join("skills_pdfplus").exists());
        assert_eq!(r.files, vec![2]);
        assert_eq!(r.skipped, vec![1]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn plusieurs_skills_en_une_archive() {
        let root = tmp("multi");
        let r = run(
            archive_pdf(),
            &["skills/pdf", "skills/pdfplus", "autre"],
            &root,
        )
        .unwrap();
        assert_eq!(r.files, vec![2, 1, 1]);
        assert!(root.join("skills_pdfplus").join("SKILL.md").is_file());
        // Le préfixe « skills/pdf » ne capte pas « skills/pdfplus ».
        assert!(
            !root
                .join("skills_pdf")
                .join("SKILL.md")
                .to_string_lossy()
                .is_empty()
        );
        assert!(!root.join("skills_pdf").join("plus").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn racine_du_depot_comme_skill() {
        let root = tmp("rootskill");
        let data = targz(&[
            ("SKILL.md", b"---\nname: x\n---\n"),
            ("a/b.md", b"b"),
            (".git/HEAD", b"x"),
        ]);
        let r = run(data, &[""], &root).unwrap();
        assert_eq!(r.files, vec![2]);
        assert!(
            root.join("_").join("a").join("b.md").is_file()
                || root.join("").join("a").join("b.md").is_file()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn anti_zip_slip_et_liens() {
        let root = tmp("slip");
        let ok = ("tools-abc/skills/pdf/SKILL.md", b'0', &b"x"[..]);
        for bad in [
            ("tools-abc/skills/pdf/../../evil.txt", b'0', &b"x"[..]),
            ("/etc/passwd", b'0', &b"x"[..]),
            ("tools-abc/skills/pdf/a/../../../x", b'0', &b"x"[..]),
            ("C:/win/x", b'0', &b"x"[..]),
            ("tools-abc/skills/pdf/lien", b'2', &b"/etc/passwd"[..]),
            (
                "tools-abc/skills/pdf/dur",
                b'1',
                &b"tools-abc/skills/pdf/SKILL.md"[..],
            ),
        ] {
            let e = run(targz_raw(&[ok, bad]), &["skills/pdf"], &root).unwrap_err();
            assert!(e.starts_with("UNSAFE_ARCHIVE:"), "{} -> {e}", bad.0);
        }
        assert!(!root.join("evil.txt").exists());
        assert!(!root.parent().unwrap().join("evil.txt").exists());
        // Un lien hors du skill choisi ne gêne pas.
        let hors = ("tools-abc/autre/lien", b'2', &b"x"[..]);
        assert!(run(targz_raw(&[ok, hors]), &["skills/pdf"], &root).is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn plafonds_et_messages_chiffres() {
        // Constantes de plafond.
        assert_eq!(MAX_FILES, 5_000);
        assert_eq!(MAX_FILE_BYTES, 20 * 1024 * 1024);
        assert_eq!(MAX_TOTAL_BYTES, 150 * 1024 * 1024);
        assert!(MAX_ARCHIVE_BYTES > MAX_TOTAL_BYTES);
        let root = tmp("limits");
        // Trop de fichiers.
        let many: Vec<(String, &[u8])> = (0..MAX_FILES + 1)
            .map(|i| (format!("s/f{i}.txt"), &b"x"[..]))
            .collect();
        let refs: Vec<(&str, &[u8])> = many.iter().map(|(p, d)| (p.as_str(), *d)).collect();
        let mut with_md = refs.clone();
        with_md.push(("s/SKILL.md", b"x"));
        let e = run(targz(&with_md), &["s"], &root).unwrap_err();
        assert_eq!(e, format!("TOO_MANY_FILES:{}:{MAX_FILES}", MAX_FILES + 1));
        // Fichier trop gros.
        let big = vec![b'a'; MAX_FILE_BYTES + 1];
        let e = run(
            targz(&[("s/SKILL.md", b"x"), ("s/gros.bin", &big)]),
            &["s"],
            &root,
        )
        .unwrap_err();
        assert_eq!(e, format!("FILE_TOO_BIG:gros.bin:{MAX_FILE_BYTES}"));
        // Fichier à la limite : accepté.
        let edge = vec![b'a'; MAX_FILE_BYTES];
        assert!(
            run(
                targz(&[("s/SKILL.md", b"x"), ("s/ok.bin", &edge)]),
                &["s"],
                &root
            )
            .is_ok()
        );
        // Total trop gros (8 fichiers de 20 Mo : 160 Mo).
        let files: Vec<(String, &[u8])> =
            (0..8).map(|i| (format!("s/{i}.bin"), &edge[..])).collect();
        let mut refs: Vec<(&str, &[u8])> = files.iter().map(|(p, d)| (p.as_str(), *d)).collect();
        refs.push(("s/SKILL.md", b"x"));
        let e = run(targz(&refs), &["s"], &root).unwrap_err();
        assert!(e.starts_with("TOO_BIG:"), "{e}");
        assert!(e.ends_with(&format!(":{MAX_TOTAL_BYTES}")));
        // Sans SKILL.md, archive illisible.
        let _ = std::fs::remove_dir_all(root.join("s"));
        assert_eq!(
            run(targz(&[("s/a.txt", b"x")]), &["s"], &root).unwrap_err(),
            "NO_SKILL_MD"
        );
        let e = run(b"pas une archive".to_vec(), &["s"], &root).unwrap_err();
        assert!(e.starts_with("ARCHIVE_INVALID:"), "{e}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn plafond_de_l_archive_telechargee() {
        // Lecteur qui dépasse le plafond sans rien allouer.
        struct Endless;
        impl std::io::Read for Endless {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                buf.fill(0x1f);
                Ok(buf.len())
            }
        }
        let root = tmp("archive-cap");
        let e = extract_skills(Endless, None, &targets(&["s"], &root), &mut |_| {}).unwrap_err();
        assert!(
            e.starts_with("ARCHIVE_INVALID:") || e.starts_with("ARCHIVE_TOO_BIG:"),
            "{e}"
        );
        // Taille annoncée trop grande : refus avant lecture.
        struct Big;
        impl Http for Big {
            fn get(&self, _: &str, _: &str, _: Option<&str>) -> Result<Resp, String> {
                Ok(Resp {
                    status: 200,
                    body: br#"{"tree":[{"path":"s/SKILL.md","type":"blob","size":1}]}"#.to_vec(),
                    remaining: None,
                    reset: None,
                })
            }
            fn open(&self, _: &str, _: &str) -> Result<Stream, String> {
                Ok(Stream {
                    status: 200,
                    length: Some(MAX_ARCHIVE_BYTES + 1),
                    reader: Box::new(std::io::empty()),
                })
            }
        }
        let lib = root.join("lib");
        let e = install_many(
            &Big,
            None,
            &lib,
            1,
            "a",
            "b",
            "HEAD",
            &["s".into()],
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(
            e,
            format!(
                "ARCHIVE_TOO_BIG:{}:{MAX_ARCHIVE_BYTES}",
                MAX_ARCHIVE_BYTES + 1
            )
        );
        assert!(!lib.join("a").join("b").join("s").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn preflight_depuis_l_arbre_donne_les_chiffres() {
        let tree = format!(
            r#"{{"tree":[{{"path":"s/SKILL.md","type":"blob","size":1}},{{"path":"s/g.bin","type":"blob","size":{}}}]}}"#,
            MAX_TOTAL_BYTES + 5
        );
        let http = Fake::default().route("git/trees/HEAD", 200, &tree);
        let root = tmp("preflight");
        let e = install_many(
            &http,
            None,
            &root,
            1,
            "a",
            "b",
            "HEAD",
            &["s".into()],
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(
            e,
            format!("TOO_BIG:{}:{MAX_TOTAL_BYTES}", MAX_TOTAL_BYTES + 6)
        );
        assert!(
            http.log
                .borrow()
                .iter()
                .all(|(u, _, _)| !u.starts_with(CODELOAD))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn statistiques_par_skill_et_ignores() {
        let t = TreeData {
            files: [
                "s/SKILL.md",
                "s/a/b.md",
                "s/.git/x",
                "s/node_modules/y",
                "s/.DS_Store",
                "o/SKILL.md",
            ]
            .iter()
            .map(|p| TreeFile {
                path: (*p).into(),
                size: 10,
            })
            .collect(),
            truncated: false,
        };
        let d = skill_dirs(&t, "r");
        assert_eq!((d[0].dir.as_str(), d[0].files, d[0].bytes), ("o", 1, 10));
        assert_eq!((d[1].dir.as_str(), d[1].files, d[1].bytes), ("s", 2, 20));
    }

    #[test]
    fn saisie_github_sous_toutes_ses_formes() {
        let t = |o: &str, r: &str, g: &str, p: &str| Target {
            owner: o.into(),
            repo: r.into(),
            git_ref: g.into(),
            path: p.into(),
        };
        assert_eq!(
            parse_target("leonxlnx/taste-skill").unwrap(),
            t("leonxlnx", "taste-skill", "HEAD", "")
        );
        assert_eq!(
            parse_target("  https://github.com/leonxlnx/taste-skill/  ").unwrap(),
            t("leonxlnx", "taste-skill", "HEAD", "")
        );
        assert_eq!(
            parse_target("github.com/a/b.git").unwrap(),
            t("a", "b", "HEAD", "")
        );
        assert_eq!(
            parse_target("https://github.com/a/b/tree/main/skills/pdf").unwrap(),
            t("a", "b", "main", "skills/pdf")
        );
        assert_eq!(
            parse_target("https://github.com/a/b/blob/v1.2/skills/pdf/SKILL.md?plain=1#L3")
                .unwrap(),
            t("a", "b", "v1.2", "skills/pdf")
        );
        assert_eq!(
            parse_target("https://github.com/a/b/tree/main").unwrap(),
            t("a", "b", "main", "")
        );
        for bad in [
            "",
            "a",
            "https://gitlab.com/a/b",
            "https://evil.com/github.com/a/b",
            "a/..",
            "../b",
            "https://github.com/a/b/issues/3",
            "a/b/tree/--upload-pack/x",
            "a/b/tree/main/../x",
            "a b/c",
        ] {
            assert_eq!(parse_target(bad).unwrap_err(), "BAD_TARGET", "{bad}");
        }
        let s = |d: &str| SkillRef {
            dir: d.into(),
            folder: "x".into(),
            files: 0,
            bytes: 0,
        };
        let all = vec![s("skills/pdf"), s("skills/pdfplus"), s("other")];
        let under: Vec<_> = skills_under(all.clone(), "skills/pdf")
            .into_iter()
            .map(|x| x.dir)
            .collect();
        assert_eq!(under, ["skills/pdf"]);
        assert_eq!(skills_under(all.clone(), "skills").len(), 2);
        assert_eq!(skills_under(all, "").len(), 3);
    }

    #[test]
    fn references_git_valides() {
        for ok in ["HEAD", "main", "v1.2.3", "feature/x"] {
            assert!(valid_ref(ok), "{ok}");
        }
        for bad in [
            "", "-x", "/a", "a/", "a..b", "a//b", ".hidden", "a b", "a;b",
        ] {
            assert!(!valid_ref(bad), "{bad}");
        }
    }
}
