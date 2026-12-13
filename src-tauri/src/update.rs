//! Mise à jour automatique signée (M12.1, idée 82).
//!
//! Trois modes (réglage `updateMode`) : ne pas vérifier, prévenir (défaut :
//! rien n'est installé sans clic), installer seul (téléchargement en arrière-plan,
//! installation au prochain redémarrage ou sur demande). Seul `github.com` est
//! contacté, sans aucune donnée envoyée ; la signature est vérifiée par l'updater.
//! Tant que la clé publique de `tauri.conf.json` est le gabarit
//! (`PLACEHOLDER_*`), tout est inerte : aucune requête.
//!
//! L'état (à jour / disponible / téléchargement / prêt / erreur) est une machine
//! pure (`next`), la planification aussi (`due`) ; le client réseau est un trait,
//! remplaçable par un faux dans les tests.

use crate::settings::UpdateMode;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;

/// Intervalle entre deux vérifications tant que l'app reste ouverte.
pub const CHECK_INTERVAL_SECS: u64 = 6 * 3600;
/// Période à laquelle le planificateur réévalue le réglage (aucun réseau).
const TICK_SECS: u64 = 60;
/// Préfixe de la clé publique de gabarit dans `tauri.conf.json`.
const PLACEHOLDER_PREFIX: &str = "PLACEHOLDER_";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", tag = "status")]
pub enum UpdateState {
    /// Clé publique non renseignée : mises à jour désactivées.
    Disabled,
    /// Déjà à jour (ou pas encore vérifié).
    UpToDate,
    /// Version plus récente disponible.
    Available {
        version: String,
        current: String,
        notes: Option<String>,
    },
    /// Téléchargement en cours.
    Downloading {
        version: String,
        current: String,
        notes: Option<String>,
        percent: u8,
    },
    /// Téléchargée et vérifiée : s'installe au redémarrage.
    Ready {
        version: String,
        current: String,
        notes: Option<String>,
    },
    Error {
        message: String,
    },
}

/// Version trouvée par le client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub version: String,
    pub current: String,
    pub notes: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Event {
    Checked(Result<Option<Found>, String>),
    Progress { downloaded: u64, total: Option<u64> },
    Downloaded,
    Failed(String),
}

impl UpdateState {
    fn found(&self) -> Option<Found> {
        match self {
            Self::Available {
                version,
                current,
                notes,
            }
            | Self::Downloading {
                version,
                current,
                notes,
                ..
            }
            | Self::Ready {
                version,
                current,
                notes,
            } => Some(Found {
                version: version.clone(),
                current: current.clone(),
                notes: notes.clone(),
            }),
            _ => None,
        }
    }

    fn busy(&self) -> bool {
        matches!(self, Self::Downloading { .. } | Self::Ready { .. })
    }
}

/// Transition de la machine à états.
pub fn next(state: &UpdateState, ev: Event) -> UpdateState {
    match ev {
        // Une mise à jour en cours de téléchargement ou prête n'est jamais perdue.
        Event::Checked(Ok(None)) if state.busy() => state.clone(),
        Event::Checked(Err(_)) if state.busy() => state.clone(),
        Event::Checked(Ok(None)) => UpdateState::UpToDate,
        Event::Checked(Err(message)) => UpdateState::Error { message },
        Event::Checked(Ok(Some(f))) => match state.found() {
            Some(old) if state.busy() && old.version == f.version => state.clone(),
            _ => UpdateState::Available {
                version: f.version,
                current: f.current,
                notes: f.notes,
            },
        },
        Event::Progress { downloaded, total } => match state.found() {
            Some(f) => {
                let percent = match (total, state) {
                    (Some(t), _) if t > 0 => (downloaded.saturating_mul(100) / t).min(100) as u8,
                    (_, UpdateState::Downloading { percent, .. }) => *percent,
                    _ => 0,
                };
                UpdateState::Downloading {
                    version: f.version,
                    current: f.current,
                    notes: f.notes,
                    percent,
                }
            }
            None => state.clone(),
        },
        Event::Downloaded => match state.found() {
            Some(f) => UpdateState::Ready {
                version: f.version,
                current: f.current,
                notes: f.notes,
            },
            None => state.clone(),
        },
        Event::Failed(message) => UpdateState::Error { message },
    }
}

/// Planification : faut-il lancer une vérification maintenant ?
/// `last` et `now` en secondes ; aucune vérification si le mode est « ne pas
/// vérifier », si les mises à jour sont inertes, ou si une version est déjà
/// en téléchargement ou prête.
pub fn due(
    mode: UpdateMode,
    enabled: bool,
    last: Option<u64>,
    now: u64,
    state: &UpdateState,
) -> bool {
    if mode == UpdateMode::Off || !enabled || state.busy() {
        return false;
    }
    last.is_none_or(|l| now.saturating_sub(l) >= CHECK_INTERVAL_SECS)
}

/// Client de mise à jour : réseau réel en production, faux dans les tests.
#[allow(async_fn_in_trait)]
pub trait UpdateClient {
    async fn check(&self) -> Result<Option<Found>, String>;
    /// Télécharge et vérifie la version trouvée ; `progress(téléchargé, total)`.
    async fn download(&self, progress: &(dyn Fn(u64, Option<u64>) + Sync)) -> Result<(), String>;
}

fn publish(
    shared: &Mutex<UpdateState>,
    emit: &(dyn Fn(&UpdateState) + Sync),
    ev: Event,
) -> UpdateState {
    let mut g = shared.lock().unwrap_or_else(|e| e.into_inner());
    let n = next(&g, ev);
    if *g != n {
        *g = n.clone();
        emit(&n);
    }
    n
}

/// Cherche une mise à jour ; en mode « installer seul », la télécharge aussitôt.
pub async fn check_cycle<C: UpdateClient>(
    client: &C,
    mode: UpdateMode,
    shared: &Mutex<UpdateState>,
    emit: &(dyn Fn(&UpdateState) + Sync),
) -> UpdateState {
    let s = publish(shared, emit, Event::Checked(client.check().await));
    if mode == UpdateMode::Auto && matches!(s, UpdateState::Available { .. }) {
        return download_cycle(client, shared, emit).await;
    }
    s
}

/// Télécharge la version annoncée (état `Available`) jusqu'à `Ready`.
pub async fn download_cycle<C: UpdateClient>(
    client: &C,
    shared: &Mutex<UpdateState>,
    emit: &(dyn Fn(&UpdateState) + Sync),
) -> UpdateState {
    publish(
        shared,
        emit,
        Event::Progress {
            downloaded: 0,
            total: None,
        },
    );
    let progress = |downloaded, total| {
        publish(shared, emit, Event::Progress { downloaded, total });
    };
    match client.download(&progress).await {
        Ok(()) => publish(shared, emit, Event::Downloaded),
        Err(m) => publish(shared, emit, Event::Failed(m)),
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// État partagé géré par Tauri.
#[derive(Default)]
pub struct UpdateRuntime {
    state: Mutex<Option<UpdateState>>,
    last_check: Mutex<Option<u64>>,
    found: Mutex<Option<tauri_plugin_updater::Update>>,
    bytes: Mutex<Option<Vec<u8>>>,
    /// Garde-fou : une seule opération réseau à la fois.
    busy: tokio_free_flag::Flag,
}

mod tokio_free_flag {
    use std::sync::atomic::{AtomicBool, Ordering};
    #[derive(Default)]
    pub struct Flag(AtomicBool);
    impl Flag {
        /// Prend le drapeau ; faux s'il est déjà pris.
        pub fn take(&self) -> bool {
            !self.0.swap(true, Ordering::SeqCst)
        }
        pub fn release(&self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }
}

/// Vrai si la clé publique est absente, vide ou le gabarit.
pub fn is_placeholder(pubkey: Option<&str>) -> bool {
    pubkey.is_none_or(|k| {
        let k = k.trim();
        k.is_empty() || k.starts_with(PLACEHOLDER_PREFIX)
    })
}

fn configured_pubkey(app: &tauri::AppHandle) -> Option<String> {
    app.config()
        .plugins
        .0
        .get("updater")
        .and_then(|v| v.get("pubkey"))
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

fn enabled(app: &tauri::AppHandle) -> bool {
    !is_placeholder(configured_pubkey(app).as_deref())
}

struct TauriClient<'a> {
    app: &'a tauri::AppHandle,
}

impl UpdateClient for TauriClient<'_> {
    async fn check(&self) -> Result<Option<Found>, String> {
        let updater = self.app.updater().map_err(|e| e.to_string())?;
        let found = updater.check().await.map_err(|e| e.to_string())?;
        let rt = self.app.state::<UpdateRuntime>();
        let out = found.as_ref().map(|u| Found {
            version: u.version.clone(),
            current: u.current_version.clone(),
            notes: u.body.clone().filter(|b| !b.trim().is_empty()),
        });
        *rt.found.lock().map_err(|e| e.to_string())? = found;
        Ok(out)
    }

    async fn download(&self, progress: &(dyn Fn(u64, Option<u64>) + Sync)) -> Result<(), String> {
        let rt = self.app.state::<UpdateRuntime>();
        let update = rt
            .found
            .lock()
            .map_err(|e| e.to_string())?
            .clone()
            .ok_or("Aucune mise à jour à télécharger")?;
        let mut done: u64 = 0;
        let bytes = update
            .download(
                |chunk, total| {
                    done += chunk as u64;
                    progress(done, total);
                },
                || {},
            )
            .await
            .map_err(|e| e.to_string())?;
        *rt.bytes.lock().map_err(|e| e.to_string())? = Some(bytes);
        Ok(())
    }
}

fn mode_of(app: &tauri::AppHandle) -> UpdateMode {
    let db = app.state::<crate::projects::Db>();
    db.0.lock()
        .ok()
        .and_then(|c| crate::settings::load(&c).ok())
        .map_or(UpdateMode::Notify, |s| s.update_mode)
}

fn current_state(app: &tauri::AppHandle) -> UpdateState {
    let rt = app.state::<UpdateRuntime>();
    let mut g = rt.state.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(|| {
        if enabled(app) {
            UpdateState::UpToDate
        } else {
            UpdateState::Disabled
        }
    })
    .clone()
}

type Emit = Box<dyn Fn(&UpdateState) + Sync + Send>;

/// État partagé du cycle et émetteur d'événements `update-state`.
fn cycle_ctx(app: &tauri::AppHandle) -> (Mutex<UpdateState>, Emit) {
    let handle = app.clone();
    let emit = move |s: &UpdateState| {
        let rt = handle.state::<UpdateRuntime>();
        *rt.state.lock().unwrap_or_else(|e| e.into_inner()) = Some(s.clone());
        let _ = handle.emit("update-state", s);
    };
    (Mutex::new(current_state(app)), Box::new(emit))
}

async fn run_check(app: &tauri::AppHandle) -> UpdateState {
    if !enabled(app) {
        return UpdateState::Disabled;
    }
    let rt = app.state::<UpdateRuntime>();
    if !rt.busy.take() {
        return current_state(app);
    }
    let mode = mode_of(app);
    let client = TauriClient { app };
    let (shared, emit) = cycle_ctx(app);
    let s = check_cycle(&client, mode, &shared, &*emit).await;
    *rt.last_check.lock().unwrap_or_else(|e| e.into_inner()) = Some(now_secs());
    rt.busy.release();
    s
}

/// État courant (sans réseau).
#[tauri::command]
pub fn update_state(app: tauri::AppHandle) -> UpdateState {
    current_state(&app)
}

/// Recherche une mise à jour (clic de l'utilisateur, quel que soit le mode).
#[tauri::command]
pub async fn update_check(app: tauri::AppHandle) -> Result<UpdateState, String> {
    Ok(run_check(&app).await)
}

/// Télécharge si besoin, installe puis redémarre. L'UI a demandé confirmation.
#[tauri::command]
pub async fn update_install(app: tauri::AppHandle) -> Result<(), String> {
    if !enabled(&app) {
        return Err("Mises à jour désactivées (clé publique non renseignée)".into());
    }
    let rt = app.state::<UpdateRuntime>();
    if matches!(current_state(&app), UpdateState::Available { .. }) {
        if !rt.busy.take() {
            return Err("Une opération de mise à jour est déjà en cours".into());
        }
        let client = TauriClient { app: &app };
        let (shared, emit) = cycle_ctx(&app);
        let s = download_cycle(&client, &shared, &*emit).await;
        rt.busy.release();
        if let UpdateState::Error { message } = s {
            return Err(message);
        }
    }
    install_ready(&app)?;
    app.restart();
}

/// Installe la mise à jour téléchargée (sous Windows, l'installateur ferme l'app).
fn install_ready(app: &tauri::AppHandle) -> Result<(), String> {
    let rt = app.state::<UpdateRuntime>();
    let update = rt.found.lock().map_err(|e| e.to_string())?.clone();
    let bytes = rt.bytes.lock().map_err(|e| e.to_string())?.take();
    match (update, bytes) {
        (Some(u), Some(b)) => u.install(b).map_err(|e| e.to_string()),
        _ => Err("Aucune mise à jour téléchargée".into()),
    }
}

/// À la fermeture de l'app : en mode « installer seul », installe la version prête.
pub fn install_on_exit(app: &tauri::AppHandle) {
    if mode_of(app) == UpdateMode::Auto && matches!(current_state(app), UpdateState::Ready { .. }) {
        let _ = install_ready(app);
    }
}

/// Point d'injection de test (build debug seulement) : impose un état.
#[tauri::command]
pub fn update_debug_inject(app: tauri::AppHandle, state: UpdateState) -> Result<(), String> {
    if !cfg!(debug_assertions) {
        return Err("Réservé aux builds de développement".into());
    }
    let rt = app.state::<UpdateRuntime>();
    *rt.state.lock().map_err(|e| e.to_string())? = Some(state.clone());
    *rt.last_check.lock().map_err(|e| e.to_string())? = Some(now_secs());
    let _ = app.emit("update-state", state);
    Ok(())
}

/// Planificateur : vérification au démarrage puis toutes les 6 h, selon le mode
/// (relu à chaque tick : un changement de réglage s'applique en une minute).
pub fn start(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        loop {
            let (mode, last) = {
                let rt = app.state::<UpdateRuntime>();
                let last = *rt.last_check.lock().unwrap_or_else(|e| e.into_inner());
                (mode_of(&app), last)
            };
            if due(mode, enabled(&app), last, now_secs(), &current_state(&app)) {
                tauri::async_runtime::block_on(run_check(&app));
            }
            std::thread::sleep(Duration::from_secs(TICK_SECS));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn found(v: &str) -> Found {
        Found {
            version: v.into(),
            current: "0.1.0".into(),
            notes: Some("Notes".into()),
        }
    }

    fn available(v: &str) -> UpdateState {
        next(&UpdateState::UpToDate, Event::Checked(Ok(Some(found(v)))))
    }

    #[test]
    fn gabarit_detecte() {
        assert!(is_placeholder(None));
        assert!(is_placeholder(Some("  ")));
        assert!(is_placeholder(Some("PLACEHOLDER_COLLER_LA_CLE_PUBLIQUE")));
        assert!(!is_placeholder(Some(
            "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWdu"
        )));
    }

    #[test]
    fn gabarit_du_depot() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let key = conf["plugins"]["updater"]["pubkey"].as_str();
        assert!(key.is_some(), "clé publique absente de tauri.conf.json");
    }

    #[test]
    fn transitions_nominales() {
        let s = available("0.2.0");
        assert!(matches!(&s, UpdateState::Available { version, .. } if version == "0.2.0"));
        let s = next(
            &s,
            Event::Progress {
                downloaded: 50,
                total: Some(200),
            },
        );
        assert!(matches!(s, UpdateState::Downloading { percent: 25, .. }));
        // Total inconnu : le pourcentage précédent est conservé.
        let s = next(
            &s,
            Event::Progress {
                downloaded: 80,
                total: None,
            },
        );
        assert!(matches!(s, UpdateState::Downloading { percent: 25, .. }));
        let s = next(&s, Event::Downloaded);
        assert!(
            matches!(&s, UpdateState::Ready { notes, .. } if notes.as_deref() == Some("Notes"))
        );
    }

    #[test]
    fn a_jour_et_erreur() {
        assert_eq!(
            next(&available("0.2.0"), Event::Checked(Ok(None))),
            UpdateState::UpToDate
        );
        assert_eq!(
            next(&UpdateState::UpToDate, Event::Checked(Err("réseau".into()))),
            UpdateState::Error {
                message: "réseau".into()
            }
        );
    }

    #[test]
    fn une_version_prete_n_est_pas_perdue() {
        let ready = next(&available("0.2.0"), Event::Downloaded);
        assert_eq!(next(&ready, Event::Checked(Ok(None))), ready);
        assert_eq!(next(&ready, Event::Checked(Err("x".into()))), ready);
        assert_eq!(
            next(&ready, Event::Checked(Ok(Some(found("0.2.0"))))),
            ready
        );
        // Une version encore plus récente remplace celle qui est prête.
        assert!(matches!(
            next(&ready, Event::Checked(Ok(Some(found("0.3.0"))))),
            UpdateState::Available { version, .. } if version == "0.3.0"
        ));
        // Le pourcentage ne dépasse jamais 100.
        let d = next(
            &available("0.2.0"),
            Event::Progress {
                downloaded: 900,
                total: Some(100),
            },
        );
        assert!(matches!(d, UpdateState::Downloading { percent: 100, .. }));
    }

    #[test]
    fn planification() {
        let idle = UpdateState::UpToDate;
        let on = UpdateMode::Notify;
        let t = CHECK_INTERVAL_SECS;
        assert!(due(on, true, None, 1000, &idle), "au démarrage");
        assert!(!due(on, true, Some(1000), 1000 + t - 1, &idle));
        assert!(due(on, true, Some(1000), 1000 + t, &idle), "toutes les 6 h");
        assert!(due(UpdateMode::Auto, true, None, 0, &idle));
        assert!(
            !due(UpdateMode::Off, true, None, 0, &idle),
            "ne pas vérifier"
        );
        assert!(!due(on, false, None, 0, &idle), "clé de gabarit : inerte");
        let ready = next(&available("0.2.0"), Event::Downloaded);
        assert!(!due(on, true, None, 0, &ready), "déjà prête");
    }

    /// Faux client : aucune requête réseau.
    struct Fake {
        check: Result<Option<Found>, String>,
        download: Result<(), String>,
        downloads: AtomicUsize,
    }

    impl UpdateClient for Fake {
        async fn check(&self) -> Result<Option<Found>, String> {
            self.check.clone()
        }
        async fn download(
            &self,
            progress: &(dyn Fn(u64, Option<u64>) + Sync),
        ) -> Result<(), String> {
            self.downloads.fetch_add(1, Ordering::SeqCst);
            progress(10, Some(100));
            progress(100, Some(100));
            self.download.clone()
        }
    }

    fn fake(v: Option<&str>, download: Result<(), String>) -> Fake {
        Fake {
            check: Ok(v.map(found)),
            download,
            downloads: AtomicUsize::new(0),
        }
    }

    fn run(mode: UpdateMode, c: &Fake) -> (UpdateState, Vec<UpdateState>) {
        let shared = Mutex::new(UpdateState::UpToDate);
        let log = Mutex::new(Vec::new());
        let emit = |s: &UpdateState| log.lock().unwrap().push(s.clone());
        let s = tauri::async_runtime::block_on(check_cycle(c, mode, &shared, &emit));
        (s, log.into_inner().unwrap())
    }

    #[test]
    fn mode_prevenir_ne_telecharge_pas() {
        let c = fake(Some("0.2.0"), Ok(()));
        let (s, log) = run(UpdateMode::Notify, &c);
        assert!(matches!(s, UpdateState::Available { .. }));
        assert_eq!(c.downloads.load(Ordering::SeqCst), 0);
        assert_eq!(log.len(), 1);
    }

    #[test]
    fn mode_auto_telecharge_jusqu_a_pret() {
        let c = fake(Some("0.2.0"), Ok(()));
        let (s, log) = run(UpdateMode::Auto, &c);
        assert!(matches!(s, UpdateState::Ready { .. }));
        assert_eq!(c.downloads.load(Ordering::SeqCst), 1);
        assert!(
            log.iter()
                .any(|s| matches!(s, UpdateState::Downloading { percent: 10, .. }))
        );
    }

    #[test]
    fn echec_de_telechargement_et_a_jour() {
        let c = fake(Some("0.2.0"), Err("signature invalide".into()));
        let (s, _) = run(UpdateMode::Auto, &c);
        assert_eq!(
            s,
            UpdateState::Error {
                message: "signature invalide".into()
            }
        );
        let c = fake(None, Ok(()));
        let (s, log) = run(UpdateMode::Auto, &c);
        assert_eq!(s, UpdateState::UpToDate);
        assert!(log.is_empty(), "pas de changement : aucun événement");
    }
}
