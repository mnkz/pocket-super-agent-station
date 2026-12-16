//! « Spec d'abord » : pour une demande moyenne ou grosse, l'orchestrateur rédige
//! `specs/NNN-nom/spec.md`, puis `plan.md` et `tasks.md` (format github/spec-kit,
//! MIT : voir `spec-templates/NOTICE`). Chaque document attend la validation de
//! l'utilisateur. Les tâches validées alimentent le graphe de tâches ; les
//! critères de succès (SC-001…) sont transmis aux agents et aux relecteurs.
//! Les fichiers sont commités dans la branche de l'orchestrateur.
//!
//! Étapes : spec → plan → tasks → code → review → done. `state` : `drafting`
//! (l'orchestrateur rédige), `pending` (attend l'utilisateur), `running`
//! (code et relecture en cours), `done`.

use crate::projects::Db;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::path::Path;
use tauri::{Emitter, Manager};

const MAX_DOC: usize = 100_000;
const MAX_CRITERIA_IN_BRIEF: usize = 30;

pub const TEMPLATE_SPEC: &str = include_str!("../spec-templates/spec.md");
pub const TEMPLATE_PLAN: &str = include_str!("../spec-templates/plan.md");
pub const TEMPLATE_TASKS: &str = include_str!("../spec-templates/tasks.md");

pub const STAGE_SPEC: &str = "spec";
pub const STAGE_PLAN: &str = "plan";
pub const STAGE_TASKS: &str = "tasks";
pub const STAGE_CODE: &str = "code";
pub const STAGE_REVIEW: &str = "review";
pub const STAGE_DONE: &str = "done";

pub const DRAFTING: &str = "drafting";
pub const PENDING: &str = "pending";
pub const RUNNING: &str = "running";
pub const FINISHED: &str = "done";

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

pub fn template(stage: &str) -> Option<&'static str> {
    match stage {
        STAGE_SPEC => Some(TEMPLATE_SPEC),
        STAGE_PLAN => Some(TEMPLATE_PLAN),
        STAGE_TASKS => Some(TEMPLATE_TASKS),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Base de données

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Flow {
    pub id: i64,
    pub project_id: i64,
    pub number: i64,
    pub slug: String,
    pub title: String,
    pub stage: String,
    pub state: String,
    pub feedback: String,
    pub spec_md: String,
    pub plan_md: String,
    pub tasks_md: String,
    pub agent_id: Option<i64>,
    pub branch: Option<String>,
}

impl Flow {
    /// Dossier des documents, relatif à la racine du dépôt.
    pub fn dir(&self) -> String {
        format!("specs/{:03}-{}", self.number, self.slug)
    }
}

pub fn init(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS spec_flows (
            id INTEGER PRIMARY KEY,
            project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            number INTEGER NOT NULL,
            slug TEXT NOT NULL,
            title TEXT NOT NULL,
            stage TEXT NOT NULL,
            state TEXT NOT NULL,
            feedback TEXT NOT NULL DEFAULT '',
            spec_md TEXT NOT NULL DEFAULT '',
            plan_md TEXT NOT NULL DEFAULT '',
            tasks_md TEXT NOT NULL DEFAULT '',
            agent_id INTEGER,
            branch TEXT
        )",
        [],
    )
    .map(|_| ())
    .map_err(db_err)
}

const COLS: &str = "id, project_id, number, slug, title, stage, state, feedback, spec_md, plan_md, tasks_md, agent_id, branch";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Flow> {
    Ok(Flow {
        id: r.get(0)?,
        project_id: r.get(1)?,
        number: r.get(2)?,
        slug: r.get(3)?,
        title: r.get(4)?,
        stage: r.get(5)?,
        state: r.get(6)?,
        feedback: r.get(7)?,
        spec_md: r.get(8)?,
        plan_md: r.get(9)?,
        tasks_md: r.get(10)?,
        agent_id: r.get(11)?,
        branch: r.get(12)?,
    })
}

pub fn get(conn: &Connection, id: i64) -> Result<Flow, String> {
    conn.query_row(
        &format!("SELECT {COLS} FROM spec_flows WHERE id = ?1"),
        params![id],
        row,
    )
    .map_err(|_| "Spec introuvable".to_string())
}

/// Dernière spec du projet (terminée ou non).
pub fn latest(conn: &Connection, project_id: i64) -> Result<Option<Flow>, String> {
    conn.query_row(
        &format!("SELECT {COLS} FROM spec_flows WHERE project_id = ?1 ORDER BY id DESC LIMIT 1"),
        params![project_id],
        row,
    )
    .optional()
    .map_err(db_err)
}

/// Spec en cours (pas terminée) du projet.
pub fn active(conn: &Connection, project_id: i64) -> Result<Option<Flow>, String> {
    Ok(latest(conn, project_id)?.filter(|f| f.stage != STAGE_DONE))
}

fn set_stage(conn: &Connection, id: i64, stage: &str, state: &str) -> Result<(), String> {
    conn.execute(
        "UPDATE spec_flows SET stage = ?2, state = ?3 WHERE id = ?1",
        params![id, stage, state],
    )
    .map(|_| ())
    .map_err(db_err)
}

pub fn enabled(conn: &Connection, project_id: i64) -> bool {
    crate::station::load(conn, project_id).is_ok_and(|s| s.spec_first)
}

// ---------------------------------------------------------------------------
// Fonctions pures

/// Nom de dossier : minuscules ASCII, tirets, 40 caractères au plus.
pub fn slugify(title: &str) -> String {
    let mut out = String::new();
    for c in title.trim().to_lowercase().chars() {
        let c = match c {
            'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ñ' => 'n',
            'ò' | 'ó' | 'ô' | 'ö' | 'õ' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ý' | 'ÿ' => 'y',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out: String = out.chars().take(40).collect();
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        "feature".into()
    } else {
        out
    }
}

/// Critères de succès : lignes `SC-001 : …` (liste ou gras), sans le décor Markdown.
pub fn criteria(spec_md: &str) -> Vec<String> {
    spec_md
        .lines()
        .filter_map(|l| {
            let t = l
                .trim()
                .trim_start_matches(['-', '*', ' '])
                .replace("**", "");
            let rest = t.strip_prefix("SC-")?;
            let digits = rest.chars().take_while(char::is_ascii_digit).count();
            (digits > 0).then(|| t.trim().to_string())
        })
        .collect()
}

/// Points laissés à trancher : `[NEEDS CLARIFICATION: …]`.
pub fn clarifications(md: &str) -> usize {
    md.matches("[NEEDS CLARIFICATION").count()
}

fn dir_numbers(repo_dir: &Path) -> i64 {
    std::fs::read_dir(repo_dir.join("specs"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let digits: String = n.chars().take_while(char::is_ascii_digit).collect();
            (digits.len() >= 3 && n[digits.len()..].starts_with('-'))
                .then(|| digits.parse::<i64>().ok())
                .flatten()
        })
        .max()
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Consignes (une seule ligne : elles sont tapées dans un terminal)

pub fn first_request_note() -> String {
    "[Station, mode Spec d'abord] Cette demande est de taille moyenne ou grosse : avant tout code et tout spawn_agent, rédige la spécification (appelle l'outil MCP psas spec_template pour le gabarit : User Scenarios & Testing avec scénarios Given/When/Then, Requirements FR-001…, Success Criteria SC-001… mesurables, [NEEDS CLARIFICATION: …] pour chaque point flou) et dépose-la avec l'outil MCP psas submit_spec (stage \"spec\", title, content = Markdown complet). Puis attends : l'utilisateur la valide ou demande des changements, tu recevras sa décision ici.".into()
}

fn note_plan() -> String {
    "[Station] Spec validée. Rédige maintenant le plan technique (gabarit : psas spec_template avec stage \"plan\") et dépose-le avec psas submit_spec (stage \"plan\", content). N'écris aucun code et ne lance aucun agent ; attends la validation de l'utilisateur.".into()
}

fn note_tasks() -> String {
    "[Station] Plan validé. Rédige maintenant tasks.md (gabarit : psas spec_template avec stage \"tasks\") : tâches numérotées `- [ ] T001 [P] [US1] description avec chemin de fichier`, [P] seulement pour celles qui peuvent tourner en parallèle (fichiers différents, aucune dépendance en cours), regroupées par phase ; chaque tâche couvre un morceau précis de la spec. Dépose-le avec psas submit_spec (stage \"tasks\", content). La station lancera elle-même les agents des tâches une fois validées.".into()
}

fn note_changes(stage: &str, comment: &str) -> String {
    format!(
        "[Station] L'utilisateur demande des changements sur {stage}.md : « {} ». Réécris le document complet en en tenant compte et redépose-le avec psas submit_spec (stage \"{stage}\", content). Puis attends sa validation.",
        comment.split_whitespace().collect::<Vec<_>>().join(" ")
    )
}

fn note_started(count: usize) -> String {
    format!(
        "[Station] Tâches validées : la station lance {count} tâche(s) dans des agents ([P] en parallèle). Ne les lance pas toi-même ; tu seras prévenu quand tout est terminé."
    )
}

fn note_review() -> String {
    "[Station] Toutes les tâches de la spec sont terminées. Lance la relecture : un agent relecteur par agent de tâche (psas list_agents puis spawn_agent avec un profil relecteur et reviewOf). Les critères de succès de la spec sont ajoutés automatiquement à son brief et il vérifie chacun. Résume ensuite le résultat à l'utilisateur avec post_message.".into()
}

/// Critères de succès à vérifier, ajoutés au brief d'un relecteur.
pub fn review_addendum(conn: &Connection, project_id: i64) -> String {
    let Ok(Some(f)) = active(conn, project_id) else {
        return String::new();
    };
    if ![STAGE_CODE, STAGE_REVIEW].contains(&f.stage.as_str()) {
        return String::new();
    }
    let list = criteria(&f.spec_md);
    if list.is_empty() {
        return String::new();
    }
    let mut out = format!(
        "\nCritères de succès de la spec ({}/spec.md) : vérifie chacun d'eux sur le diff. Un critère non satisfait ou non couvert devient une remarque de gravité blocking, avec son identifiant (SC-…) dans le texte ; termine ton verdict en disant, pour chaque critère, s'il est satisfait.\n",
        f.dir()
    );
    for c in list.iter().take(MAX_CRITERIA_IN_BRIEF) {
        out.push_str(&format!("- {c}\n"));
    }
    out
}

/// Contexte de spec ajouté au brief d'une tâche du graphe.
pub fn task_addendum(conn: &Connection, project_id: i64) -> String {
    let Ok(Some(f)) = active(conn, project_id) else {
        return String::new();
    };
    if f.stage != STAGE_CODE {
        return String::new();
    }
    let mut out = format!(
        "\nContexte : cette tâche vient de la spec « {} » ({}/spec.md et plan.md, dans la branche {}). Elle sera relue sur ces critères de succès :\n",
        f.title,
        f.dir(),
        f.branch.as_deref().unwrap_or("de l'orchestrateur")
    );
    for c in criteria(&f.spec_md).iter().take(MAX_CRITERIA_IN_BRIEF) {
        out.push_str(&format!("- {c}\n"));
    }
    out
}

/// Consigne ajoutée à une demande de l'utilisateur : réglage actif, demande
/// moyenne ou grosse et aucune spec déjà en cours.
pub fn request_note(conn: &Connection, project_id: i64, text: &str) -> Option<String> {
    if !enabled(conn, project_id) || crate::routing::classify(text) == crate::routing::Tier::Light {
        return None;
    }
    active(conn, project_id)
        .ok()?
        .is_none()
        .then(first_request_note)
}

// ---------------------------------------------------------------------------
// Dépôt d'un document par l'orchestrateur

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Submitted {
    pub flow: Flow,
    pub path: String,
    pub committed: bool,
    pub clarifications: usize,
}

/// Écrit `specs/NNN-nom/<stage>.md` dans le worktree `dir` de l'agent, le commite
/// et enregistre le document : l'étape attend alors la validation.
#[allow(clippy::too_many_arguments)]
pub fn submit(
    conn: &Connection,
    dir: &Path,
    project_id: i64,
    agent_id: i64,
    branch: &str,
    stage: &str,
    title: Option<&str>,
    content: &str,
) -> Result<Submitted, String> {
    let content = content.trim();
    if content.is_empty() {
        return Err("Le document est vide".into());
    }
    if content.chars().count() > MAX_DOC {
        return Err(format!("Document trop long (max {MAX_DOC} caractères)"));
    }
    if ![STAGE_SPEC, STAGE_PLAN, STAGE_TASKS].contains(&stage) {
        return Err("Paramètre `stage` invalide (spec, plan ou tasks)".into());
    }
    if stage == STAGE_SPEC && criteria(content).is_empty() {
        return Err(
            "La spec doit contenir des critères de succès mesurables (lignes « - **SC-001**: … »)"
                .into(),
        );
    }
    if stage == STAGE_TASKS {
        let defs = crate::taskgraph::parse_speckit(content);
        if defs.is_empty() {
            return Err(
                "Aucune tâche reconnue : utilise `- [ ] T001 [P] [US1] description`".into(),
            );
        }
        crate::taskgraph::validate(&defs)?;
    }
    let current = active(conn, project_id)?;
    let flow = match (stage, current) {
        (STAGE_SPEC, None) => {
            let title = title
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .ok_or("Paramètre `title` manquant pour la spec")?;
            let last: i64 = conn
                .query_row(
                    "SELECT COALESCE(MAX(number), 0) FROM spec_flows WHERE project_id = ?1",
                    params![project_id],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            let number = last.max(dir_numbers(dir)) + 1;
            conn.execute(
                "INSERT INTO spec_flows (project_id, number, slug, title, stage, state, agent_id, branch)
                 VALUES (?1, ?2, ?3, ?4, 'spec', 'drafting', ?5, ?6)",
                params![project_id, number, slugify(title), title, agent_id, branch],
            )
            .map_err(db_err)?;
            get(conn, conn.last_insert_rowid())?
        }
        (_, None) => {
            return Err("Aucune spec en cours : dépose d'abord la spec (stage \"spec\")".into());
        }
        (s, Some(f)) if f.stage == s && f.state == DRAFTING => f,
        (s, Some(f)) if f.stage == s && f.state == PENDING => {
            return Err(format!("{s}.md attend déjà la validation de l'utilisateur"));
        }
        (s, Some(f)) => {
            return Err(format!(
                "Étape en cours : {} ({}). Tu ne peux pas déposer {s}.md maintenant",
                f.stage, f.state
            ));
        }
    };
    let rel = format!("{}/{stage}.md", flow.dir());
    let target = dir.join(&rel);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Création du dossier : {e}"))?;
    }
    std::fs::write(&target, format!("{content}\n")).map_err(|e| format!("Écriture : {e}"))?;
    let committed = crate::git::commit_paths(
        dir,
        &[&flow.dir()],
        &format!("Spec {:03} : {stage}.md", flow.number),
    )?;
    let column = format!("{stage}_md");
    conn.execute(
        &format!(
            "UPDATE spec_flows SET {column} = ?2, state = 'pending', feedback = '', agent_id = ?3, branch = ?4 WHERE id = ?1"
        ),
        params![flow.id, content, agent_id, branch],
    )
    .map_err(db_err)?;
    Ok(Submitted {
        flow: get(conn, flow.id)?,
        path: rel,
        committed,
        clarifications: clarifications(content),
    })
}

// ---------------------------------------------------------------------------
// Décisions de l'utilisateur

/// Suite d'une décision : message pour l'orchestrateur et effets à lancer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Transition {
    pub project_id: i64,
    /// Texte (une ligne) à écrire dans le terminal de l'orchestrateur.
    pub tell: Option<String>,
    /// Message court affiché dans le chat.
    pub short: String,
    /// Lancer les tâches prêtes du graphe.
    pub launch: bool,
}

fn pending_flow(conn: &Connection, id: i64) -> Result<Flow, String> {
    let f = get(conn, id)?;
    if f.state != PENDING || ![STAGE_SPEC, STAGE_PLAN, STAGE_TASKS].contains(&f.stage.as_str()) {
        return Err("Cette étape n'attend pas de validation".into());
    }
    Ok(f)
}

/// Tâches de `tasks.md` avec l'ordre Spec Kit dans une phase : une tâche sans
/// `[P]` attend toutes celles qui la précèdent dans la phase, une tâche `[P]`
/// attend seulement la dernière tâche sans `[P]`. Les dépendances écrites
/// (« depends on ») sont gardées telles quelles.
pub fn task_defs(tasks_md: &str) -> Vec<crate::taskgraph::TaskDef> {
    let mut defs = crate::taskgraph::parse_speckit(tasks_md);
    let flag = |id: &str, f: &dyn Fn(&str) -> bool| {
        tasks_md
            .lines()
            .find(|l| l.split_whitespace().any(|w| w == id))
            .is_some_and(f)
    };
    let mut phase_ids: Vec<String> = Vec::new();
    let mut barrier: Option<String> = None;
    let mut phase = String::new();
    for d in &mut defs {
        if d.detail != phase {
            phase = d.detail.clone();
            phase_ids.clear();
            barrier = None;
        }
        let id = d.ext_id.clone();
        let parallel = flag(&id, &|l| l.contains("[P]"));
        let explicit = flag(&id, &|l| l.to_lowercase().contains("depends on"));
        if !explicit {
            let extra: Vec<String> = if parallel {
                barrier.iter().cloned().collect()
            } else {
                phase_ids.clone()
            };
            for dep in extra {
                if !d.deps.contains(&dep) {
                    d.deps.push(dep);
                }
            }
        }
        if !parallel {
            barrier = Some(id.clone());
        }
        phase_ids.push(id);
    }
    defs
}

/// Valide le document en attente et passe à l'étape suivante. À l'étape des
/// tâches, elles rejoignent le graphe (remplacé s'il n'y a aucun agent en cours).
pub fn validate(conn: &Connection, id: i64) -> Result<Transition, String> {
    let f = pending_flow(conn, id)?;
    let mut t = Transition {
        project_id: f.project_id,
        ..Default::default()
    };
    match f.stage.as_str() {
        STAGE_SPEC => {
            set_stage(conn, id, STAGE_PLAN, DRAFTING)?;
            t.tell = Some(note_plan());
            t.short = "Spec validée".into();
        }
        STAGE_PLAN => {
            set_stage(conn, id, STAGE_TASKS, DRAFTING)?;
            t.tell = Some(note_tasks());
            t.short = "Plan validé".into();
        }
        _ => {
            let defs = task_defs(&f.tasks_md);
            if defs.is_empty() {
                return Err("Aucune tâche reconnue dans tasks.md".into());
            }
            let busy = crate::taskgraph::list(conn, f.project_id)?
                .iter()
                .any(|x| x.status == crate::taskgraph::RUNNING);
            if busy {
                return Err("Des tâches du graphe tournent encore : attends leur fin".into());
            }
            crate::taskgraph::import(conn, f.project_id, &defs, true)?;
            crate::taskgraph::set_auto(conn, f.project_id, true)?;
            set_stage(conn, id, STAGE_CODE, RUNNING)?;
            t.tell = Some(note_started(defs.len()));
            t.short = "Tâches validées".into();
            t.launch = true;
        }
    }
    Ok(t)
}

/// L'utilisateur demande des changements : le document est à réécrire.
pub fn request_changes(conn: &Connection, id: i64, comment: &str) -> Result<Transition, String> {
    let comment = comment.trim();
    if comment.is_empty() {
        return Err("Écris ce qu'il faut changer".into());
    }
    let f = pending_flow(conn, id)?;
    conn.execute(
        "UPDATE spec_flows SET state = 'drafting', feedback = ?2 WHERE id = ?1",
        params![id, comment],
    )
    .map_err(db_err)?;
    Ok(Transition {
        project_id: f.project_id,
        tell: Some(note_changes(&f.stage, comment)),
        short: format!("Changements demandés sur {}.md : {comment}", f.stage),
        launch: false,
    })
}

/// Ferme la spec (relecture terminée ou abandon).
pub fn close(conn: &Connection, id: i64) -> Result<i64, String> {
    let f = get(conn, id)?;
    set_stage(conn, id, STAGE_DONE, FINISHED)?;
    Ok(f.project_id)
}

/// Les tâches du graphe ont avancé : toutes terminées, la spec passe à la
/// relecture et l'orchestrateur en est prévenu.
pub fn on_tasks_changed(conn: &Connection, project_id: i64) -> Result<Option<Transition>, String> {
    let Some(f) = active(conn, project_id)? else {
        return Ok(None);
    };
    if f.stage != STAGE_CODE {
        return Ok(None);
    }
    let tasks = crate::taskgraph::list(conn, project_id)?;
    if tasks.is_empty() || tasks.iter().any(|t| t.status != crate::taskgraph::DONE) {
        return Ok(None);
    }
    set_stage(conn, f.id, STAGE_REVIEW, RUNNING)?;
    Ok(Some(Transition {
        project_id,
        tell: Some(note_review()),
        short: "Tâches terminées : relecture".into(),
        launch: false,
    }))
}

// ---------------------------------------------------------------------------
// Vue pour l'interface et commandes

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    #[serde(flatten)]
    pub flow: Flow,
    pub dir: String,
    pub clarifications: usize,
    pub criteria: Vec<String>,
    pub task_total: usize,
    pub task_done: usize,
    pub task_failed: usize,
}

pub fn view(conn: &Connection, project_id: i64) -> Result<Option<View>, String> {
    let Some(flow) = latest(conn, project_id)? else {
        return Ok(None);
    };
    let tasks = if [STAGE_CODE, STAGE_REVIEW].contains(&flow.stage.as_str()) {
        crate::taskgraph::list(conn, project_id)?
    } else {
        Vec::new()
    };
    let count = |s: &str| tasks.iter().filter(|t| t.status == s).count();
    Ok(Some(View {
        dir: flow.dir(),
        clarifications: clarifications(&flow.spec_md)
            + clarifications(&flow.plan_md)
            + clarifications(&flow.tasks_md),
        criteria: criteria(&flow.spec_md),
        task_total: tasks.len(),
        task_done: count(crate::taskgraph::DONE),
        task_failed: count(crate::taskgraph::FAILED),
        flow,
    }))
}

fn changed(app: &tauri::AppHandle, project_id: i64) {
    let _ = app.emit("spec-changed", project_id);
}

/// Écrit `text` dans le terminal de l'orchestrateur (un nouveau est lancé s'il
/// n'y en a plus, avec `text` comme tâche) et trace `short` dans le chat.
pub fn tell(app: &tauri::AppHandle, t: &Transition) -> Result<(), String> {
    if let Some(text) = &t.tell {
        let terminals = app.state::<crate::terminal::Terminals>();
        let session = {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            crate::chat::orchestrator_status(
                &conn,
                &terminals,
                t.project_id,
                crate::usage::ingest::now_ms(),
                crate::chat::waiting_ms(&conn),
            )?
            .session_id
        };
        match session {
            Some(sid) => terminals.submit_line(sid, text)?,
            None => {
                crate::chat::start_orchestrator(app, t.project_id, text)?;
            }
        }
    }
    let db = app.state::<Db>();
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    crate::chat::add(
        &conn,
        t.project_id,
        crate::chat::ROLE_USER,
        &t.short,
        None,
        "",
        None,
    )?;
    drop(conn);
    let _ = app.emit("chat-changed", t.project_id);
    Ok(())
}

/// Appelé quand une tâche du graphe se termine.
pub fn tasks_changed(app: &tauri::AppHandle, project_id: i64) {
    let t = {
        let db = app.state::<Db>();
        let Ok(conn) = db.0.lock() else { return };
        on_tasks_changed(&conn, project_id)
    };
    changed(app, project_id);
    if let Ok(Some(t)) = t {
        let _ = tell(app, &t);
        changed(app, project_id);
    }
}

#[tauri::command]
pub async fn spec_current(app: tauri::AppHandle, project_id: i64) -> Result<Option<View>, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        view(&conn, project_id)
    })
    .await
}

#[tauri::command]
pub async fn spec_validate(app: tauri::AppHandle, id: i64) -> Result<(), String> {
    crate::blocking(move || {
        let t = {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            validate(&conn, id)?
        };
        changed(&app, t.project_id);
        tell(&app, &t)?;
        if t.launch {
            crate::taskgraph::launch_ready(&app, t.project_id)?;
            let _ = app.emit("taskgraph-changed", t.project_id);
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn spec_request_changes(
    app: tauri::AppHandle,
    id: i64,
    comment: String,
) -> Result<(), String> {
    crate::blocking(move || {
        let t = {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            request_changes(&conn, id, &comment)?
        };
        changed(&app, t.project_id);
        tell(&app, &t)
    })
    .await
}

#[tauri::command]
pub async fn spec_close(app: tauri::AppHandle, id: i64) -> Result<(), String> {
    crate::blocking(move || {
        let project_id = {
            let db = app.state::<Db>();
            let conn = db.0.lock().map_err(|e| e.to_string())?;
            close(&conn, id)?
        };
        changed(&app, project_id);
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects;

    const SPEC: &str = "# Feature Specification: Export CSV\n\n## Requirements\n- **FR-001**: Le système DOIT exporter [NEEDS CLARIFICATION: quel séparateur ?]\n\n## Success Criteria\n- **SC-001**: L'export de 1000 lignes prend moins de 2 s\n- **SC-002**: Le fichier s'ouvre dans un tableur\n";
    const TASKS: &str = "# Tasks\n\n## Phase 1\n- [ ] T001 Préparer le module src/export.rs\n- [ ] T002 [P] [US1] Écrire l'export src/export.rs\n- [ ] T003 [P] [US1] Écrire les tests tests/export.rs\n- [ ] T004 [US1] Brancher le bouton src/ui.tsx\n";

    fn setup(tag: &str) -> (Connection, i64, std::path::PathBuf) {
        let c = Connection::open_in_memory().unwrap();
        projects::init(&c).unwrap();
        c.pragma_update(None, "foreign_keys", true).unwrap();
        crate::agents::init(&c).unwrap();
        crate::station::init(&c).unwrap();
        crate::taskgraph::init(&c).unwrap();
        init(&c).unwrap();
        let repo = crate::git::test_util::temp_repo(&format!("spec-{tag}"));
        let id = projects::add(&c, &repo.to_string_lossy()).unwrap().id;
        (c, id, repo)
    }

    fn sub(
        c: &Connection,
        p: i64,
        repo: &Path,
        stage: &str,
        md: &str,
    ) -> Result<Submitted, String> {
        submit(c, repo, p, 7, "orch/branch", stage, Some("Export CSV"), md)
    }

    #[test]
    fn nom_de_dossier_et_criteres() {
        assert_eq!(
            slugify("  Export CSV des Données ! "),
            "export-csv-des-donnees"
        );
        assert_eq!(slugify("???"), "feature");
        assert_eq!(
            criteria(SPEC),
            [
                "SC-001: L'export de 1000 lignes prend moins de 2 s",
                "SC-002: Le fichier s'ouvre dans un tableur"
            ]
        );
        assert_eq!(clarifications(SPEC), 1);
    }

    #[test]
    fn consigne_selon_taille_et_reglage() {
        let (c, p, _) = setup("note");
        assert!(request_note(&c, p, "Ajoute un export CSV des utilisateurs").is_none());
        crate::station::update(
            &c,
            p,
            &crate::station::SettingsPatch {
                spec_first: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(request_note(&c, p, "Ajoute un export CSV des utilisateurs").is_some());
        // Petite tâche : flux direct.
        assert!(request_note(&c, p, "renomme la variable foo en bar").is_none());
    }

    #[test]
    fn flux_complet_spec_plan_taches_code_relecture() {
        let (c, p, repo) = setup("flow");
        // Spec sans critère refusée.
        assert!(sub(&c, p, &repo, "spec", "# vide").is_err());
        // Plan avant la spec refusé.
        assert!(sub(&c, p, &repo, "plan", "# plan").is_err());
        let s = sub(&c, p, &repo, "spec", SPEC).unwrap();
        assert_eq!(s.path, "specs/001-export-csv/spec.md");
        assert!(s.committed);
        assert_eq!(s.clarifications, 1);
        assert!(repo.join("specs/001-export-csv/spec.md").is_file());
        // Attend la validation : pas de second dépôt, pas de nouvelle consigne.
        assert!(sub(&c, p, &repo, "spec", SPEC).is_err());
        assert!(request_note(&c, p, "Ajoute un export CSV").is_none());
        // Changements demandés puis nouvelle version.
        let t = request_changes(&c, s.flow.id, "Précise le séparateur").unwrap();
        assert!(t.tell.unwrap().contains("Précise le séparateur"));
        assert!(request_changes(&c, s.flow.id, "x").is_err());
        sub(
            &c,
            p,
            &repo,
            "spec",
            &SPEC.replace("[NEEDS CLARIFICATION: quel séparateur ?]", "avec `;`"),
        )
        .unwrap();
        assert_eq!(view(&c, p).unwrap().unwrap().clarifications, 0);
        // Validation → plan.
        let t = validate(&c, s.flow.id).unwrap();
        assert!(t.tell.unwrap().contains("plan"));
        assert_eq!(get(&c, s.flow.id).unwrap().stage, "plan");
        assert!(validate(&c, s.flow.id).is_err());
        sub(&c, p, &repo, "plan", "# Plan\n## Summary\nx").unwrap();
        validate(&c, s.flow.id).unwrap();
        // Tâches invalides refusées, valides acceptées.
        assert!(sub(&c, p, &repo, "tasks", "rien").is_err());
        sub(&c, p, &repo, "tasks", TASKS).unwrap();
        let t = validate(&c, s.flow.id).unwrap();
        assert!(t.launch);
        let f = get(&c, s.flow.id).unwrap();
        assert_eq!((f.stage.as_str(), f.state.as_str()), ("code", "running"));
        // Les tâches sont dans le graphe, [P] sans dépendance entre elles.
        let tasks = crate::taskgraph::list(&c, p).unwrap();
        assert_eq!(tasks.len(), 4);
        let t2 = tasks.iter().find(|t| t.ext_id == "T002").unwrap();
        let t3 = tasks.iter().find(|t| t.ext_id == "T003").unwrap();
        assert_eq!(t2.level, t3.level);
        assert_eq!(t2.deps, ["T001"]);
        assert!(!t3.deps.contains(&"T002".to_string()));
        // La tâche sans [P] attend toutes les précédentes de sa phase.
        let t4 = tasks.iter().find(|t| t.ext_id == "T004").unwrap();
        assert!(t4.deps.contains(&"T002".to_string()) && t4.deps.contains(&"T003".to_string()));
        assert!(crate::taskgraph::is_auto(&c, p));
        // Brief des tâches et des relecteurs : critères de succès.
        assert!(task_addendum(&c, p).contains("SC-001"));
        let r = review_addendum(&c, p);
        assert!(
            r.contains("SC-001")
                && r.contains("SC-002")
                && r.contains("specs/001-export-csv/spec.md")
        );
        // Pas encore de relecture tant que les tâches ne sont pas finies.
        assert!(on_tasks_changed(&c, p).unwrap().is_none());
        for t in &tasks {
            c.execute(
                "UPDATE task_items SET status = 'done' WHERE id = ?1",
                params![t.id],
            )
            .unwrap();
        }
        let t = on_tasks_changed(&c, p).unwrap().unwrap();
        assert!(t.tell.unwrap().contains("relecteur"));
        assert_eq!(get(&c, s.flow.id).unwrap().stage, "review");
        assert!(review_addendum(&c, p).contains("SC-002"));
        // Fermeture : plus de consigne ni d'ajout aux briefs, une nouvelle spec est possible.
        close(&c, s.flow.id).unwrap();
        assert!(review_addendum(&c, p).is_empty());
        let n = sub(&c, p, &repo, "spec", SPEC).unwrap();
        assert_eq!(n.path, "specs/002-export-csv/spec.md");
        // Commits dans la branche du dépôt de test.
        let log = crate::git::run(&repo, &["log", "--format=%s"]).unwrap();
        assert!(log.contains("Spec 001 : spec.md") && log.contains("Spec 001 : tasks.md"));
    }

    #[test]
    fn graphe_en_cours_protege() {
        let (c, p, repo) = setup("busy");
        let s = sub(&c, p, &repo, "spec", SPEC).unwrap();
        validate(&c, s.flow.id).unwrap();
        sub(&c, p, &repo, "plan", "# Plan").unwrap();
        validate(&c, s.flow.id).unwrap();
        sub(&c, p, &repo, "tasks", TASKS).unwrap();
        c.execute(
            "INSERT INTO task_items (project_id, ext_id, title, status) VALUES (?1, 'X1', 'x', 'running')",
            params![p],
        )
        .unwrap();
        assert!(validate(&c, s.flow.id).is_err());
        assert_eq!(get(&c, s.flow.id).unwrap().stage, "tasks");
    }
}
