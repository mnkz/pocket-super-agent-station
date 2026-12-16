//! Alertes : fin de session, attente probable, dérive de consommation.
//! Notification système si la fenêtre n'a pas le focus, sinon événement
//! `alert` affiché en toast par l'interface. L'historique (100 dernières)
//! reste en mémoire.

use crate::chat::{self, ChatMessage};
use crate::settings::{self, Language, Notifications};
use crate::terminal::{SessionInfo, Status, Terminals};
use crate::toast;
use crate::usage::paths::Resolver;
use crate::usage::{ingest, quota};
use rusqlite::Connection;
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

const HISTORY_CAP: usize = 100;
const DRIFT_WINDOW_MS: i64 = 10 * 60_000;
const QUOTA_LEVELS: [u8; 2] = [75, 90];
/// Marge avant de réarmer une alerte de quota ou de débit.
const QUOTA_HYSTERESIS: f64 = 5.0;
const RATE_REARM: f64 = 0.8;
const APP_TITLE: &str = "Pocket Super Agent Station";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AlertKind {
    SessionEnd,
    Waiting,
    Drift,
    Quota,
    /// L'orchestrateur pose une question (outil MCP `ask_user`).
    Ask,
    /// Budget en dollars d'un agent ou du jour : 80 % ou 100 %.
    Budget,
    /// Épuisement d'une fenêtre de quota prévu avant sa remise à zéro.
    Pace,
    /// Deux agents ont des changements qui ne fusionnent pas.
    Conflict,
    /// Rapport de nuit prêt (mode nuit).
    Night,
    /// L'écran de confiance de la CLI attend la décision de l'utilisateur.
    Trust,
    /// Une CLI attend une permission d'outil (écran détecté dans la sortie).
    Permission,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Alert {
    pub id: u64,
    /// Millisecondes depuis l'epoch.
    pub ts: i64,
    pub kind: AlertKind,
    pub agent_id: Option<i64>,
    /// Nom de l'agent (ou du CLI pour un quota).
    pub agent: String,
    pub message: String,
    /// Vrai pour une fin de session en échec.
    pub failed: bool,
    /// Lue par l'utilisateur (cloche ouverte ou alerte ouverte) : ne compte plus.
    pub read: bool,
}

// ---------- Machines à états (pures, testées) ----------

/// Silence d'une session : une seule alerte par période de silence, réarmée
/// par de la nouvelle sortie ou de la saisie.
#[derive(Debug, Default, Clone, Copy)]
pub struct Silence {
    has_output: bool,
    last_ms: i64,
    alerted: bool,
}

impl Silence {
    pub fn output(&mut self, now: i64) {
        self.has_output = true;
        self.last_ms = now;
        self.alerted = false;
    }

    pub fn input(&mut self, now: i64) {
        self.last_ms = now;
        self.alerted = false;
    }

    /// Durée du silence en ms ; None tant qu'aucune sortie n'a eu lieu.
    pub fn idle_ms(&self, now: i64) -> Option<i64> {
        self.has_output.then(|| now - self.last_ms)
    }

    /// Vrai une seule fois quand le silence atteint `threshold_ms`.
    pub fn check(&mut self, now: i64, threshold_ms: i64) -> bool {
        if self.has_output && !self.alerted && now - self.last_ms >= threshold_ms {
            self.alerted = true;
            true
        } else {
            false
        }
    }
}

/// Sessions terminées pas encore signalées ; oublie celles qui ont disparu.
pub fn newly_ended(reported: &mut HashSet<u32>, list: &[SessionInfo]) -> Vec<SessionInfo> {
    let present: HashSet<u32> = list.iter().map(|s| s.session_id).collect();
    reported.retain(|id| present.contains(id));
    list.iter()
        .filter(|s| s.status == Status::Exited && reported.insert(s.session_id))
        .cloned()
        .collect()
}

#[derive(Debug, Default)]
pub struct DriftState {
    primed: bool,
    over: HashSet<i64>,
    quota_levels: HashMap<String, u8>,
    /// Fenêtres dont l'épuisement anticipé a déjà été signalé.
    pace_alerted: HashSet<String>,
}

fn level_for(percent: f64) -> u8 {
    QUOTA_LEVELS
        .iter()
        .rev()
        .find(|l| percent >= f64::from(**l))
        .copied()
        .unwrap_or(0)
}

impl DriftState {
    /// Agents qui viennent de dépasser le seuil (une fois, réarmé sous 80 % du seuil).
    pub fn update_rates(&mut self, tokens: &HashMap<i64, i64>, threshold: u64) -> Vec<i64> {
        let thr = threshold as f64;
        self.over
            .retain(|a| tokens.get(a).is_some_and(|t| *t as f64 >= thr * RATE_REARM));
        let mut crossed: Vec<i64> = tokens
            .iter()
            .filter(|(a, t)| **t as f64 > thr && self.over.insert(**a))
            .map(|(a, _)| *a)
            .collect();
        crossed.sort_unstable();
        crossed
    }

    /// Fenêtres dont l'épuisement vient de passer avant leur remise à zéro :
    /// une alerte par fenêtre, réarmée quand la prévision redevient sûre ou
    /// que la fenêtre change (la clé porte l'heure de remise à zéro).
    pub fn update_pace(&mut self, items: &[(String, bool)]) -> Vec<usize> {
        let at_risk: HashSet<&String> = items.iter().filter(|(_, r)| *r).map(|(k, _)| k).collect();
        self.pace_alerted.retain(|k| at_risk.contains(k));
        items
            .iter()
            .enumerate()
            .filter(|(_, (k, risk))| *risk && self.pace_alerted.insert(k.clone()))
            .map(|(i, _)| i)
            .collect()
    }

    /// Franchissements de 75 % puis 90 % : indice dans `items` et palier atteint.
    pub fn update_quotas(&mut self, items: &[(String, f64)]) -> Vec<(usize, u8)> {
        let keys: HashSet<&String> = items.iter().map(|(k, _)| k).collect();
        self.quota_levels.retain(|k, _| keys.contains(k));
        let mut out = Vec::new();
        for (i, (key, percent)) in items.iter().enumerate() {
            let stored = self.quota_levels.entry(key.clone()).or_insert(0);
            let now = level_for(*percent);
            if now > *stored {
                out.push((i, now));
                *stored = now;
            } else {
                // Descend seulement avec une marge : pas de rebond autour d'un seuil.
                let lowered = level_for(*percent + QUOTA_HYSTERESIS);
                if lowered < *stored {
                    *stored = lowered;
                }
            }
        }
        out
    }
}

/// Tokens hors lecture cache des 10 dernières minutes, par agent.
pub fn agent_window_tokens(
    conn: &Connection,
    resolver: &Resolver,
    now: i64,
) -> Result<HashMap<i64, i64>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT cwd, SUM(input + output + cache_write) FROM usage_events
             WHERE ts > ?1 AND ts <= ?2 GROUP BY cwd",
        )
        .map_err(crate::usage::store::db_err)?;
    let rows = stmt
        .query_map([now - DRIFT_WINDOW_MS, now], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })
        .map_err(crate::usage::store::db_err)?;
    let mut out: HashMap<i64, i64> = HashMap::new();
    for row in rows {
        let (cwd, t) = row.map_err(crate::usage::store::db_err)?;
        if let Some(a) = resolver.owner(&cwd).agent_id {
            *out.entry(a).or_default() += t;
        }
    }
    Ok(out)
}

// ---------- Messages ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lang {
    Fr,
    En,
}

fn lang_of(l: Language) -> Lang {
    match l {
        Language::Fr => Lang::Fr,
        Language::En => Lang::En,
        Language::System => {
            let sys = ["LC_ALL", "LANG"]
                .iter()
                .find_map(|k| std::env::var(k).ok())
                .unwrap_or_default();
            if sys.to_lowercase().starts_with("en") {
                Lang::En
            } else {
                Lang::Fr
            }
        }
    }
}

/// Vrai si la langue effective de l'interface est l'anglais.
pub(crate) fn is_english(l: Language) -> bool {
    lang_of(l) == Lang::En
}

fn msg_end(l: Lang, agent: &str, code: Option<u32>) -> String {
    match (l, code) {
        (Lang::Fr, Some(0)) => format!("{agent} a fini"),
        (Lang::En, Some(0)) => format!("{agent} finished"),
        (Lang::Fr, Some(n)) => format!("{agent} a échoué (code {n})"),
        (Lang::En, Some(n)) => format!("{agent} failed (code {n})"),
        (Lang::Fr, None) => format!("{agent} a échoué"),
        (Lang::En, None) => format!("{agent} failed"),
    }
}

fn msg_waiting(l: Lang, agent: &str) -> String {
    match l {
        Lang::Fr => format!("{agent} attend peut-être ta réponse"),
        Lang::En => format!("{agent} may be waiting for your reply"),
    }
}

fn msg_ask(l: Lang, agent: &str, question: &str) -> String {
    let q: String = question.chars().take(120).collect();
    let q = if question.chars().count() > 120 {
        format!("{q}…")
    } else {
        q
    };
    match l {
        Lang::Fr => format!("{agent} attend ta réponse : {q}"),
        Lang::En => format!("{agent} is waiting for your answer: {q}"),
    }
}

fn msg_rate(l: Lang, agent: &str, tokens: i64) -> String {
    match l {
        Lang::Fr => format!("{agent} consomme beaucoup : {tokens} tokens en 10 min"),
        Lang::En => format!("{agent} is burning tokens: {tokens} in 10 min"),
    }
}

fn msg_quota(l: Lang, cli: &str, label: &str, level: u8) -> String {
    match l {
        Lang::Fr => format!("Quota {cli} ({label}) : {level} % atteint"),
        Lang::En => format!("{cli} quota ({label}): {level}% reached"),
    }
}

fn usd(l: Lang, v: f64) -> String {
    match l {
        Lang::Fr => format!("{v:.2} $").replace('.', ","),
        Lang::En => format!("${v:.2}"),
    }
}

/// Heure locale « 15 h 40 » (fr) ou « 15:40 » (en).
fn clock(l: Lang, ms: i64) -> String {
    clock_at(l, ms, crate::budget::tz_ms())
}

fn clock_at(l: Lang, ms: i64, tz_ms: i64) -> String {
    let local = (ms + tz_ms).rem_euclid(86_400_000);
    let (h, m) = (local / 3_600_000, local / 60_000 % 60);
    match l {
        Lang::Fr => format!("{h} h {m:02}"),
        Lang::En => format!("{h:02}:{m:02}"),
    }
}

fn msg_pace(l: Lang, cli: &str, label: &str, at: i64) -> String {
    let when = clock(l, at);
    match l {
        Lang::Fr => format!(
            "Au rythme actuel, le quota {cli} ({label}) sera épuisé vers {when}, avant sa remise à zéro"
        ),
        Lang::En => format!(
            "At the current pace, the {cli} quota ({label}) runs out around {when}, before it resets"
        ),
    }
}

fn msg_budget(
    l: Lang,
    name: &str,
    limit_hit: bool,
    day: bool,
    spent: f64,
    limit: f64,
    stopped: bool,
) -> String {
    let pct = if limit_hit { 100 } else { 80 };
    let amounts = match l {
        Lang::Fr => format!("{} sur {}", usd(l, spent), usd(l, limit)),
        Lang::En => format!("{} of {}", usd(l, spent), usd(l, limit)),
    };
    let tail = match (l, stopped) {
        (Lang::Fr, true) => " · agent arrêté (budget)",
        (Lang::En, true) => " · agent stopped (budget)",
        _ => "",
    };
    match (l, day) {
        (Lang::Fr, false) => format!("{name} : {pct} % de son budget ({amounts}){tail}"),
        (Lang::En, false) => format!("{name}: {pct}% of its budget ({amounts}){tail}"),
        (Lang::Fr, true) => format!("Projet {name} : {pct} % du budget du jour ({amounts}){tail}"),
        (Lang::En, true) => format!("Project {name}: {pct}% of today's budget ({amounts}){tail}"),
    }
}

// ---------- État et diffusion ----------

struct Inner {
    history: VecDeque<Alert>,
    next_id: u64,
    reported: HashSet<u32>,
    drift: DriftState,
}

pub struct Alerts {
    inner: Mutex<Inner>,
    db_path: PathBuf,
}

impl Alerts {
    pub fn new(db_path: PathBuf) -> Self {
        Self {
            inner: Mutex::new(Inner {
                history: VecDeque::new(),
                next_id: 1,
                reported: HashSet::new(),
                drift: DriftState::default(),
            }),
            db_path,
        }
    }

    pub fn list(&self) -> Vec<Alert> {
        self.inner
            .lock()
            .map(|i| i.history.iter().rev().cloned().collect())
            .unwrap_or_default()
    }

    /// Marque des alertes comme lues ; `None` : toutes. Renvoie vrai si quelque chose a changé.
    pub fn mark_read(&self, ids: Option<&[u64]>) -> bool {
        let Ok(mut i) = self.inner.lock() else {
            return false;
        };
        let mut changed = false;
        for a in i.history.iter_mut().filter(|a| !a.read) {
            if ids.is_none_or(|l| l.contains(&a.id)) {
                a.read = true;
                changed = true;
            }
        }
        changed
    }

    /// Retire de l'historique les alertes d'agents supprimés (mode démo).
    pub fn forget_agents(&self, ids: &[i64]) {
        if let Ok(mut i) = self.inner.lock() {
            i.history
                .retain(|a| !a.agent_id.is_some_and(|id| ids.contains(&id)));
        }
        // L'historique a changé : la cloche se recharge.
    }

    fn record(&self, mut alert: Alert) -> Alert {
        if let Ok(mut i) = self.inner.lock() {
            alert.id = i.next_id;
            i.next_id += 1;
            i.history.push_back(alert.clone());
            while i.history.len() > HISTORY_CAP {
                i.history.pop_front();
            }
        }
        alert
    }
}

fn window_focused(app: &tauri::AppHandle) -> bool {
    app.get_webview_window("main")
        .and_then(|w| w.is_focused().ok())
        .unwrap_or(false)
}

/// Enregistre l'alerte puis la diffuse : toast si la fenêtre a le focus,
/// notification système sinon.
pub(crate) fn dispatch(
    app: &tauri::AppHandle,
    kind: AlertKind,
    agent_id: Option<i64>,
    agent: &str,
    msg: String,
    failed: bool,
) {
    dispatch_with(app, kind, agent_id, agent, msg, failed, None);
}

/// Comme `dispatch` ; `ask` : la demande d'un agent, qui donne à la
/// notification système des boutons de réponse (réglage `toastActions`).
fn dispatch_with(
    app: &tauri::AppHandle,
    kind: AlertKind,
    agent_id: Option<i64>,
    agent: &str,
    msg: String,
    failed: bool,
    ask: Option<(&ChatMessage, Language)>,
) {
    let Some(alerts) = app.try_state::<Alerts>() else {
        return;
    };
    let alert = alerts.record(Alert {
        id: 0,
        ts: ingest::now_ms(),
        kind,
        agent_id,
        agent: agent.to_string(),
        message: msg,
        failed,
        read: false,
    });
    let _ = app.emit("alerts-changed", ());
    if window_focused(app) {
        let _ = app.emit("alert", &alert);
        return;
    }
    if let Some((req, language)) = ask
        && open_conn(app).is_some_and(|(_, s)| s.notifications.toast_actions)
    {
        let choice = toast::parse_choice(&req.text, &chat::ask_options(req));
        let open = if is_english(language) {
            "Open"
        } else {
            "Ouvrir"
        };
        let spec = toast::build_spec(APP_TITLE, &alert.message, &choice, open);
        let shown = toast::show(app, &spec, req);
        if cfg!(debug_assertions) {
            eprintln!(
                "[psas] notification à boutons ({} bouton(s)) : {shown:?}",
                spec.buttons.len()
            );
        }
        if shown.is_ok() {
            return;
        }
    }
    let _ = app
        .notification()
        .builder()
        .title(APP_TITLE)
        .body(&alert.message)
        .show();
}

fn msg_conflict(l: Lang, a: &str, b: &str, files: &[String]) -> String {
    let shown: Vec<&str> = files.iter().take(3).map(String::as_str).collect();
    let more = files.len().saturating_sub(shown.len());
    let list = if more > 0 {
        format!("{} (+{more})", shown.join(", "))
    } else {
        shown.join(", ")
    };
    match l {
        Lang::Fr => format!("Conflit entre {a} et {b} : {list}"),
        Lang::En => format!("Conflict between {a} and {b}: {list}"),
    }
}

/// Deux agents ont un vrai conflit de fusion (une fois par paire et par
/// fichier, voir `conflicts`) : alerte toujours émise.
pub fn conflict_alert(app: &tauri::AppHandle, agent_id: i64, a: &str, b: &str, files: &[String]) {
    let Some((_, s)) = open_conn(app) else {
        return;
    };
    let lang = lang_of(s.language);
    dispatch(
        app,
        AlertKind::Conflict,
        Some(agent_id),
        a,
        msg_conflict(lang, a, b, files),
        true,
    );
}

fn msg_trust(l: Lang, agent: &str) -> String {
    match l {
        Lang::Fr => format!("{agent} attend ta confiance : autoriser le dépôt pour la CLI ?"),
        Lang::En => {
            format!("{agent} is waiting for your trust: allow this repository for the CLI?")
        }
    }
}

fn msg_permission(l: Lang, agent: &str) -> String {
    match l {
        Lang::Fr => format!("{agent} attend une permission d'outil dans son terminal"),
        Lang::En => format!("{agent} is waiting for a tool permission in its terminal"),
    }
}

/// L'écran de confiance de la CLI d'un agent attend l'utilisateur : alerte
/// toujours émise (l'agent est bloqué tant qu'il n'a pas répondu).
pub fn trust_alert(app: &tauri::AppHandle, agent_id: i64) {
    let Some((conn, s)) = open_conn(app) else {
        return;
    };
    let name = agent_name(&conn, agent_id);
    dispatch(
        app,
        AlertKind::Trust,
        Some(agent_id),
        &name,
        msg_trust(lang_of(s.language), &name),
        false,
    );
}

/// Alerte de budget (80 % ou 100 %) : toujours émise, c'est un réglage explicite.
#[allow(clippy::too_many_arguments)]
pub fn budget_alert(
    app: &tauri::AppHandle,
    agent_id: Option<i64>,
    name: &str,
    limit_hit: bool,
    day: bool,
    spent: f64,
    limit: f64,
    stopped: bool,
) {
    let Some((_, s)) = open_conn(app) else {
        return;
    };
    let lang = lang_of(s.language);
    dispatch(
        app,
        AlertKind::Budget,
        agent_id,
        name,
        msg_budget(lang, name, limit_hit, day, spent, limit, stopped),
        limit_hit && stopped,
    );
}

fn open_conn(app: &tauri::AppHandle) -> Option<(Connection, settings::Settings)> {
    let alerts = app.try_state::<Alerts>()?;
    // Connexion dédiée : jamais de verrou sur la base partagée depuis ici.
    let conn = crate::open_db(&alerts.db_path).ok()?;
    let s = settings::load(&conn).ok()?;
    Some((conn, s))
}

fn agent_name(conn: &Connection, id: i64) -> String {
    crate::agents::get(conn, id)
        .map(|a| a.name)
        .unwrap_or_else(|_| format!("Agent #{id}"))
}

/// Agent fini (hors orchestrateur) : onglet et session fermés après un court
/// délai, le temps que les traitements de fin lisent la sortie.
fn auto_close_later(app: &tauri::AppHandle, agent_id: i64, session_id: u32) {
    let is_orch = app.try_state::<crate::projects::Db>().is_some_and(|db| {
        db.0.lock().is_ok_and(|c| {
            let Ok(a) = crate::agents::get(&c, agent_id) else {
                return false;
            };
            crate::profiles::list(&c).is_ok_and(|ps| {
                ps.iter().any(|p| {
                    Some(p.id) == a.profile_id && p.role == crate::profiles::Role::Orchestrator
                })
            })
        })
    });
    if !crate::terminal::should_auto_close(is_orch, crate::terminal::Status::Exited, true) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(5));
        let notify = crate::terminal::change_notifier(&app);
        app.state::<Terminals>().close_finished(session_id, &notify);
    });
}

/// Appelé à chaque changement de sessions : signale les fins de session.
pub fn on_sessions_changed(app: &tauri::AppHandle) {
    // État de session en base d'abord : la place d'un agent terminé est libre
    // avant que le graphe de tâches ne relance les suivantes.
    crate::resume::sync(app);
    if crate::resume::shutting_down() {
        return;
    }
    let Some(alerts) = app.try_state::<Alerts>() else {
        return;
    };
    let list = app.state::<Terminals>().list();
    let ended = match alerts.inner.lock() {
        Ok(mut i) => newly_ended(&mut i.reported, &list),
        Err(_) => return,
    };
    let ended: Vec<SessionInfo> = ended.into_iter().filter(|s| s.agent_id.is_some()).collect();
    if ended.is_empty() {
        return;
    }
    // Chat de l'orchestrateur : indépendant du réglage de notification.
    for sess in &ended {
        if let Some(aid) = sess.agent_id {
            crate::applog::info(format!(
                "Agent {aid} terminé : code {:?}{}",
                sess.exit_code,
                if sess.stopped { ", arrêté" } else { "" }
            ));
            crate::chat::on_agent_ended(app, aid, sess.exit_code, sess.stopped);
            // Historique : une ligne à chaque fin d'agent, avec jetons et coût.
            crate::history::on_agent_ended(app, aid, sess.exit_code, sess.stopped);
            // Relecteurs en attente de cet auteur : lancés ou annulés.
            crate::diff_comments::on_author_ended(app, aid, sess.exit_code, sess.stopped);
            // Tâche du graphe : terminée ou en échec, suivantes lancées en mode auto.
            crate::taskgraph::on_agent_ended(app, aid, sess.exit_code, sess.stopped);
            // Étape de recette : check, relecture, suite du plan.
            crate::recipes::on_agent_ended(app, aid, sess.exit_code, sess.stopped);
            auto_close_later(app, aid, sess.session_id);
        }
    }
    let Some((conn, s)) = open_conn(app) else {
        return;
    };
    if !s.notifications.session_end {
        return;
    }
    let lang = lang_of(s.language);
    for sess in ended {
        let Some(aid) = sess.agent_id else { continue };
        // Un arrêt par budget a déjà son alerte : pas de « a échoué (code 1) » en plus.
        if sess.stop_reason.is_some() {
            continue;
        }
        let name = agent_name(&conn, aid);
        let failed = sess.exit_code != Some(0);
        dispatch(
            app,
            AlertKind::SessionEnd,
            Some(aid),
            &name,
            msg_end(lang, &name, sess.exit_code),
            failed,
        );
    }
}

/// Un agent attend une réponse (outil `ask_user`) : alerte toujours émise (c'est
/// une demande explicite, pas un réglage de bruit). `msg` : le message `ask`
/// du chat, dont les `options` deviennent les boutons de la notification.
pub fn ask_user(app: &tauri::AppHandle, msg: &ChatMessage) {
    let Some(agent_id) = msg.agent_id else {
        return;
    };
    let Some((conn, s)) = open_conn(app) else {
        return;
    };
    let name = agent_name(&conn, agent_id);
    let lang = lang_of(s.language);
    dispatch_with(
        app,
        AlertKind::Ask,
        Some(agent_id),
        &name,
        msg_ask(lang, &name, &msg.text),
        false,
        Some((msg, s.language)),
    );
}

/// Appelé après chaque lot d'événements d'usage : dérive de débit et quotas.
pub fn on_usage_changed(app: &tauri::AppHandle) {
    let Some((conn, s)) = open_conn(app) else {
        return;
    };
    let Some(alerts) = app.try_state::<Alerts>() else {
        return;
    };
    let now = ingest::now_ms();
    let (Ok(tokens), Ok(statuses)) = (
        Resolver::load(&conn).and_then(|r| agent_window_tokens(&conn, &r, now)),
        quota::status(&conn, &s, now),
    ) else {
        return;
    };
    let mut items: Vec<(String, f64)> = Vec::new();
    let mut meta: Vec<(String, String)> = Vec::new();
    for st in &statuses {
        for w in &st.windows {
            let stale = w.resets_at.is_some_and(|r| r * 1000 < now);
            items.push((
                format!("{}:{}", st.cli_id, w.label),
                if stale { 0.0 } else { w.used_percent },
            ));
            meta.push((st.cli_id.clone(), w.label.clone()));
        }
    }
    let (primed, rates, quotas) = match alerts.inner.lock() {
        Ok(mut i) => {
            let rates = i
                .drift
                .update_rates(&tokens, s.notifications.drift_tokens_per_10_min);
            let quotas = i.drift.update_quotas(&items);
            let primed = i.drift.primed;
            i.drift.primed = true;
            (primed, rates, quotas)
        }
        Err(_) => return,
    };
    // Budgets en dollars : indépendants des réglages de bruit.
    crate::budget::check(app);
    // Rythme de consommation : épuisement avant remise à zéro.
    let paces = crate::usage::pace::compute(&conn, &s, now).unwrap_or_default();
    let mut pace_items: Vec<(String, bool)> = Vec::new();
    let mut pace_meta: Vec<(String, String, Option<i64>)> = Vec::new();
    for c in &paces {
        for w in &c.windows {
            pace_items.push((
                format!("{}:{}:{}", c.cli_id, w.label, w.resets_at.unwrap_or(0)),
                w.before_reset,
            ));
            pace_meta.push((c.cli_id.clone(), w.label.clone(), w.exhaust_at));
        }
    }
    let pace_hits = match alerts.inner.lock() {
        Ok(mut i) => i.drift.update_pace(&pace_items),
        Err(_) => return,
    };
    // Premier passage : on mémorise l'état sans alerter sur l'existant.
    if !primed || !s.notifications.drift {
        return;
    }
    let lang = lang_of(s.language);
    for i in pace_hits {
        let (cli, label, at) = &pace_meta[i];
        let Some(at) = at else { continue };
        let name = crate::clis::display_name(cli);
        dispatch(
            app,
            AlertKind::Pace,
            None,
            &name,
            msg_pace(lang, &name, label, *at),
            false,
        );
    }
    for aid in rates {
        let name = agent_name(&conn, aid);
        let t = tokens.get(&aid).copied().unwrap_or(0);
        dispatch(
            app,
            AlertKind::Drift,
            Some(aid),
            &name,
            msg_rate(lang, &name, t),
            false,
        );
    }
    for (i, level) in quotas {
        let (cli, label) = &meta[i];
        let name = crate::clis::display_name(cli);
        dispatch(
            app,
            AlertKind::Quota,
            None,
            &name,
            msg_quota(lang, &name, label, level),
            false,
        );
    }
}

/// Une alerte par écran de permission affiché (réarmée quand il disparaît).
fn permission_alerts(app: &tauri::AppHandle, seen: &mut HashSet<u32>) {
    let terminals = app.state::<Terminals>();
    let now = ingest::now_ms();
    let list = terminals.list();
    seen.retain(|id| list.iter().any(|s| s.session_id == *id));
    for s in list {
        let Some(aid) = s.agent_id else { continue };
        let pending = terminals.permission_pending(s.session_id, now);
        if !pending {
            seen.remove(&s.session_id);
        } else if seen.insert(s.session_id)
            && let Some((conn, st)) = open_conn(app)
        {
            let name = agent_name(&conn, aid);
            dispatch(
                app,
                AlertKind::Permission,
                Some(aid),
                &name,
                msg_permission(lang_of(st.language), &name),
                false,
            );
        }
    }
}

fn msg_stuck(l: Lang, agent: &str, minutes: i64) -> String {
    match l {
        Lang::Fr => format!("{agent} ne produit plus rien depuis {minutes} min"),
        Lang::En => format!("{agent} has produced no output for {minutes} min"),
    }
}

/// Agents enfants dont la session ne produit plus rien depuis `STUCK_MS` : un
/// message `[station]` à leur orchestrateur et une alerte, une fois par silence.
fn stuck_check(app: &tauri::AppHandle, state: &mut crate::stuck::StuckState) {
    let terminals = app.state::<Terminals>();
    let now = ingest::now_ms();
    let sessions: Vec<SessionInfo> = terminals
        .list()
        .into_iter()
        .filter(|s| s.status == Status::Running && s.agent_id.is_some())
        .collect();
    let Some((conn, st)) = open_conn(app) else {
        return;
    };
    let mut probes = Vec::new();
    let mut agents_of = HashMap::new();
    let mut asks: HashMap<i64, Vec<ChatMessage>> = HashMap::new();
    for s in &sessions {
        let Some(aid) = s.agent_id else { continue };
        let Ok(agent) = crate::agents::get(&conn, aid) else {
            continue;
        };
        // Seuls les agents lancés par un orchestrateur : l'orchestrateur lui-même
        // se tait légitimement en attendant ses agents.
        if agent.parent_agent_id.is_none() {
            continue;
        }
        let msgs = asks
            .entry(agent.project_id)
            .or_insert_with(|| chat::list(&conn, agent.project_id).unwrap_or_default());
        probes.push(crate::stuck::Probe {
            agent_id: aid,
            session_id: s.session_id,
            idle_ms: terminals.idle_ms(s.session_id, now),
            ask_pending: crate::stuck::ask_pending(msgs, aid),
        });
        agents_of.insert(aid, agent);
    }
    let lang = lang_of(st.language);
    for aid in state.update(&probes, crate::stuck::STUCK_MS) {
        let Some(agent) = agents_of.get(&aid) else {
            continue;
        };
        let minutes = crate::stuck::STUCK_MS / 60_000;
        if let Some(parent) = agent.parent_agent_id
            && let Some(target) = terminals
                .session_for_agent(parent)
                .filter(|s| s.status == Status::Running)
        {
            let _ = terminals.submit_line(
                target.session_id,
                &crate::stuck::notice(&agent.name, aid, minutes),
            );
        }
        dispatch(
            app,
            AlertKind::Waiting,
            Some(aid),
            &agent.name,
            msg_stuck(lang, &agent.name, minutes),
            false,
        );
    }
}

/// Surveille le silence des sessions d'agents (une fois par seconde).
pub fn start(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        // Sessions dont l'écran de permission a déjà été signalé.
        let mut permission_seen: HashSet<u32> = HashSet::new();
        let mut stuck = crate::stuck::StuckState::default();
        let mut tick: u32 = 0;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            permission_alerts(&app, &mut permission_seen);
            tick = tick.wrapping_add(1);
            if tick.is_multiple_of(15) {
                stuck_check(&app, &mut stuck);
            }
            let Some((conn, s)) = open_conn(&app) else {
                continue;
            };
            let n: &Notifications = &s.notifications;
            let threshold = i64::from(n.waiting_seconds.max(1)) * 1000;
            let silent = app
                .state::<Terminals>()
                .newly_silent(ingest::now_ms(), threshold);
            if !n.waiting {
                continue;
            }
            let lang = lang_of(s.language);
            for sess in silent {
                let Some(aid) = sess.agent_id else { continue };
                let name = agent_name(&conn, aid);
                dispatch(
                    &app,
                    AlertKind::Waiting,
                    Some(aid),
                    &name,
                    msg_waiting(lang, &name),
                    false,
                );
            }
        }
    });
}

/// Marque des alertes comme lues (`ids` absent : toutes) et recharge la cloche.
#[tauri::command]
pub fn mark_alerts_read(
    app: tauri::AppHandle,
    alerts: tauri::State<Alerts>,
    ids: Option<Vec<u64>>,
) {
    if alerts.mark_read(ids.as_deref()) {
        let _ = app.emit("alerts-changed", ());
    }
}

#[tauri::command]
pub fn list_alerts(alerts: tauri::State<Alerts>) -> Vec<Alert> {
    alerts.list()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attente_une_fois_puis_rearmee() {
        let mut s = Silence::default();
        // Pas de sortie : jamais d'alerte.
        assert!(!s.check(100_000, 30_000));
        s.output(1_000);
        assert!(!s.check(20_000, 30_000));
        assert!(s.check(31_000, 30_000));
        // Une seule fois par période de silence.
        assert!(!s.check(90_000, 30_000));
        // Nouvelle sortie : réarmée.
        s.output(100_000);
        assert!(!s.check(110_000, 30_000));
        assert!(s.check(130_000, 30_000));
        // Saisie : réarmée aussi, silence compté depuis la saisie.
        s.input(200_000);
        assert!(!s.check(220_000, 30_000));
        assert!(s.check(230_000, 30_000));
    }

    fn info(id: u32, status: Status, code: Option<u32>) -> SessionInfo {
        SessionInfo {
            session_id: id,
            project_id: 1,
            agent_id: Some(1),
            cli_id: None,
            status,
            exit_code: code,
            started_at: 0,
            ended_at: None,
            stopped: false,
            stop_reason: None,
            trust_pending: false,
        }
    }

    #[test]
    fn fin_de_session_signalee_une_fois() {
        let mut rep = HashSet::new();
        let l = [
            info(1, Status::Running, None),
            info(2, Status::Exited, Some(3)),
        ];
        let out = newly_ended(&mut rep, &l);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].exit_code, Some(3));
        assert!(newly_ended(&mut rep, &l).is_empty());
        let l = [info(1, Status::Exited, Some(0))];
        assert_eq!(newly_ended(&mut rep, &l).len(), 1);
        assert!(!rep.contains(&2));
    }

    #[test]
    fn derive_de_debit_sans_repetition() {
        let mut d = DriftState::default();
        let thr = 1000;
        let t = |v: i64| HashMap::from([(7, v)]);
        assert!(d.update_rates(&t(900), thr).is_empty());
        assert_eq!(d.update_rates(&t(1500), thr), vec![7]);
        assert!(d.update_rates(&t(2000), thr).is_empty());
        // Léger repli au-dessus de 80 % : toujours armé.
        assert!(d.update_rates(&t(900), thr).is_empty());
        assert!(d.update_rates(&t(1200), thr).is_empty());
        // Retombe puis repasse : nouvelle alerte.
        assert!(d.update_rates(&HashMap::new(), thr).is_empty());
        assert_eq!(d.update_rates(&t(1100), thr), vec![7]);
    }

    #[test]
    fn fenetre_glissante_de_10_minutes() {
        let c = Connection::open_in_memory().unwrap();
        crate::usage::store::init(&c).unwrap();
        let now = 10_000_000;
        let ev = |ts: i64, input: i64, cache_read: i64, key: &str| {
            crate::usage::store::upsert_event(
                &c,
                &crate::usage::UsageEvent {
                    cli_id: "claude".into(),
                    session_id: "s".into(),
                    cwd: "D:/wt/a".into(),
                    model: "m".into(),
                    ts,
                    input,
                    output: 10,
                    cache_read,
                    cache_write: 0,
                    dedup_key: key.into(),
                },
            )
            .unwrap();
        };
        ev(now - 11 * 60_000, 5_000, 0, "vieux");
        ev(now - 5 * 60_000, 100, 9_999_999, "recent");
        ev(now - 1_000, 200, 0, "tres-recent");
        let r = Resolver::new(true, [("D:/wt/a".to_string(), 4, 1)], []);
        let m = agent_window_tokens(&c, &r, now).unwrap();
        // Lecture cache exclue, événement de 11 min exclu.
        assert_eq!(m.get(&4), Some(&(110 + 210)));
        let other = Resolver::new(true, [], []);
        assert!(agent_window_tokens(&c, &other, now).unwrap().is_empty());
    }

    #[test]
    fn franchissements_de_quota_75_puis_90() {
        let mut d = DriftState::default();
        let q = |p: f64| vec![("claude:5h".to_string(), p)];
        assert!(d.update_quotas(&q(50.0)).is_empty());
        assert_eq!(d.update_quotas(&q(76.0)), vec![(0, 75)]);
        assert!(d.update_quotas(&q(80.0)).is_empty());
        assert_eq!(d.update_quotas(&q(91.0)), vec![(0, 90)]);
        assert!(d.update_quotas(&q(99.0)).is_empty());
        // Saut direct : un seul franchissement, le plus haut.
        let mut d2 = DriftState::default();
        assert_eq!(d2.update_quotas(&q(95.0)), vec![(0, 90)]);
        // Rebond autour du seuil sans répétition, réarmement après remise à zéro.
        assert!(d.update_quotas(&q(88.0)).is_empty());
        assert!(d.update_quotas(&q(91.0)).is_empty());
        assert!(d.update_quotas(&q(2.0)).is_empty());
        assert_eq!(d.update_quotas(&q(80.0)), vec![(0, 75)]);
    }

    #[test]
    fn alerte_de_rythme_une_fois_par_fenetre() {
        let mut d = DriftState::default();
        let k = |reset: i64, risk: bool| vec![(format!("claude:5h:{reset}"), risk)];
        assert!(d.update_pace(&k(100, false)).is_empty());
        assert_eq!(d.update_pace(&k(100, true)), vec![0]);
        assert!(d.update_pace(&k(100, true)).is_empty());
        // La prévision redevient sûre : réarmée.
        assert!(d.update_pace(&k(100, false)).is_empty());
        assert_eq!(d.update_pace(&k(100, true)), vec![0]);
        // Nouvelle fenêtre (autre remise à zéro) : nouvelle alerte.
        assert_eq!(d.update_pace(&k(200, true)), vec![0]);
    }

    #[test]
    fn messages_de_budget_et_de_rythme() {
        assert_eq!(
            msg_budget(Lang::Fr, "alpha", false, false, 4.0, 5.0, false),
            "alpha : 80 % de son budget (4,00 $ sur 5,00 $)"
        );
        assert_eq!(
            msg_budget(Lang::En, "alpha", true, false, 5.0, 5.0, true),
            "alpha: 100% of its budget ($5.00 of $5.00) · agent stopped (budget)"
        );
        assert!(msg_budget(Lang::Fr, "P", true, true, 10.0, 10.0, true).contains("budget du jour"));
        assert_eq!(
            clock_at(Lang::Fr, (13 * 60 + 40) * 60_000, 7_200_000),
            "15 h 40"
        );
        assert_eq!(clock_at(Lang::En, (9 * 60 + 5) * 60_000, 0), "09:05");
    }

    #[test]
    fn alertes_lues_ne_comptent_plus() {
        let a = Alerts::new(PathBuf::new());
        let mk = || Alert {
            id: 0,
            ts: 0,
            kind: AlertKind::Waiting,
            agent_id: None,
            agent: "x".into(),
            message: String::new(),
            failed: false,
            read: false,
        };
        let first = a.record(mk()).id;
        a.record(mk());
        assert!(a.mark_read(Some(&[first])));
        assert_eq!(a.list().iter().filter(|x| !x.read).count(), 1);
        assert!(a.mark_read(None));
        assert!(!a.mark_read(None));
        assert!(a.list().iter().all(|x| x.read));
    }

    #[test]
    fn messages() {
        assert_eq!(msg_end(Lang::Fr, "a1", Some(0)), "a1 a fini");
        assert_eq!(msg_end(Lang::Fr, "a1", Some(3)), "a1 a échoué (code 3)");
        assert_eq!(msg_end(Lang::En, "a1", Some(3)), "a1 failed (code 3)");
        assert_eq!(
            msg_waiting(Lang::Fr, "a1"),
            "a1 attend peut-être ta réponse"
        );
    }
}
