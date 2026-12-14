//! Rapport de diagnostic : un texte Markdown à joindre à un signalement. Il ne
//! contient que des faits (versions, états, durées, compteurs) : jamais de
//! texte de message, de brief, de code, de diff ni de secret. Les noms de
//! projets, d'agents et de branches sont remplacés par des étiquettes stables
//! (« projet A », « agent 1 »), les chemins par `~\…`, les clés par `***`.

use crate::agents;
use crate::alerts::{Alert, AlertKind};
use crate::applog;
use crate::chat;
use crate::clis::{AuthState, CliInfo};
use crate::history::{self, HistoryEntry};
use crate::profiles::{self, Role};
use crate::projects::{self, Db, Project};
use crate::recipes;
use crate::settings::Settings;
use rusqlite::{Connection, OptionalExtension, params};
use std::fmt::Write as _;
use tauri::Manager;

const LOG_LINES: usize = 200;
const ALERTS_SHOWN: usize = 20;
const TASKS_SHOWN: usize = 40;
const RUNS_SHOWN: i64 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Tout l'historique du projet (ou de tous les projets).
    All,
    /// Depuis le dernier séparateur « Nouvelle demande » du chat.
    LastRequest,
}

/// Ce que le rapport lit hors de la base.
pub struct Env {
    pub version: String,
    pub os: String,
    pub now_ms: i64,
    pub clis: Vec<CliInfo>,
    pub settings: Settings,
    pub alerts: Vec<Alert>,
    pub log_lines: Vec<String>,
}

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

/// `A`, `B`… `Z`, `AA`…
fn letters(mut i: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push((b'A' + (i % 26) as u8) as char);
        if i < 26 {
            break;
        }
        i = i / 26 - 1;
    }
    s.iter().rev().collect()
}

/// Durée courte : `42s`, `3m05s`, `2h07m`.
fn dur(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m{:02}s", s / 60, s % 60),
        _ => format!("{}h{:02}m", s / 3600, s % 3600 / 60),
    }
}

/// Instant relatif au début de la portée : `+3m05s`.
fn rel(ms: i64, zero: i64) -> String {
    format!("+{}", dur(ms - zero))
}

fn cell(s: &str) -> String {
    s.replace('|', "/")
}

struct Labels {
    /// (id d'agent, début en ms, étiquette)
    agents: Vec<(i64, i64, String)>,
    /// Noms réels à effacer des lignes de journal, avec leur étiquette.
    scrub: Vec<(String, String)>,
}

impl Labels {
    fn agent(&self, id: i64) -> String {
        self.agents
            .iter()
            .filter(|(i, ..)| *i == id)
            .max_by_key(|(_, c, _)| *c)
            .map_or_else(|| "agent ?".to_string(), |(.., l)| l.clone())
    }

    fn scrub_line(&self, line: &str) -> String {
        let mut out = line.to_string();
        for (real, label) in &self.scrub {
            out = out.replace(real.as_str(), label);
        }
        out
    }
}

fn exit_code(conn: &Connection, project_id: i64, agent_id: i64, since_ms: i64) -> Option<i64> {
    let meta: Option<String> = conn
        .query_row(
            "SELECT meta FROM chat_messages
             WHERE project_id = ?1 AND agent_id = ?2 AND role = 'event'
               AND kind IN ('done', 'failed', 'stopped', 'budget') AND created_at >= ?3
             ORDER BY id DESC LIMIT 1",
            params![project_id, agent_id, since_ms],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
        .flatten();
    let v: serde_json::Value = serde_json::from_str(&meta?).ok()?;
    v.get("code")?.as_i64()
}

fn count(conn: &Connection, sql: &str, p: &[&dyn rusqlite::ToSql]) -> i64 {
    conn.query_row(sql, p, |r| r.get(0)).unwrap_or(0)
}

/// État d'une consigne de profil par rapport aux versions intégrées.
fn instructions_state(p: &profiles::Profile) -> &'static str {
    if !p.builtin {
        return "profil personnalisé";
    }
    match profiles::builtin_instructions(p.role) {
        Some(cur) if p.instructions == cur => "intégré à jour",
        _ if profiles::is_past_version(p.role, &p.instructions) => "ancienne version intégrée",
        _ => "modifié",
    }
}

fn tier_text(t: Option<&str>) -> String {
    t.map_or("-".to_string(), str::to_string)
}

fn alert_kind(k: AlertKind) -> String {
    serde_json::to_value(k)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "?".into())
}

fn section_env(out: &mut String, env: &Env, conn: &Connection) -> Result<(), String> {
    let _ = writeln!(out, "## Environnement\n");
    let _ = writeln!(out, "- Application : v{}", env.version);
    let _ = writeln!(out, "- Système : {}", applog::redact(&env.os));
    let _ = writeln!(out, "- Généré (UTC, ms depuis l'epoch) : {}\n", env.now_ms);
    let _ = writeln!(out, "### CLI détectées\n");
    if env.clis.is_empty() {
        let _ = writeln!(out, "- (détection pas encore terminée)");
    }
    for c in &env.clis {
        let auth = match c.auth {
            AuthState::Connected => "connectée : oui",
            AuthState::Disconnected => "connectée : non",
            AuthState::Unknown => "connectée : inconnu",
        };
        let _ = writeln!(
            out,
            "- {} : {}, version {}, {}, {}",
            applog::redact(&c.id),
            if c.installed { "installée" } else { "absente" },
            applog::redact(c.version.as_deref().unwrap_or("?")),
            auth,
            if c.enabled {
                "activée"
            } else {
                "désactivée"
            }
        );
    }
    let s = &env.settings;
    let _ = writeln!(out, "\n### Réglages (hors secrets)\n");
    let _ = writeln!(out, "- Langue : {:?}", s.language);
    let _ = writeln!(
        out,
        "- CLI par défaut : {}",
        applog::redact(s.default_cli_id.as_deref().unwrap_or("-"))
    );
    let _ = writeln!(out, "- Mises à jour : {:?}", s.update_mode);
    let _ = writeln!(out, "- Reprise automatique : {}", s.auto_resume);
    let _ = writeln!(
        out,
        "- Compacteur : {} (seuil {} o)",
        s.compact.enabled, s.compact.threshold_bytes
    );
    let _ = writeln!(
        out,
        "- Télémétrie OTel locale : {}",
        s.telemetry.inject_otel
    );
    let n = &s.notifications;
    let _ = writeln!(
        out,
        "- Notifications : fin de session {}, attente {} ({} s), dérive {} ({} jetons/10 min), toasts à boutons {}",
        n.session_end,
        n.waiting,
        n.waiting_seconds,
        n.drift,
        n.drift_tokens_per_10_min,
        n.toast_actions
    );
    for (cli, v) in &s.reference_week_usd {
        let _ = writeln!(
            out,
            "- Quota hebdo de référence {} : ${v}",
            applog::redact(cli)
        );
    }
    for (cli, b) in &s.budgets {
        let _ = writeln!(
            out,
            "- Budget {} : {:?}, 5 h {:?}, semaine {:?}",
            applog::redact(cli),
            b.unit,
            b.five_hour,
            b.week
        );
    }
    let routing = serde_json::to_string(&s.routing).unwrap_or_default();
    let _ = writeln!(out, "- Routage des modèles : {}", applog::redact(&routing));

    let _ = writeln!(out, "\n### Consignes des profils\n");
    for (i, p) in profiles::list(conn)?.iter().enumerate() {
        let role = if p.role == Role::Custom {
            "custom"
        } else {
            p.role.as_str()
        };
        let _ = writeln!(
            out,
            "- profil {} ({role}, CLI {}) : {}",
            i + 1,
            applog::redact(&p.cli_id),
            instructions_state(p)
        );
    }
    let _ = writeln!(out);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn project_section(
    out: &mut String,
    conn: &Connection,
    env: &Env,
    labels: &Labels,
    pname: &str,
    project: &Project,
    entries: &[HistoryEntry],
    since: i64,
) -> Result<(), String> {
    let pid = project.id;
    let _ = writeln!(out, "## {pname}\n");
    if let Ok(st) = crate::station::load(conn, pid) {
        let autonomy = serde_json::to_value(st.autonomy)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "- Autonomie : {autonomy} ; isolation : {} ; agents max : {} ; spec d'abord : {}\n",
            st.isolation, st.max_agents, st.spec_first
        );
    }

    let zero = entries.iter().map(|e| e.created_at).min().unwrap_or(0);
    let _ = writeln!(out, "### Agents ({})\n", entries.len());
    if entries.is_empty() {
        let _ = writeln!(out, "Aucun agent.\n");
    } else {
        let _ = writeln!(
            out,
            "Instants relatifs au premier agent de la portée.\n\n\
             | agent | rôle | CLI | modèle | niveau | parent | relit | origine | début | fin | durée | jetons | coût | résultat | code | messages | silences |\n\
             |---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"
        );
    }
    for e in entries {
        let end = e.ended_at;
        let code =
            exit_code(conn, pid, e.agent_id, e.created_at).map_or("-".into(), |c| c.to_string());
        let msgs = count(
            conn,
            "SELECT COUNT(*) FROM chat_messages
             WHERE project_id = ?1 AND agent_id = ?2 AND created_at >= ?3 AND role <> 'event'",
            &[&pid, &e.agent_id, &e.created_at],
        );
        let silences = env
            .alerts
            .iter()
            .filter(|a| {
                a.kind == AlertKind::Waiting
                    && a.agent_id == Some(e.agent_id)
                    && a.ts >= e.created_at
            })
            .count();
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | ${:.2}{} | {} | {} | {} | {} |",
            labels.agent(e.agent_id),
            e.role.as_deref().unwrap_or("-"),
            cell(&applog::redact(e.cli_id.as_deref().unwrap_or("-"))),
            cell(&applog::redact(e.model.as_deref().unwrap_or("-"))),
            tier_text(e.tier.as_deref()),
            e.parent_agent_id.map_or("-".into(), |p| labels.agent(p)),
            e.review_of.map_or("-".into(), |p| labels.agent(p)),
            e.origin,
            rel(e.created_at, zero),
            end.map_or("en cours".into(), |t| rel(t, zero)),
            dur(end.unwrap_or(env.now_ms) - e.created_at),
            e.tokens,
            e.cost_usd,
            if e.cost_partial { " (partiel)" } else { "" },
            e.outcome,
            code,
            msgs,
            silences
        );
    }
    let _ = writeln!(
        out,
        "\nSilences : alertes d'attente émises depuis le lancement de l'app (mémoire, 100 dernières). \
         La raison d'un niveau heavy n'est pas conservée en base.\n"
    );

    // Tâches du graphe (sans les étapes de recette).
    let tasks: Vec<(String, Option<i64>, Option<String>, String)> = conn
        .prepare(
            "SELECT status, agent_id, tier, deps FROM task_items
             WHERE project_id = ?1 AND recipe_run_id IS NULL ORDER BY id",
        )
        .map_err(db_err)?
        .query_map([pid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    let _ = writeln!(out, "### Plan et tâches ({})\n", tasks.len());
    for (i, (status, agent, tier, deps)) in tasks.iter().take(TASKS_SHOWN).enumerate() {
        let n_deps = serde_json::from_str::<Vec<String>>(deps).map_or(0, |d| d.len());
        let _ = writeln!(
            out,
            "- tâche {} : {status}, niveau {}, agent {}, {n_deps} dépendance(s)",
            i + 1,
            tier_text(tier.as_deref()),
            agent.map_or("-".into(), |a| labels.agent(a))
        );
    }
    if tasks.len() > TASKS_SHOWN {
        let _ = writeln!(out, "- … et {} autre(s)", tasks.len() - TASKS_SHOWN);
    }

    // Recettes.
    let runs: Vec<recipes::RecipeRun> = {
        let ids: Vec<i64> = conn
            .prepare(
                "SELECT id FROM recipe_runs WHERE project_id = ?1 AND created_at * 1000 >= ?2
                 ORDER BY id DESC LIMIT ?3",
            )
            .map_err(db_err)?
            .query_map(params![pid, since, RUNS_SHOWN], |r| r.get(0))
            .map_err(db_err)?
            .collect::<Result<_, _>>()
            .map_err(db_err)?;
        ids.into_iter()
            .rev()
            .filter_map(|id| recipes::get_run(conn, id).ok())
            .collect()
    };
    let _ = writeln!(out, "\n### Recettes ({})\n", runs.len());
    for (i, run) in runs.iter().enumerate() {
        let end = run.ended_at.unwrap_or(env.now_ms / 1000);
        let _ = writeln!(
            out,
            "- recette {} : {}, budget {}, dépensé ${:.2}, durée {}",
            i + 1,
            run.status,
            run.budget_usd
                .map_or("aucun".into(), |b| format!("${b:.2}")),
            run.spent_usd,
            dur((end - run.created_at) * 1000)
        );
        for (j, s) in recipes::load_steps(conn, run.id)?.iter().enumerate() {
            let verdict = s
                .agent_id
                .and_then(|a| recipes::load_verdict(conn, a).ok().flatten())
                .map_or(String::new(), |v| {
                    format!(
                        ", verdict {} ({} échec(s))",
                        if v.pass { "réussi" } else { "échec" },
                        v.failures.len()
                    )
                });
            let _ = writeln!(
                out,
                "  - étape {} ({}) : {}, phase {}, essais {}/{}, niveau {}, agent {}, ${:.2}{verdict}",
                j + 1,
                s.kind.as_str(),
                s.status,
                if s.phase.is_empty() { "-" } else { &s.phase },
                s.attempts,
                u16::from(s.retries) + 1,
                tier_text(s.tier.as_deref()),
                s.agent_id.map_or("-".into(), |a| labels.agent(a)),
                s.cost_usd
            );
        }
    }

    // Compteurs du chat : rôles et types, jamais le texte.
    let _ = writeln!(out, "\n### Chat (compteurs)\n");
    let rows: Vec<(String, String, i64)> = conn
        .prepare(
            "SELECT role, kind, COUNT(*) FROM chat_messages
             WHERE project_id = ?1 AND created_at >= ?2 GROUP BY role, kind ORDER BY role, kind",
        )
        .map_err(db_err)?
        .query_map(params![pid, since], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    if rows.is_empty() {
        let _ = writeln!(out, "- aucun message");
    }
    for (role, kind, n) in rows {
        let _ = writeln!(
            out,
            "- {role}{} : {n}",
            if kind.is_empty() {
                String::new()
            } else {
                format!(" / {kind}")
            }
        );
    }

    // Relecture : nombre de remarques par statut, source et gravité.
    let ids: Vec<String> = entries.iter().map(|e| e.agent_id.to_string()).collect();
    let _ = writeln!(out, "\n### Relecture (remarques)\n");
    let notes: Vec<(String, String, String, i64)> = if ids.is_empty() {
        Vec::new()
    } else {
        conn.prepare(&format!(
            "SELECT status, source, severity, COUNT(*) FROM diff_comments
             WHERE agent_id IN ({}) GROUP BY status, source, severity ORDER BY status, source, severity",
            ids.join(",")
        ))
        .map_err(db_err)?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?
    };
    if notes.is_empty() {
        let _ = writeln!(out, "- aucune remarque");
    }
    for (status, source, severity, n) in notes {
        let _ = writeln!(
            out,
            "- statut {status}, source {}, gravité {} : {n}",
            if source.is_empty() { "-" } else { &source },
            if severity.is_empty() { "-" } else { &severity }
        );
    }
    let _ = writeln!(out);
    Ok(())
}

/// Construit le rapport. `project_id` : un projet, ou tous si `None`.
pub fn build(
    conn: &Connection,
    env: &Env,
    project_id: Option<i64>,
    scope: Scope,
) -> Result<String, String> {
    let all = projects::list(conn)?;
    let mut selected: Vec<(String, &Project, Vec<HistoryEntry>, i64)> = Vec::new();
    let mut labels = Labels {
        agents: Vec::new(),
        scrub: Vec::new(),
    };
    let mut n_agent = 0;
    for (i, p) in all.iter().enumerate() {
        let pname = format!("projet {}", letters(i));
        labels.scrub.push((p.name.clone(), pname.clone()));
        labels
            .scrub
            .push((p.path.clone(), format!("<chemin {pname}>")));
        if project_id.is_some_and(|id| id != p.id) {
            continue;
        }
        let since = match scope {
            Scope::All => 0,
            Scope::LastRequest => conn
                .query_row(
                    "SELECT MAX(created_at) FROM chat_messages WHERE project_id = ?1 AND kind = ?2",
                    params![p.id, chat::KIND_SEPARATOR],
                    |r| r.get::<_, Option<i64>>(0),
                )
                .map_err(db_err)?
                .unwrap_or(0),
        };
        let mut entries = history::history(conn, p.id, None)?;
        entries.retain(|e| e.created_at >= since);
        for e in &entries {
            n_agent += 1;
            let label = format!("agent {n_agent}");
            labels.scrub.push((e.name.clone(), label.clone()));
            labels.agents.push((e.agent_id, e.created_at, label));
        }
        for a in agents::list(conn, p.id)? {
            labels.scrub.push((a.branch.clone(), "<branche>".into()));
            labels
                .scrub
                .push((a.worktree_path.clone(), "<chemin agent>".into()));
        }
        selected.push((pname, p, entries, since));
    }
    // Les plus longs d'abord : un chemin avant le nom qu'il contient.
    labels.scrub.retain(|(r, _)| r.chars().count() >= 3);
    labels
        .scrub
        .sort_by_key(|(r, _)| std::cmp::Reverse(r.len()));

    let mut out = String::new();
    let _ = writeln!(out, "# Rapport de diagnostic PSAS\n");
    let _ = writeln!(
        out,
        "Portée : {}. Aucun texte de conversation, code ni secret ; noms de projets, d'agents et de branches remplacés par des étiquettes.\n",
        match (project_id, scope) {
            (None, Scope::All) => "tous les projets, tout l'historique",
            (None, Scope::LastRequest) => "tous les projets, dernière demande",
            (Some(_), Scope::All) => "un projet, tout l'historique",
            (Some(_), Scope::LastRequest) => "un projet, dernière demande",
        }
    );
    section_env(&mut out, env, conn)?;
    for (pname, p, entries, since) in &selected {
        project_section(&mut out, conn, env, &labels, pname, p, entries, *since)?;
    }

    let _ = writeln!(out, "## Alertes récentes\n");
    let alerts: Vec<&Alert> = env
        .alerts
        .iter()
        .filter(|a| {
            a.agent_id
                .is_none_or(|id| labels.agents.iter().any(|(i, ..)| *i == id))
        })
        .collect();
    if alerts.is_empty() {
        let _ = writeln!(out, "- aucune");
    }
    for a in alerts.iter().rev().take(ALERTS_SHOWN) {
        let _ = writeln!(
            out,
            "- il y a {} : {}{}{}",
            dur(env.now_ms - a.ts),
            alert_kind(a.kind),
            a.agent_id
                .map_or(String::new(), |id| format!(" ({})", labels.agent(id))),
            if a.failed { ", échec" } else { "" }
        );
    }

    let _ = writeln!(out, "\n## Journal (dernières lignes)\n\n```");
    let lines: Vec<&String> = env.log_lines.iter().rev().take(LOG_LINES).collect();
    for l in lines.into_iter().rev() {
        let _ = writeln!(
            out,
            "{}",
            labels.scrub_line(&applog::redact(l)).replace("```", "'''")
        );
    }
    let _ = writeln!(out, "```");
    Ok(applog::redact(&out))
}

fn parse_scope(s: &str) -> Result<Scope, String> {
    match s {
        "all" => Ok(Scope::All),
        "last_request" => Ok(Scope::LastRequest),
        other => Err(format!("Portée inconnue : {other}")),
    }
}

/// Rapport de diagnostic en Markdown (`scope` : `all` ou `last_request`).
#[tauri::command]
pub async fn diagnostic_report(
    app: tauri::AppHandle,
    project_id: Option<i64>,
    scope: String,
) -> Result<String, String> {
    let scope = parse_scope(&scope)?;
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let settings = crate::settings::load(&conn)?;
        let cached = app
            .state::<crate::clis::CliCache>()
            .0
            .lock()
            .ok()
            .and_then(|c| c.clone());
        let clis = cached.unwrap_or_default();
        let alerts = app
            .try_state::<crate::alerts::Alerts>()
            .map(|a| a.list())
            .unwrap_or_default();
        let env = Env {
            version: env!("CARGO_PKG_VERSION").to_string(),
            os: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
            now_ms: crate::usage::ingest::now_ms(),
            clis,
            settings,
            alerts,
            log_lines: applog::tail(LOG_LINES),
        };
        build(&conn, &env, project_id, scope)
    })
    .await
}

/// Enregistre le rapport (déjà affiché à l'utilisateur) dans le fichier choisi.
#[tauri::command]
pub async fn diagnostic_save(path: String, text: String) -> Result<(), String> {
    crate::blocking(move || {
        std::fs::write(&path, text).map_err(|e| format!("Enregistrement impossible : {e}"))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::ingest::now_ms;

    const TOKEN: &str = "sk-ant-FAKETOKEN123456abcdef";
    const GHP: &str = "ghp_FAKEGITHUBTOKEN0123456789";
    const USER_PATH: &str = r"C:\Users\Marker Dupont\code\ZetaMarkerProj";

    fn env(log_lines: Vec<String>) -> Env {
        Env {
            version: "9.9.9".into(),
            os: "windows x86_64".into(),
            now_ms: now_ms(),
            clis: vec![CliInfo {
                id: "claude".into(),
                name: "Claude".into(),
                installed: true,
                path: Some(format!(r"{USER_PATH}\bin\claude.exe")),
                version: Some("2.1.0".into()),
                auth: AuthState::Connected,
                enabled: true,
                custom_path: Some(USER_PATH.into()),
                path_error: None,
            }],
            settings: Settings::default(),
            alerts: vec![Alert {
                id: 1,
                ts: now_ms() - 5_000,
                kind: AlertKind::Waiting,
                agent_id: Some(2),
                agent: "AgentMarkerNom".into(),
                message: "MESSAGEMARKER alerte".into(),
                failed: false,
                read: false,
            }],
            log_lines,
        }
    }

    fn filled() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        projects::init(&c).unwrap();
        agents::init(&c).unwrap();
        crate::station::init(&c).unwrap();
        chat::init(&c).unwrap();
        crate::bestof::init(&c).unwrap();
        crate::taskgraph::init(&c).unwrap();
        recipes::init(&c).unwrap();
        crate::diff_comments::init(&c).unwrap();
        crate::usage::store::init(&c).unwrap();
        history::init(&c).unwrap();
        profiles::init(&c, "claude").unwrap();
        c.execute(
            "INSERT INTO projects (id, name, path, added_at) VALUES (1, 'ZetaMarkerProj', ?1, 0)",
            [USER_PATH],
        )
        .unwrap();
        for (id, parent) in [(1, None), (2, Some(1))] {
            c.execute(
                "INSERT INTO agents (id, project_id, name, cli_id, branch, base_branch, worktree_path, created_at, parent_agent_id)
                 VALUES (?1, 1, ?2, 'claude', 'psas/BranchMarker', 'main', ?3, ?4, ?5)",
                params![id, "AgentMarkerNom", format!(r"{USER_PATH}\wt{id}"), 1_000 + id, parent],
            )
            .unwrap();
        }
        let msg = |role: &str, kind: &str, text: &str, agent: Option<i64>, meta: Option<&str>| {
            c.execute(
                "INSERT INTO chat_messages (project_id, role, text, agent_id, created_at, kind, meta)
                 VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)",
                params![role, text, agent, now_ms(), kind, meta],
            )
            .unwrap();
        };
        msg(
            "user",
            "",
            &format!("MESSAGEMARKER {TOKEN} bob@example.com"),
            None,
            None,
        );
        msg(
            "orchestrator",
            "",
            "MESSAGEMARKER brief confidentiel",
            Some(1),
            None,
        );
        msg(
            "event",
            "done",
            "AgentMarkerNom",
            Some(2),
            Some(r#"{"name":"AgentMarkerNom","code":3}"#),
        );
        c.execute(
            "INSERT INTO task_items (project_id, ext_id, title, detail, deps, status, agent_id)
             VALUES (1, 't1', 'TITREMARKER', 'DETAILMARKER', '[]', 'running', 2)",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO recipe_runs (project_id, name, json, status, budget_usd, spent_usd, created_at)
             VALUES (1, 'RECETTEMARKER', '{}', 'running', 5.0, 1.5, 1)",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO task_items (project_id, ext_id, title, detail, deps, status, kind, recipe_run_id, agent_id, last_output)
             VALUES (1, 's1', 'ETAPEMARKER', 'BRIEFMARKER', '[]', 'done', 'agent', 1, 2, 'SORTIEMARKER')",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO diff_comments (agent_id, file, line, end_line, text, created_at)
             VALUES (2, 'src/FICHIERMARKER.rs', 1, 1, 'REMARQUEMARKER', 0)",
            [],
        )
        .unwrap();
        c
    }

    #[test]
    fn le_rapport_ne_contient_aucun_marqueur() {
        let c = filled();
        let log = vec![
            format!("2026-12-14T10:00:00Z WARN lancement de ZetaMarkerProj dans {USER_PATH}"),
            format!(
                "2026-12-14T10:00:01Z ERROR clé {TOKEN} et {GHP} (psas/BranchMarker, AgentMarkerNom)"
            ),
        ];
        for (pid, scope) in [
            (None, Scope::All),
            (Some(1), Scope::All),
            (Some(1), Scope::LastRequest),
        ] {
            let report = build(&c, &env(log.clone()), pid, scope).unwrap();
            for marker in [
                "ZetaMarkerProj",
                "AgentMarkerNom",
                "BranchMarker",
                "MESSAGEMARKER",
                "TITREMARKER",
                "DETAILMARKER",
                "RECETTEMARKER",
                "ETAPEMARKER",
                "BRIEFMARKER",
                "SORTIEMARKER",
                "FICHIERMARKER",
                "REMARQUEMARKER",
                "Marker Dupont",
                "Dupont",
                "FAKETOKEN",
                "FAKEGITHUB",
                "bob@example",
                "claude.exe",
            ] {
                assert!(
                    !report.contains(marker),
                    "{marker} dans le rapport :\n{report}"
                );
            }
            assert!(report.contains("# Rapport de diagnostic PSAS"));
        }
        // Le contenu utile est bien là.
        let report = build(&c, &env(log), None, Scope::All).unwrap();
        assert!(report.contains("## projet A"), "{report}");
        assert!(
            report.contains("| agent 1 |") && report.contains("| agent 2 |"),
            "{report}"
        );
        assert!(report.contains("claude : installée, version 2.1.0, connectée : oui"));
        assert!(report.contains("intégré à jour"));
        assert!(report.contains("recette 1 : running"));
        assert!(report.contains("étape 1 (agent) : done"));
        assert!(report.contains("- user : 1") && report.contains("- event / done : 1"));
        assert!(report.contains("statut open"), "{report}");
        // Code de sortie lu dans l'événement de fin, silence compté.
        let row = report
            .lines()
            .find(|l| l.starts_with("| agent 2 |"))
            .unwrap();
        assert!(row.contains("| 3 | 0 | 1 |"), "{row}");
    }

    #[test]
    fn portee_derniere_demande_coupe_au_separateur() {
        let c = filled();
        chat::add(
            &c,
            1,
            chat::ROLE_EVENT,
            "",
            None,
            chat::KIND_SEPARATOR,
            None,
        )
        .unwrap();
        let report = build(&c, &env(Vec::new()), Some(1), Scope::LastRequest).unwrap();
        assert!(report.contains("### Agents (0)"), "{report}");
        assert!(report.contains("- aucun message") || report.contains("- event / separator : 1"));
    }

    #[test]
    fn etiquettes_stables() {
        assert_eq!(letters(0), "A");
        assert_eq!(letters(25), "Z");
        assert_eq!(letters(26), "AA");
        assert_eq!(dur(65_000), "1m05s");
        assert_eq!(dur(7_380_000), "2h03m");
    }
}
