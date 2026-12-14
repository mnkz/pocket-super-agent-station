//! « Mission control » (M9.1) : un seul agrégat pour voir tous les agents de
//! tous les projets. La vue ne fait qu'afficher ce que cette commande calcule.
//! Rien n'est dupliqué : les coûts viennent de `budget::status`, les tokens de
//! `usage::query::by_agent`, les sessions de `Terminals`, les questions de
//! `chat_messages`.

use crate::agents::{self, Agent};
use crate::budget;
use crate::otel::OtelState;
use crate::projects::{self, Db};
use crate::terminal::{Status, Terminals};
use crate::usage::paths::Resolver;
use crate::usage::query;
use rusqlite::Connection;
use serde::Serialize;
use std::collections::HashMap;
use tauri::Manager;

/// Longueur maximale de la dernière ligne de sortie renvoyée.
const LAST_LINE_MAX: usize = 200;
/// Fin de tampon examinée pour trouver la dernière ligne (octets).
const TAIL_BYTES: usize = 4096;

/// Question posée par un agent (`ask_user`) et restée sans réponse.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MissionAsk {
    pub message_id: i64,
    pub text: String,
    /// Millisecondes depuis l'epoch.
    pub ts: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissionAgent {
    #[serde(flatten)]
    pub agent: Agent,
    pub project_name: String,
    /// `running`, `waiting` (attend une réponse), `trust` (attend ta confiance
    /// pour le dépôt), `interrupted`, `done`,
    /// `failed`, `stopped`, `queued` (relecteur en attente) ou `idle`.
    pub state: &'static str,
    pub session_id: Option<u32>,
    /// Millisecondes depuis l'epoch ; `None` sans session dans cette exécution.
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub tokens: i64,
    pub cost_usd: f64,
    /// Le coût vient des métriques en direct (sinon des journaux).
    pub cost_live: bool,
    pub cost_partial: bool,
    pub last_line: Option<String>,
    pub ask: Option<MissionAsk>,
    /// L'écran de permission d'outil de la CLI attend l'utilisateur (compté dans les demandes).
    pub permission: bool,
    /// Budget par agent du projet (USD), s'il y en a un.
    pub limit_usd: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissionOverview {
    pub agents: Vec<MissionAgent>,
    /// Agents dont un terminal tourne (en cours ou en attente).
    pub active: usize,
    pub pending_asks: usize,
    pub cost_today_usd: f64,
    pub generated_at: i64,
}

// ---------- Fonctions pures (testées) ----------

/// Dernière ligne lisible d'un tampon de terminal : codes ANSI retirés, retours
/// chariot (barres de progression) pris en compte, longueur bornée.
pub fn last_line(buffer: &str) -> Option<String> {
    let mut start = buffer.len().saturating_sub(TAIL_BYTES);
    while !buffer.is_char_boundary(start) {
        start += 1;
    }
    let clean = strip_ansi(&buffer[start..]);
    clean
        .split(['\n', '\r'])
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .map(|l| {
            if l.chars().count() > LAST_LINE_MAX {
                let cut: String = l.chars().take(LAST_LINE_MAX).collect();
                format!("{cut}…")
            } else {
                l.to_string()
            }
        })
}

/// Retire les séquences CSI, OSC et autres échappements, et les caractères de contrôle.
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\u{1b}' => match it.next() {
                Some('[') => {
                    for n in it.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&n) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(n) = it.next() {
                        if n == '\u{7}' {
                            break;
                        }
                        if n == '\u{1b}' {
                            it.next();
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\n' | '\r' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Ce que l'on sait de la dernière session d'un agent.
#[derive(Debug, Clone, Copy)]
pub struct SessionFacts {
    pub running: bool,
    pub exit_code: Option<u32>,
    pub stopped: bool,
    pub idle_ms: Option<i64>,
    /// L'écran de confiance de la CLI attend l'utilisateur.
    pub trust_pending: bool,
}

pub struct StateInput<'a> {
    pub session: Option<SessionFacts>,
    /// `agents.session_state` (dernière session, y compris d'une exécution précédente).
    pub session_state: Option<&'a str>,
    pub review_state: Option<&'a str>,
    pub ask_pending: bool,
    pub waiting_ms: i64,
}

pub fn state_of(i: &StateInput) -> &'static str {
    match (i.review_state, i.session) {
        (Some(agents::REVIEW_WAITING), None) => return "queued",
        (Some(agents::REVIEW_CANCELLED), None) => return "stopped",
        _ => {}
    }
    match i.session {
        Some(s) if s.running && s.trust_pending => "trust",
        Some(s) if s.running => {
            let silent = s.idle_ms.is_some_and(|ms| ms >= i.waiting_ms);
            if i.ask_pending || silent {
                "waiting"
            } else {
                "running"
            }
        }
        Some(s) if s.stopped => "stopped",
        Some(s) => match s.exit_code {
            None | Some(0) => "done",
            Some(_) => "failed",
        },
        None => match i.session_state {
            Some("interrupted") => "interrupted",
            Some("exited") => "done",
            Some("running") => "interrupted",
            _ => "idle",
        },
    }
}

/// Dernière question de chaque agent, tant qu'aucun message de l'utilisateur ne l'a suivie.
pub fn pending_asks(conn: &Connection) -> Result<HashMap<i64, MissionAsk>, String> {
    let e = |e: rusqlite::Error| format!("Base de données : {e}");
    let mut stmt = conn
        .prepare(
            "SELECT m.agent_id, m.id, m.text, m.created_at FROM chat_messages m
             WHERE m.kind = 'ask' AND m.agent_id IS NOT NULL
               AND m.id = (SELECT MAX(x.id) FROM chat_messages x
                           WHERE x.kind = 'ask' AND x.agent_id = m.agent_id)
               AND NOT EXISTS (SELECT 1 FROM chat_messages u
                               WHERE u.project_id = m.project_id AND u.role = 'user' AND u.id > m.id)",
        )
        .map_err(e)?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                MissionAsk {
                    message_id: r.get(1)?,
                    text: r.get(2)?,
                    ts: r.get(3)?,
                },
            ))
        })
        .map_err(e)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(e)?;
    Ok(rows.into_iter().collect())
}

// ---------- Agrégat ----------

pub fn overview(
    conn: &Connection,
    terminals: &Terminals,
    otel: &OtelState,
    now: i64,
) -> Result<MissionOverview, String> {
    let waiting_ms = crate::chat::waiting_ms(conn);
    let asks = pending_asks(conn)?;
    let resolver = Resolver::load(conn)?;
    let groups = query::load_groups(conn, None)?;
    let mut out = Vec::new();
    let mut cost_today = 0.0;
    for p in projects::list(conn)? {
        let list = agents::list(conn, p.id)?;
        let names: Vec<(i64, String)> = list.iter().map(|a| (a.id, a.name.clone())).collect();
        let usage = query::by_agent(&groups, &resolver, p.id, &names);
        let spent = budget::status(conn, otel, p.id, now)?;
        cost_today += spent.day_spent_usd;
        for a in list {
            let u = usage.iter().find(|u| u.agent_id == Some(a.id));
            let cost = spent.agents.iter().find(|s| s.agent_id == a.id);
            let sess = terminals.session_for_agent(a.id);
            let facts = sess.as_ref().map(|s| SessionFacts {
                running: s.status == Status::Running,
                exit_code: s.exit_code,
                stopped: s.stopped,
                idle_ms: terminals.idle_ms(s.session_id, now),
                trust_pending: s.trust_pending,
            });
            let ask = asks.get(&a.id).cloned();
            let state = state_of(&StateInput {
                session: facts,
                session_state: a.session_state.as_deref(),
                review_state: a.review_state.as_deref(),
                ask_pending: ask.is_some() && facts.is_some_and(|f| f.running),
                waiting_ms,
            });
            let ask = if state == "waiting" { ask } else { None };
            out.push(MissionAgent {
                project_name: p.name.clone(),
                state,
                session_id: sess.as_ref().map(|s| s.session_id),
                started_at: sess.as_ref().map(|s| s.started_at as i64 * 1000),
                ended_at: sess
                    .as_ref()
                    .and_then(|s| s.ended_at)
                    .map(|t| t as i64 * 1000),
                tokens: u.map_or(0, |u| {
                    u.totals.input + u.totals.output + u.totals.cache_read + u.totals.cache_write
                }),
                cost_usd: cost.map_or(0.0, |c| c.spent_usd),
                cost_live: cost.is_some_and(|c| c.source == budget::Source::Otlp),
                cost_partial: u.is_some_and(|u| u.totals.cost_partial),
                last_line: sess
                    .as_ref()
                    .and_then(|s| terminals.buffer(s.session_id))
                    .and_then(|b| last_line(&b)),
                ask,
                permission: sess
                    .as_ref()
                    .is_some_and(|s| terminals.permission_pending(s.session_id, now)),
                limit_usd: spent.agent_limit_usd,
                agent: a,
            });
        }
    }
    let active = out
        .iter()
        .filter(|a| matches!(a.state, "running" | "waiting" | "trust"))
        .count();
    let pending_asks = out
        .iter()
        .filter(|a| a.ask.is_some() || a.permission)
        .count();
    Ok(MissionOverview {
        agents: out,
        active,
        pending_asks,
        cost_today_usd: cost_today,
        generated_at: now,
    })
}

/// Vue d'ensemble de tous les agents de tous les projets.
#[tauri::command]
pub async fn mission_overview(app: tauri::AppHandle) -> Result<MissionOverview, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let mut o = overview(
            &conn,
            &app.state::<Terminals>(),
            &app.state::<OtelState>(),
            crate::usage::ingest::now_ms(),
        )?;
        // Agents de démo : tokens et coût simulés, même source que le graphe.
        let demo = app.state::<crate::demo::DemoRuntime>();
        for a in &mut o.agents {
            if let Some(c) = demo.cost_of(a.agent.id) {
                a.tokens = c.tokens;
                a.cost_usd = c.cost_usd;
                a.cost_partial = false;
            }
        }
        Ok(o)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input<'a>(session: Option<SessionFacts>, ss: Option<&'a str>) -> StateInput<'a> {
        StateInput {
            session,
            session_state: ss,
            review_state: None,
            ask_pending: false,
            waiting_ms: 30_000,
        }
    }

    fn run(idle: Option<i64>) -> SessionFacts {
        SessionFacts {
            running: true,
            exit_code: None,
            stopped: false,
            idle_ms: idle,
            trust_pending: false,
        }
    }

    #[test]
    fn derniere_ligne_sans_ansi_ni_vide() {
        assert_eq!(last_line("a\r\nb\r\n\r\n"), Some("b".into()));
        assert_eq!(
            last_line("\u{1b}[32mok\u{1b}[0m fait\n\u{1b}[2K\n"),
            Some("ok fait".into())
        );
        // Barre de progression : la dernière écriture gagne.
        assert_eq!(last_line("10%\r50%\r100%"), Some("100%".into()));
        assert_eq!(last_line("\u{1b}]0;titre\u{7}salut"), Some("salut".into()));
        assert_eq!(last_line("  \n\r"), None);
        assert_eq!(last_line(""), None);
        let long = "x".repeat(500);
        assert_eq!(last_line(&long).unwrap().chars().count(), LAST_LINE_MAX + 1);
    }

    #[test]
    fn derniere_ligne_coupe_sur_une_frontiere_de_caractere() {
        let s = "é".repeat(5000);
        assert!(last_line(&s).is_some());
    }

    #[test]
    fn etats_d_un_agent() {
        assert_eq!(state_of(&input(Some(run(Some(1_000))), None)), "running");
        assert_eq!(state_of(&input(Some(run(None)), None)), "running");
        assert_eq!(state_of(&input(Some(run(Some(45_000))), None)), "waiting");
        let mut asked = input(Some(run(Some(10))), None);
        asked.ask_pending = true;
        assert_eq!(state_of(&asked), "waiting");
        // L'écran de confiance l'emporte sur le silence et sur une question.
        let mut trust = run(Some(45_000));
        trust.trust_pending = true;
        assert_eq!(state_of(&input(Some(trust), None)), "trust");
        let ended = |code, stopped| SessionFacts {
            running: false,
            exit_code: code,
            stopped,
            idle_ms: None,
            trust_pending: false,
        };
        assert_eq!(state_of(&input(Some(ended(Some(0), false)), None)), "done");
        assert_eq!(
            state_of(&input(Some(ended(Some(2), false)), None)),
            "failed"
        );
        assert_eq!(
            state_of(&input(Some(ended(Some(1), true)), None)),
            "stopped"
        );
        assert_eq!(state_of(&input(None, Some("interrupted"))), "interrupted");
        assert_eq!(state_of(&input(None, Some("exited"))), "done");
        assert_eq!(state_of(&input(None, None)), "idle");
        let mut review = input(None, None);
        review.review_state = Some(agents::REVIEW_WAITING);
        assert_eq!(state_of(&review), "queued");
    }

    #[test]
    fn question_en_attente_jusqu_a_la_reponse() {
        let c = Connection::open_in_memory().unwrap();
        projects::init(&c).unwrap();
        c.pragma_update(None, "foreign_keys", true).unwrap();
        crate::chat::init(&c).unwrap();
        let repo = crate::git::test_util::temp_repo("mission-ask");
        let p = projects::add(&c, &repo.to_string_lossy()).unwrap().id;
        let add = |role, text: &str, agent, kind| {
            crate::chat::add(&c, p, role, text, agent, kind, None).unwrap();
        };
        add(
            crate::chat::ROLE_ORCHESTRATOR,
            "q1 ?",
            Some(4),
            crate::chat::KIND_ASK,
        );
        add(
            crate::chat::ROLE_ORCHESTRATOR,
            "q2 ?",
            Some(5),
            crate::chat::KIND_ASK,
        );
        let a = pending_asks(&c).unwrap();
        assert_eq!(a.len(), 2);
        assert_eq!(a[&4].text, "q1 ?");
        // Une réponse de l'utilisateur ferme les deux questions précédentes.
        add(crate::chat::ROLE_USER, "oui", None, "");
        assert!(pending_asks(&c).unwrap().is_empty());
        // Une nouvelle question du même agent est de nouveau en attente.
        add(
            crate::chat::ROLE_ORCHESTRATOR,
            "q3 ?",
            Some(4),
            crate::chat::KIND_ASK,
        );
        let a = pending_asks(&c).unwrap();
        assert_eq!(a.len(), 1);
        assert_eq!(a[&4].text, "q3 ?");
    }

    #[test]
    fn vue_vide_sans_projet() {
        let c = Connection::open_in_memory().unwrap();
        projects::init(&c).unwrap();
        agents::init(&c).unwrap();
        crate::chat::init(&c).unwrap();
        crate::station::init(&c).unwrap();
        crate::settings::init(&c).unwrap();
        crate::usage::store::init(&c).unwrap();
        let o = overview(&c, &Terminals::default(), &OtelState::default(), 0).unwrap();
        assert!(o.agents.is_empty());
        assert_eq!((o.active, o.pending_asks), (0, 0));
    }
}
