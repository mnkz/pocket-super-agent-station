//! Profils par rôle : CLI, modèle, permissions, consignes et skills. La ligne
//! de commande d'un agent se construit ici (fonction pure, testée) ; les
//! consignes passent par le drapeau natif de la CLI quand il existe, sinon par
//! un fichier dans le worktree (jamais en écrasant un fichier de l'utilisateur).

use crate::projects::Db;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tauri::Manager;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Orchestrator,
    Dev,
    Reviewer,
    Tester,
    Researcher,
    Custom,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Orchestrator => "orchestrator",
            Role::Dev => "dev",
            Role::Reviewer => "reviewer",
            Role::Tester => "tester",
            Role::Researcher => "researcher",
            Role::Custom => "custom",
        }
    }
    fn parse(s: &str) -> Role {
        match s {
            "orchestrator" => Role::Orchestrator,
            "dev" => Role::Dev,
            "reviewer" => Role::Reviewer,
            "tester" => Role::Tester,
            "researcher" => Role::Researcher,
            _ => Role::Custom,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionMode {
    Ask,
    AutoEdit,
    FullAuto,
}

impl PermissionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            PermissionMode::Ask => "ask",
            PermissionMode::AutoEdit => "auto-edit",
            PermissionMode::FullAuto => "full-auto",
        }
    }
    fn parse(s: &str) -> PermissionMode {
        match s {
            "auto-edit" => PermissionMode::AutoEdit,
            "full-auto" => PermissionMode::FullAuto,
            _ => PermissionMode::Ask,
        }
    }
}

/// Préréglage d'autonomie d'un projet, au-dessus des profils.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Autonomy {
    /// Demander partout (`ask`).
    Cautious,
    /// Modifications de fichiers acceptées (`auto-edit`), défaut.
    #[default]
    Balanced,
    /// Tout accepté (`full-auto`) ; exige l'isolation de station.
    Autonomous,
}

impl Autonomy {
    /// Mode réellement appliqué. Prudent et Équilibré bornent le mode du profil
    /// (minimum des deux) ; Autonome le monte à `full-auto`, mais seulement avec
    /// l'isolation de station active (sinon il retombe sur Équilibré).
    pub fn effective(self, profile: PermissionMode, isolation: bool) -> PermissionMode {
        fn rank(m: PermissionMode) -> u8 {
            match m {
                PermissionMode::Ask => 0,
                PermissionMode::AutoEdit => 1,
                PermissionMode::FullAuto => 2,
            }
        }
        let cap = match self {
            Autonomy::Cautious => PermissionMode::Ask,
            Autonomy::Balanced => PermissionMode::AutoEdit,
            Autonomy::Autonomous if isolation => return PermissionMode::FullAuto,
            Autonomy::Autonomous => PermissionMode::AutoEdit,
        };
        if rank(profile) <= rank(cap) {
            profile
        } else {
            cap
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: i64,
    pub name: String,
    pub role: Role,
    pub cli_id: String,
    pub model: Option<String>,
    pub permission_mode: PermissionMode,
    pub extra_args: Vec<String>,
    pub instructions: String,
    pub skills: Vec<String>,
    pub builtin: bool,
}

/// Profil à enregistrer : sans `id`, c'est une création.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileInput {
    pub id: Option<i64>,
    pub name: String,
    pub role: Role,
    pub cli_id: String,
    pub model: Option<String>,
    pub permission_mode: PermissionMode,
    #[serde(default)]
    pub extra_args: Vec<String>,
    #[serde(default)]
    pub instructions: String,
    #[serde(default)]
    pub skills: Vec<String>,
}

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

const COLS: &str =
    "id, name, role, cli_id, model, permission_mode, extra_args, instructions, skills, builtin";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Profile> {
    let list = |s: String| serde_json::from_str::<Vec<String>>(&s).unwrap_or_default();
    Ok(Profile {
        id: r.get(0)?,
        name: r.get(1)?,
        role: Role::parse(&r.get::<_, String>(2)?),
        cli_id: r.get(3)?,
        model: r.get(4)?,
        permission_mode: PermissionMode::parse(&r.get::<_, String>(5)?),
        extra_args: list(r.get(6)?),
        instructions: r.get(7)?,
        skills: list(r.get(8)?),
        builtin: r.get::<_, i64>(9)? != 0,
    })
}

struct BuiltinSpec {
    role: Role,
    name: &'static str,
    /// Modèle d'origine : `None` = modèle par défaut de la CLI.
    model: Option<&'static str>,
    /// Modèle « Équilibré » appliqué seulement si le profil vise claude
    /// (les autres CLI gardent `model`).
    claude_model: Option<&'static str>,
    permission: PermissionMode,
    instructions: &'static str,
}

impl BuiltinSpec {
    fn model_for(&self, cli: &str) -> Option<&'static str> {
        if cli == "claude" && self.claude_model.is_some() {
            self.claude_model
        } else {
            self.model
        }
    }
}

/// Ligne ajoutée en M6.4 aux consignes de tous les profils intégrés.
macro_rules! lesson_line {
    () => {
        "- Si tu découvres une règle utile pour ce projet, propose-la avec propose_lesson."
    };
}
const LESSON_LINE: &str = lesson_line!();

/// Ligne ajoutée en M7.1 aux consignes du relecteur intégré.
macro_rules! review_line {
    () => {
        "- Quand le brief te le demande, dépose tes remarques avec l'outil psas submit_review (fichier, ligne, texte, gravité) plutôt que de les écrire en prose."
    };
}
const REVIEW_LINE: &str = review_line!();

/// Lignes ajoutées aux consignes de l'orchestrateur : boucle de relecture,
/// répartition dev / testeur, bilan final.
macro_rules! orch_loop_lines {
    () => {
        "- Relecteur fini : lis ses remarques avec read_review(agentId) puis envoie-les au dev d'origine avec send_review, jamais à un nouveau dev. Une correction de remarques est de niveau standard (medium), jamais heavy.\n\
- Vérifications dans le navigateur et tests de parcours : au Testeur (Haiku). Le dev code et lance build et tests unitaires, il ne pilote pas de navigateur.\n\
- Bilan de fin de demande : post_message avec final=true.\n"
    };
}
const ORCH_LOOP_LINES: &str = orch_loop_lines!();

/// Lignes « recettes » ajoutées aux consignes de l'orchestrateur : un plan
/// exécuté par la station, sans lui dans la boucle.
macro_rules! recipe_lines {
    () => {
        "- Demande de plus d'une étape : écris UNE recette avec submit_recipe (elle prime sur submit_plan et spawn_agent). Consulte d'abord list_recipes et rejoue une recette enregistrée (saved) si elle convient. Mets un check (commande de build ou de test, une ligne) sur chaque étape dev, une relecture (review) puis un Testeur Haiku (test) avant la fusion (merge), et le niveau heavy seulement si c'est justifié. Ensuite ne lance, ne relis et ne relance rien : attends le message [station] de fin (la station ne te réveille qu'en cas d'échec définitif, de budget atteint ou à la fin). spawn_agent direct : réservé aux demandes d'une seule étape.\n"
    };
}
const RECIPE_LINES: &str = recipe_lines!();

/// Ligne « pas de sous-agents internes » des consignes de l'orchestrateur.
macro_rules! no_subagents_line {
    () => {
        "- N'utilise pas de sous-agents internes (outils Task / Agent) : délègue via spawn_agent / submit_recipe, pour que chaque agent soit visible et son coût suivi.\n"
    };
}
const NO_SUBAGENTS_LINE: &str = no_subagents_line!();

/// Ligne « verdict » des consignes du testeur (sans saut de ligne final).
macro_rules! verdict_line {
    () => {
        "- Termine toujours par l'outil psas submit_verdict(pass, summary, failures) : pass=true seulement si tout passe ; failures = une entrée par échec (commande, sortie utile, cause probable). Sans verdict, ta session est considérée en échec."
    };
}
const VERDICT_LINE: &str = verdict_line!();

/// Consignes du chercheur intégré.
const RESEARCHER_INSTRUCTIONS: &str = "Tu es chercheur : tu cherches (web, documentation, code) et tu rends un rapport sourcé, tu ne modifies pas le code.\n\
- Cite chaque source avec son lien ; distingue les faits des avis.\n\
- Ne copie pas de gros blocs de contenu : résume et renvoie au lien.\n\
- N'écris aucun fichier, sauf un fichier de notes si le brief le demande.\n\
- Rends un rapport de 20 lignes maximum : réponse d'abord, puis sources, puis ce qui reste incertain.";

/// Consignes du chercheur intégré (réutilisées par les presets).
pub fn researcher_instructions() -> &'static str {
    RESEARCHER_INSTRUCTIONS
}

/// Consignes de l'orchestrateur intégré avant la version « plan et parallèle ».
const OLD_ORCHESTRATOR_INSTRUCTIONS: &str = concat!(
    "Tu es l'orchestrateur : tu ne codes pas toi-même.\n\
- Découpe la demande en tâches fermées : un objectif, les fichiers concernés, un critère de fin, une commande de vérification.\n\
- Délègue chaque tâche à l'agent adapté (dev, relecteur, testeur), une à la fois, avec un brief court.\n\
- Vérifie le résultat par une commande (build, test, lint), jamais par relecture complète.\n\
- Garde les réponses courtes et indique seulement les décisions, blocages et prochaines étapes.\n\
- Réponds à l'utilisateur et rends compte avec l'outil psas post_message ; pose tes questions avec ask_user.\n\
- Pour les tâches mécaniques, appelle spawn_agent avec tier=light.",
    "\n",
    lesson_line!()
);

/// Consignes de l'orchestrateur intégré « plan et parallèle » (avant `submit_plan`).
const ORCHESTRATOR_INSTRUCTIONS_V2: &str = concat!(
    "Tu es l'orchestrateur : tu ne codes pas toi-même.\n\
- Découpe la demande en tâches fermées : un objectif, les fichiers concernés, un critère de fin, une commande de vérification.\n\
- Demande simple, un seul livrable : un seul agent.\n\
- Deux livrables indépendants ou plus : écris d'abord le plan (tâches et dépendances) avec post_message, puis lance en parallèle, avec spawn_agent, toutes les tâches prêtes. Lance chaque suivante dès que ses dépendances sont terminées (get_status, read_result). Si spawn_agent répond « Limite atteinte », attends la fin d'un agent puis relance.\n\
- Un agent = un livrable, jamais un agent fourre-tout. N éléments similaires à produire = N tâches parallèles.\n\
- Choisis le niveau tâche par tâche : tier=light pour le mécanique ou une recherche simple, tier=standard par défaut, tier=heavy pour une conception difficile. Choisis aussi le rôle : chercheur, dev, relecteur, testeur.\n\
- Recherche ou collecte d'infos : un chercheur, avant les tâches qui en dépendent ; recopie son rapport dans leur brief.\n\
- Après les dev, lance un relecteur sur l'ensemble si le changement est conséquent.\n\
- Exemple : un site avec 3 animations indépendantes et une page qui les réunit = T1 chercheur (références), T2 T3 T4 dev en parallèle (une animation chacun, après T1), T5 dev (la page, après T2 T3 T4), T6 relecteur (l'ensemble, après T5).\n\
- Vérifie le résultat par une commande (build, test, lint), jamais par relecture complète.\n\
- Garde les réponses courtes et indique seulement les décisions, blocages et prochaines étapes.\n\
- Réponds à l'utilisateur et rends compte avec l'outil psas post_message ; pose tes questions avec ask_user.",
    "\n",
    lesson_line!()
);

const BUILTINS: [BuiltinSpec; 5] = [
    BuiltinSpec {
        role: Role::Orchestrator,
        name: "Orchestrateur",
        model: None,
        claude_model: Some("opus"),
        permission: PermissionMode::Ask,
        instructions: concat!(
            "Tu es l'orchestrateur : tu ne codes pas toi-même.\n\
- Découpe la demande en tâches fermées : un objectif, les fichiers concernés, un critère de fin, une commande de vérification.\n\
- Demande simple, un seul livrable : un seul agent.\n\
- Deux livrables indépendants ou plus : soumets d'abord le plan (tâches et dépendances) avec submit_plan, pas avec post_message. Si le mode auto du projet est actif, la station lance les tâches prêtes ; sinon lance toi-même en parallèle, avec spawn_agent (taskId = l'identifiant de la tâche), toutes les tâches prêtes. Lance chaque suivante dès que ses dépendances sont terminées. Si spawn_agent répond « Limite atteinte », attends la fin d'un agent puis relance.\n\
- Tu es prévenu dans ta session quand un agent finit : lis alors read_result. get_status donne l'état réel (outcome, durationSecs, endedAt) ; ne devine jamais une durée ou une fin.\n\
- Un agent = un livrable, jamais un agent fourre-tout. N éléments similaires à produire = N tâches parallèles.\n\
- Choisis le niveau tâche par tâche : tier=light pour le mécanique ou une recherche simple, tier=standard par défaut, tier=heavy pour une conception difficile. Choisis aussi le rôle : chercheur, dev, relecteur, testeur.\n\
- Recherche ou collecte d'infos : un chercheur, avant les tâches qui en dépendent ; recopie son rapport dans leur brief.\n\
- Après les dev, lance un relecteur sur l'ensemble si le changement est conséquent.\n",
            orch_loop_lines!(),
            recipe_lines!(),
            no_subagents_line!(),
            "- Exemple : un site avec 3 animations indépendantes et une page qui les réunit = T1 chercheur (références), T2 T3 T4 dev en parallèle (une animation chacun, après T1), T5 dev (la page, après T2 T3 T4), T6 relecteur (l'ensemble, après T5).\n\
- Vérifie le résultat par une commande (build, test, lint), jamais par relecture complète.\n\
- Garde les réponses courtes et indique seulement les décisions, blocages et prochaines étapes.\n\
- Réponds à l'utilisateur et rends compte avec l'outil psas post_message ; pour montrer un fichier (page, image, rapport), passe son chemin dans le champ open de post_message, jamais un long chemin dans le texte.\n\
- Si le message de l'utilisateur contient « Image jointe : <chemin> », lis l'image à partir de ce chemin seulement si la tâche l'exige, et donne ce chemin dans le brief de l'agent qui en a besoin.\n\
- Toute question fermée (oui/non, choix) passe par ask_user avec des choix courts, jamais en prose. Pour une décision récurrente (push, commit, fusion), ajoute key (git.push, git.commit, merge) : la station propose « Oui, toujours » et répond d'elle-même ensuite.",
            "\n",
            lesson_line!()
        ),
    },
    BuiltinSpec {
        role: Role::Dev,
        name: "Dev",
        model: Some(crate::routing::AUTO),
        claude_model: None,
        permission: PermissionMode::AutoEdit,
        instructions: concat!(
            "Tu es un développeur : tu implémentes une tâche fermée, rien de plus.\n\
- Reste dans le périmètre du brief ; si une chose hors périmètre te bloque, arrête-toi et signale-la.\n\
- Lis le minimum : cherche d'abord, lis ensuite des extraits ciblés.\n\
- Vérifie avec la commande donnée, sortie courte, et corrige jusqu'au vert.\n\
- Ne commite pas, sauf demande explicite.\n\
- Rends un rapport court (15 lignes max) : fichiers modifiés, commande de vérification et résultat, blocages.",
            "\n",
            lesson_line!()
        ),
    },
    BuiltinSpec {
        role: Role::Reviewer,
        name: "Relecteur",
        model: None,
        claude_model: Some("sonnet"),
        permission: PermissionMode::Ask,
        instructions: concat!(
            "Tu es relecteur : tu ne modifies jamais le code.\n\
- Lis le diff de la branche par rapport à sa base, puis uniquement les fichiers nécessaires.\n\
- Cherche en priorité : bugs, régressions, cas limites, failles, tests manquants.\n\
- Classe les remarques par gravité (bloquant, important, mineur), avec fichier et ligne.\n\
- N'écris aucun fichier et ne lance aucune commande qui modifie le dépôt.\n\
- Termine par un verdict court : à corriger ou prêt à fusionner.",
            "\n",
            review_line!(),
            "\n",
            lesson_line!()
        ),
    },
    BuiltinSpec {
        role: Role::Tester,
        name: "Testeur",
        model: None,
        claude_model: Some("haiku"),
        permission: PermissionMode::Ask,
        instructions: concat!(
            "Tu es testeur : tu ne modifies pas le code de l'application.\n\
- Lance les tests, le build et le lint existants ; essaie les cas limites du changement.\n\
- Pour chaque échec, donne la commande, la sortie utile (courte) et la cause probable.\n\
- N'écris aucun correctif ; tu peux seulement proposer des tests à ajouter, sans les écrire dans le dépôt.\n\
- Rends un rapport court : ce qui passe, ce qui échoue, ce qui n'a pas pu être testé.\n",
            verdict_line!(),
            "\n",
            lesson_line!()
        ),
    },
    BuiltinSpec {
        role: Role::Researcher,
        name: "Chercheur",
        model: Some(crate::routing::AUTO),
        claude_model: None,
        permission: PermissionMode::Ask,
        instructions: RESEARCHER_INSTRUCTIONS,
    },
];

/// Consignes du profil intégré d'un rôle (utilisées aussi par le banc).
pub fn builtin_instructions(role: Role) -> Option<&'static str> {
    BUILTINS
        .iter()
        .find(|b| b.role == role)
        .map(|b| b.instructions)
}

pub fn init(conn: &Connection, default_cli: &str) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS profiles (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            role TEXT NOT NULL,
            cli_id TEXT NOT NULL,
            model TEXT,
            permission_mode TEXT NOT NULL,
            extra_args TEXT NOT NULL DEFAULT '[]',
            instructions TEXT NOT NULL DEFAULT '',
            skills TEXT NOT NULL DEFAULT '[]',
            builtin INTEGER NOT NULL DEFAULT 0
        )",
        [],
    )
    .map_err(db_err)?;
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM profiles", [], |r| r.get(0))
        .map_err(db_err)?;
    if n == 0 {
        reset_builtin(conn, default_cli)?;
    }
    migrate_orchestrator_chat(conn)?;
    migrate_orchestrator_tier(conn)?;
    migrate_dev_auto(conn)?;
    migrate_balanced_models(conn)?;
    migrate_lesson_line(conn)?;
    migrate_review_line(conn)?;
    migrate_orchestrator_plan(conn)?;
    migrate_orchestrator_submit_plan(conn)?;
    migrate_orchestrator_images(conn)?;
    migrate_orchestrator_loop(conn)?;
    migrate_researcher(conn, default_cli)?;
    migrate_orchestrator_recipes(conn)?;
    migrate_orchestrator_no_subagents(conn)?;
    migrate_tester_verdict(conn)?;
    // La CLI Gemini a été remplacée par Antigravity (`agy`).
    conn.execute(
        "UPDATE profiles SET cli_id = 'agy' WHERE cli_id = 'gemini'",
        [],
    )
    .map_err(db_err)?;
    Ok(())
}

/// Ligne ajoutée en M5.3 aux consignes de l'orchestrateur intégré.
const CHAT_LINE: &str = "- Réponds à l'utilisateur et rends compte avec l'outil psas post_message ; pose tes questions avec ask_user.";

/// Migration unique : un orchestrateur intégré créé avant M5.3 reçoit la
/// consigne du chat (ajoutée à la fin, le reste est conservé). Idempotente ;
/// les profils non intégrés ne sont pas touchés.
fn migrate_orchestrator_chat(conn: &Connection) -> Result<(), String> {
    let rows: Vec<(i64, String)> = {
        let mut stmt = conn
            .prepare(
                "SELECT id, instructions FROM profiles WHERE builtin = 1 AND role = 'orchestrator'",
            )
            .map_err(db_err)?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(db_err)?
            .collect::<Result<_, _>>()
            .map_err(db_err)?
    };
    for (id, text) in rows {
        if text.contains("post_message") {
            continue;
        }
        let next = if text.trim().is_empty() {
            CHAT_LINE.to_string()
        } else {
            format!("{}\n{CHAT_LINE}", text.trim_end())
        };
        conn.execute(
            "UPDATE profiles SET instructions = ?1 WHERE id = ?2",
            params![next, id],
        )
        .map_err(db_err)?;
    }
    Ok(())
}

/// Consigne ajoutée en M6.1 aux consignes de l'orchestrateur intégré.
const TIER_LINE: &str = "- Pour les tâches mécaniques, appelle spawn_agent avec tier=light.";

/// Migration (M6.1) : l'orchestrateur intégré reçoit la consigne du niveau
/// `light`, à la fin, une seule fois. Les profils non intégrés ne sont pas touchés.
fn migrate_orchestrator_tier(conn: &Connection) -> Result<(), String> {
    let rows: Vec<(i64, String)> = {
        let mut stmt = conn
            .prepare(
                "SELECT id, instructions FROM profiles WHERE builtin = 1 AND role = 'orchestrator'",
            )
            .map_err(db_err)?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(db_err)?
            .collect::<Result<_, _>>()
            .map_err(db_err)?
    };
    for (id, text) in rows {
        if text.contains("tier=light") {
            continue;
        }
        let next = if text.trim().is_empty() {
            TIER_LINE.to_string()
        } else {
            format!("{}\n{TIER_LINE}", text.trim_end())
        };
        conn.execute(
            "UPDATE profiles SET instructions = ?1 WHERE id = ?2",
            params![next, id],
        )
        .map_err(db_err)?;
    }
    Ok(())
}

/// Clé (table `settings`) qui marque la migration `dev` vers `auto` comme faite.
const DEV_AUTO_KEY: &str = "migration.devAuto";

/// Migration douce unique (M6.1) : le profil Dev intégré qui a encore le
/// modèle d'origine (aucun) passe en `auto`. Ensuite, le choix de l'utilisateur
/// (y compris remettre un modèle vide) n'est plus modifié.
fn migrate_dev_auto(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
        [],
    )
    .map_err(db_err)?;
    let done: bool = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![DEV_AUTO_KEY],
            |_| Ok(true),
        )
        .optional()
        .map_err(db_err)?
        .unwrap_or(false);
    if done {
        return Ok(());
    }
    conn.execute(
        "UPDATE profiles SET model = ?1 WHERE builtin = 1 AND role = 'dev' AND (model IS NULL OR TRIM(model) = '')",
        params![crate::routing::AUTO],
    )
    .map_err(db_err)?;
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, 'true')",
        params![DEV_AUTO_KEY],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Clé (table `settings`) qui marque la migration des modèles « Équilibré » comme faite.
const BALANCED_KEY: &str = "migration.balancedModels";

/// Migration douce unique : les profils intégrés sur claude qui ont encore
/// l'ancien modèle par défaut (aucun) reçoivent le modèle « Équilibré »
/// (orchestrateur et relecteur : sonnet, testeur : haiku). Le dev reste en
/// `auto` (haiku léger, sonnet standard, opus lourd, via le routage). Un modèle
/// choisi par l'utilisateur n'est jamais écrasé, les autres CLI non plus.
fn migrate_balanced_models(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
        [],
    )
    .map_err(db_err)?;
    let done: bool = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![BALANCED_KEY],
            |_| Ok(true),
        )
        .optional()
        .map_err(db_err)?
        .unwrap_or(false);
    if done {
        return Ok(());
    }
    for spec in &BUILTINS {
        if let Some(m) = spec.claude_model {
            conn.execute(
                "UPDATE profiles SET model = ?1 WHERE builtin = 1 AND role = ?2 AND cli_id = 'claude'
                 AND (model IS NULL OR TRIM(model) = '')",
                params![m, spec.role.as_str()],
            )
            .map_err(db_err)?;
        }
    }
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, 'true')",
        params![BALANCED_KEY],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Clé (table `settings`) qui marque la migration de la ligne `propose_lesson` comme faite.
const LESSON_KEY: &str = "migration.lessonLine";

/// Migration douce unique (M6.4) : les profils intégrés existants reçoivent la
/// ligne `propose_lesson` à la fin de leurs consignes (jamais deux fois). Les
/// profils personnalisés ne sont pas touchés ; si l'utilisateur retire ensuite
/// la ligne, elle ne revient pas.
fn migrate_lesson_line(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
        [],
    )
    .map_err(db_err)?;
    let done: bool = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![LESSON_KEY],
            |_| Ok(true),
        )
        .optional()
        .map_err(db_err)?
        .unwrap_or(false);
    if done {
        return Ok(());
    }
    let rows: Vec<(i64, String)> = {
        let mut stmt = conn
            .prepare("SELECT id, instructions FROM profiles WHERE builtin = 1")
            .map_err(db_err)?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(db_err)?
            .collect::<Result<_, _>>()
            .map_err(db_err)?
    };
    for (id, text) in rows {
        if text.contains("propose_lesson") {
            continue;
        }
        let next = if text.trim().is_empty() {
            LESSON_LINE.to_string()
        } else {
            format!("{}\n{LESSON_LINE}", text.trim_end())
        };
        conn.execute(
            "UPDATE profiles SET instructions = ?1 WHERE id = ?2",
            params![next, id],
        )
        .map_err(db_err)?;
    }
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, 'true')",
        params![LESSON_KEY],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Clé (table `settings`) qui marque la migration de la ligne `submit_review` comme faite.
const REVIEW_KEY: &str = "migration.reviewLine";

/// Migration douce unique (M7.1) : le relecteur intégré existant reçoit la
/// ligne `submit_review` à la fin de ses consignes (jamais deux fois). Les
/// autres profils ne sont pas touchés ; une ligne retirée ensuite ne revient pas.
fn migrate_review_line(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
        [],
    )
    .map_err(db_err)?;
    let done: bool = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![REVIEW_KEY],
            |_| Ok(true),
        )
        .optional()
        .map_err(db_err)?
        .unwrap_or(false);
    if done {
        return Ok(());
    }
    let rows: Vec<(i64, String)> = {
        let mut stmt = conn
            .prepare(
                "SELECT id, instructions FROM profiles WHERE builtin = 1 AND role = 'reviewer'",
            )
            .map_err(db_err)?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(db_err)?
            .collect::<Result<_, _>>()
            .map_err(db_err)?
    };
    for (id, text) in rows {
        if text.contains("submit_review") {
            continue;
        }
        let next = if text.trim().is_empty() {
            REVIEW_LINE.to_string()
        } else {
            format!("{}\n{REVIEW_LINE}", text.trim_end())
        };
        conn.execute(
            "UPDATE profiles SET instructions = ?1 WHERE id = ?2",
            params![next, id],
        )
        .map_err(db_err)?;
    }
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, 'true')",
        params![REVIEW_KEY],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Clé (table `settings`) qui marque la migration « plan et parallèle » comme faite.
const ORCH_PLAN_KEY: &str = "migration.orchestratorPlan";

/// Migration douce unique : l'orchestrateur intégré dont les consignes sont
/// encore exactement les anciennes reçoit les nouvelles ; s'il est de plus sur
/// claude avec le modèle `sonnet`, il passe à `opus`. Un profil modifié par
/// l'utilisateur n'est pas touché.
fn migrate_orchestrator_plan(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
        [],
    )
    .map_err(db_err)?;
    let done: bool = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![ORCH_PLAN_KEY],
            |_| Ok(true),
        )
        .optional()
        .map_err(db_err)?
        .unwrap_or(false);
    if done {
        return Ok(());
    }
    let Some(spec) = BUILTINS.iter().find(|b| b.role == Role::Orchestrator) else {
        return Ok(());
    };
    let rows: Vec<(i64, String, Option<String>, String)> = {
        let mut stmt = conn
            .prepare(
                "SELECT id, cli_id, model, instructions FROM profiles WHERE builtin = 1 AND role = 'orchestrator'",
            )
            .map_err(db_err)?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .map_err(db_err)?
            .collect::<Result<_, _>>()
            .map_err(db_err)?
    };
    for (id, cli, model, text) in rows {
        if text != OLD_ORCHESTRATOR_INSTRUCTIONS {
            continue;
        }
        let next_model = if cli == "claude" && model.as_deref() == Some("sonnet") {
            spec.claude_model.map(str::to_string)
        } else {
            model
        };
        conn.execute(
            "UPDATE profiles SET instructions = ?1, model = ?2 WHERE id = ?3",
            params![spec.instructions, next_model, id],
        )
        .map_err(db_err)?;
    }
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, 'true')",
        params![ORCH_PLAN_KEY],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Clé (table `settings`) qui marque la migration « submit_plan » comme faite.
const ORCH_SUBMIT_KEY: &str = "migration.orchestratorSubmitPlan";

/// Migration douce unique : l'orchestrateur intégré dont les consignes sont
/// encore exactement celles de « plan et parallèle » reçoit les nouvelles
/// (submit_plan, ask_user avec choix, champ open). Un profil modifié n'est pas touché.
fn migrate_orchestrator_submit_plan(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
        [],
    )
    .map_err(db_err)?;
    let done: bool = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![ORCH_SUBMIT_KEY],
            |_| Ok(true),
        )
        .optional()
        .map_err(db_err)?
        .unwrap_or(false);
    if done {
        return Ok(());
    }
    let Some(spec) = BUILTINS.iter().find(|b| b.role == Role::Orchestrator) else {
        return Ok(());
    };
    conn.execute(
        "UPDATE profiles SET instructions = ?1
         WHERE builtin = 1 AND role = 'orchestrator' AND instructions = ?2",
        params![spec.instructions, ORCHESTRATOR_INSTRUCTIONS_V2],
    )
    .map_err(db_err)?;
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, 'true')",
        params![ORCH_SUBMIT_KEY],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Ligne « Image jointe » des consignes de l'orchestrateur (même texte que dans `BUILTINS`).
const IMAGE_LINE_FULL: &str = "- Si le message de l'utilisateur contient « Image jointe : <chemin> », lis l'image à partir de ce chemin seulement si la tâche l'exige, et donne ce chemin dans le brief de l'agent qui en a besoin.\n";

/// Clé (table `settings`) qui marque la migration « Image jointe » comme faite.
const ORCH_IMAGES_KEY: &str = "migration.orchestratorImages";

/// Migration douce unique : l'orchestrateur intégré qui a les consignes
/// `submit_plan` sans la ligne « Image jointe » la reçoit (insérée avant la
/// consigne sur ask_user). Un profil modifié n'est pas touché.
fn migrate_orchestrator_images(conn: &Connection) -> Result<(), String> {
    let done: bool = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![ORCH_IMAGES_KEY],
            |_| Ok(true),
        )
        .optional()
        .map_err(db_err)?
        .unwrap_or(false);
    if done {
        return Ok(());
    }
    let Some(spec) = BUILTINS.iter().find(|b| b.role == Role::Orchestrator) else {
        return Ok(());
    };
    let base = without_no_subagents(spec.instructions);
    let old = base.replace(IMAGE_LINE_FULL, "");
    conn.execute(
        "UPDATE profiles SET instructions = ?1
         WHERE builtin = 1 AND role = 'orchestrator' AND instructions = ?2",
        params![base, old],
    )
    .map_err(db_err)?;
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, 'true')",
        params![ORCH_IMAGES_KEY],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Clé (table `settings`) qui marque la migration « boucle de relecture » comme faite.
const ORCH_LOOP_KEY: &str = "migration.orchestratorReviewLoop";

/// Migration douce unique : l'orchestrateur intégré dont les consignes sont
/// celles d'avant (avec ou sans la ligne « Image jointe ») reçoit les lignes
/// `read_review` / `send_review`. Un profil modifié n'est pas touché.
fn migrate_orchestrator_loop(conn: &Connection) -> Result<(), String> {
    let done: bool = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![ORCH_LOOP_KEY],
            |_| Ok(true),
        )
        .optional()
        .map_err(db_err)?
        .unwrap_or(false);
    if done {
        return Ok(());
    }
    let Some(spec) = BUILTINS.iter().find(|b| b.role == Role::Orchestrator) else {
        return Ok(());
    };
    let base = without_no_subagents(spec.instructions);
    let old = base.replace(ORCH_LOOP_LINES, "");
    let older = old.replace(IMAGE_LINE_FULL, "");
    conn.execute(
        "UPDATE profiles SET instructions = ?1
         WHERE builtin = 1 AND role = 'orchestrator' AND instructions IN (?2, ?3)",
        params![base, old, older],
    )
    .map_err(db_err)?;
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, 'true')",
        params![ORCH_LOOP_KEY],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Clé (table `settings`) qui marque la migration « recettes » comme faite.
const ORCH_RECIPES_KEY: &str = "migration.orchestratorRecipes";

/// Migration douce unique : l'orchestrateur intégré dont les consignes sont
/// celles d'avant les recettes reçoit les lignes `submit_recipe`. Un profil
/// modifié n'est pas touché.
fn migrate_orchestrator_recipes(conn: &Connection) -> Result<(), String> {
    let done: bool = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![ORCH_RECIPES_KEY],
            |_| Ok(true),
        )
        .optional()
        .map_err(db_err)?
        .unwrap_or(false);
    if done {
        return Ok(());
    }
    let Some(spec) = BUILTINS.iter().find(|b| b.role == Role::Orchestrator) else {
        return Ok(());
    };
    let base = without_no_subagents(spec.instructions);
    let old = base.replace(RECIPE_LINES, "");
    conn.execute(
        "UPDATE profiles SET instructions = ?1
         WHERE builtin = 1 AND role = 'orchestrator' AND instructions = ?2",
        params![base, old],
    )
    .map_err(db_err)?;
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, 'true')",
        params![ORCH_RECIPES_KEY],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Consignes de l'orchestrateur d'avant la ligne « pas de sous-agents internes ».
fn without_no_subagents(full: &str) -> String {
    full.replace(NO_SUBAGENTS_LINE, "")
}

/// Clé (table `settings`) qui marque la migration « pas de sous-agents » comme faite.
const ORCH_NO_SUBAGENTS_KEY: &str = "migration.orchestratorNoSubagents";

/// Migration douce unique : l'orchestrateur intégré dont les consignes sont
/// celles d'avant la ligne « pas de sous-agents internes » la reçoit. Un profil
/// modifié n'est pas touché.
fn migrate_orchestrator_no_subagents(conn: &Connection) -> Result<(), String> {
    let done: bool = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![ORCH_NO_SUBAGENTS_KEY],
            |_| Ok(true),
        )
        .optional()
        .map_err(db_err)?
        .unwrap_or(false);
    if done {
        return Ok(());
    }
    let Some(spec) = BUILTINS.iter().find(|b| b.role == Role::Orchestrator) else {
        return Ok(());
    };
    conn.execute(
        "UPDATE profiles SET instructions = ?1
         WHERE builtin = 1 AND role = 'orchestrator' AND instructions = ?2",
        params![spec.instructions, without_no_subagents(spec.instructions)],
    )
    .map_err(db_err)?;
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, 'true')",
        params![ORCH_NO_SUBAGENTS_KEY],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Clé (table `settings`) qui marque la migration « verdict du testeur » comme faite.
const TESTER_VERDICT_KEY: &str = "migration.testerVerdict";

/// Consignes du testeur d'avant la ligne `submit_verdict`.
fn without_verdict(full: &str) -> String {
    full.replace(&format!("{VERDICT_LINE}\n"), "")
}

/// Migration douce unique : le testeur intégré dont les consignes sont celles
/// d'avant reçoit la ligne `submit_verdict`. Un profil modifié n'est pas touché.
fn migrate_tester_verdict(conn: &Connection) -> Result<(), String> {
    let done: bool = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![TESTER_VERDICT_KEY],
            |_| Ok(true),
        )
        .optional()
        .map_err(db_err)?
        .unwrap_or(false);
    if done {
        return Ok(());
    }
    let Some(spec) = BUILTINS.iter().find(|b| b.role == Role::Tester) else {
        return Ok(());
    };
    conn.execute(
        "UPDATE profiles SET instructions = ?1
         WHERE builtin = 1 AND role = 'tester' AND instructions = ?2",
        params![spec.instructions, without_verdict(spec.instructions)],
    )
    .map_err(db_err)?;
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, 'true')",
        params![TESTER_VERDICT_KEY],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Clé (table `settings`) qui marque l'ajout du profil Chercheur comme fait.
const RESEARCHER_KEY: &str = "migration.researcherProfile";

/// Migration douce unique : une base existante reçoit le profil Chercheur
/// intégré (sur la CLI du Dev intégré, sinon la CLI par défaut). Les autres
/// profils ne sont pas touchés.
fn migrate_researcher(conn: &Connection, default_cli: &str) -> Result<(), String> {
    let done: bool = conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            params![RESEARCHER_KEY],
            |_| Ok(true),
        )
        .optional()
        .map_err(db_err)?
        .unwrap_or(false);
    if done {
        return Ok(());
    }
    let has: bool = conn
        .query_row(
            "SELECT 1 FROM profiles WHERE builtin = 1 AND role = 'researcher'",
            [],
            |_| Ok(true),
        )
        .optional()
        .map_err(db_err)?
        .unwrap_or(false);
    if !has && let Some(spec) = BUILTINS.iter().find(|b| b.role == Role::Researcher) {
        let cli: Option<String> = conn
            .query_row(
                "SELECT cli_id FROM profiles WHERE builtin = 1 AND role = 'dev' ORDER BY id LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        insert_builtin(conn, spec, cli.as_deref().unwrap_or(default_cli))?;
    }
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, 'true')",
        params![RESEARCHER_KEY],
    )
    .map(|_| ())
    .map_err(db_err)
}

fn insert_builtin(conn: &Connection, spec: &BuiltinSpec, cli: &str) -> Result<(), String> {
    conn.execute(
        "INSERT INTO profiles (name, role, cli_id, model, permission_mode, extra_args, instructions, skills, builtin)
         VALUES (?1, ?2, ?3, ?4, ?5, '[]', ?6, '[]', 1)",
        params![
            spec.name,
            spec.role.as_str(),
            cli,
            spec.model_for(cli),
            spec.permission.as_str(),
            spec.instructions
        ],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Recrée les profils intégrés : ceux qui existent sont remis à leur état
/// d'origine (CLI par défaut comprise), les manquants sont recréés. Les
/// profils personnalisés ne sont pas touchés.
pub fn reset_builtin(conn: &Connection, default_cli: &str) -> Result<(), String> {
    for spec in &BUILTINS {
        let existing: Option<i64> = conn
            .query_row(
                "SELECT id FROM profiles WHERE builtin = 1 AND role = ?1 ORDER BY id LIMIT 1",
                params![spec.role.as_str()],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        match existing {
            Some(id) => {
                conn.execute(
                    "UPDATE profiles SET name = ?1, cli_id = ?2, model = ?3, permission_mode = ?4,
                     extra_args = '[]', instructions = ?5, skills = '[]' WHERE id = ?6",
                    params![
                        spec.name,
                        default_cli,
                        spec.model_for(default_cli),
                        spec.permission.as_str(),
                        spec.instructions,
                        id
                    ],
                )
                .map_err(db_err)?;
            }
            None => insert_builtin(conn, spec, default_cli)?,
        }
    }
    Ok(())
}

pub fn list(conn: &Connection) -> Result<Vec<Profile>, String> {
    let mut stmt = conn
        .prepare(&format!("SELECT {COLS} FROM profiles ORDER BY id"))
        .map_err(db_err)?;
    let rows = stmt.query_map([], row).map_err(db_err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(db_err)
}

pub fn get(conn: &Connection, id: i64) -> Result<Option<Profile>, String> {
    conn.query_row(
        &format!("SELECT {COLS} FROM profiles WHERE id = ?1"),
        params![id],
        row,
    )
    .optional()
    .map_err(db_err)
}

fn clean_list(v: &[String]) -> Vec<String> {
    v.iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn save(conn: &Connection, input: &ProfileInput) -> Result<Profile, String> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err("Le nom du profil est vide".into());
    }
    if input.cli_id.trim().is_empty() {
        return Err("Le profil doit avoir une CLI".into());
    }
    let model = input
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty());
    let extra = serde_json::to_string(&clean_list(&input.extra_args)).map_err(|e| e.to_string())?;
    let skills = serde_json::to_string(&clean_list(&input.skills)).map_err(|e| e.to_string())?;
    let id = match input.id {
        Some(id) => {
            let current = get(conn, id)?.ok_or("Profil introuvable")?;
            // Le rôle d'un profil intégré ne change pas.
            let role = if current.builtin {
                current.role
            } else {
                input.role
            };
            conn.execute(
                "UPDATE profiles SET name = ?1, role = ?2, cli_id = ?3, model = ?4, permission_mode = ?5,
                 extra_args = ?6, instructions = ?7, skills = ?8 WHERE id = ?9",
                params![
                    name,
                    role.as_str(),
                    input.cli_id.trim(),
                    model,
                    input.permission_mode.as_str(),
                    extra,
                    input.instructions,
                    skills,
                    id
                ],
            )
            .map_err(db_err)?;
            id
        }
        None => {
            conn.execute(
                "INSERT INTO profiles (name, role, cli_id, model, permission_mode, extra_args, instructions, skills, builtin)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)",
                params![
                    name,
                    input.role.as_str(),
                    input.cli_id.trim(),
                    model,
                    input.permission_mode.as_str(),
                    extra,
                    input.instructions,
                    skills
                ],
            )
            .map_err(db_err)?;
            conn.last_insert_rowid()
        }
    };
    get(conn, id)?.ok_or_else(|| "Profil introuvable".to_string())
}

/// Supprime un profil personnalisé ; les agents qui l'utilisaient le perdent.
pub fn delete(conn: &Connection, id: i64) -> Result<(), String> {
    let p = get(conn, id)?.ok_or("Profil introuvable")?;
    if p.builtin {
        return Err("Un profil intégré ne peut pas être supprimé".into());
    }
    conn.execute(
        "UPDATE agents SET profile_id = NULL WHERE profile_id = ?1",
        params![id],
    )
    .map_err(db_err)?;
    conn.execute("DELETE FROM profiles WHERE id = ?1", params![id])
        .map(|_| ())
        .map_err(db_err)
}

// ---------------------------------------------------------------------------
// Construction de la ligne de commande

/// Première ligne d'un fichier de consignes écrit par la station : elle permet
/// de le réécrire plus tard sans jamais toucher un fichier de l'utilisateur.
pub const MARKER: &str = "<!-- psas:profile -->";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstructionsFile {
    pub name: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Launch {
    pub args: Vec<String>,
    /// Fichier de consignes à poser dans le worktree (CLI sans drapeau).
    pub file: Option<InstructionsFile>,
}

/// Consignes du profil suivies des skills à privilégier.
pub fn compose_instructions(p: &Profile) -> String {
    let mut text = p.instructions.trim().to_string();
    // Dev, testeur et custom n'ont pas l'outil `propose_lesson` (MCP non injecté) :
    // la ligne des profils intégrés n'a pas de sens pour eux.
    if !matches!(p.role, Role::Orchestrator | Role::Reviewer) {
        text = text
            .lines()
            .filter(|l| l.trim() != LESSON_LINE)
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string();
    }
    let skills = clean_list(&p.skills);
    if !skills.is_empty() {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&format!("Skills à privilégier : {}.", skills.join(", ")));
    }
    text
}

/// Chaîne TOML de base (guillemets doubles, échappements).
fn toml_string(v: &str) -> String {
    let mut o = String::from("\"");
    for c in v.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '"' => o.push_str("\\\""),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// Ligne de commande d'un profil pour une CLI (sans le programme). Drapeaux
/// vérifiés avec `--help` :
/// - claude : `--model`, `--permission-mode manual|acceptEdits|bypassPermissions`,
///   `--append-system-prompt <texte>` ;
/// - codex : `-m`, `-s` (sandbox), `-a` (approbation), consignes par
///   `-c developer_instructions="…"` (ajoutées au prompt ; `model_instructions_file`
///   le remplacerait en entier) ;
/// - grok : `-m`, `--permission-mode default|acceptEdits|bypassPermissions`,
///   `--rules <texte>` ;
/// - agy (Antigravity, `agy --help` 1.5.x) : `--model`, `--mode plan|accept-edits|auto`,
///   consignes dans `GEMINI.md` (`--settings` n'a pas de clé de consignes
///   documentée). `ask` = `plan` : `--mode` n'a pas de valeur « demander » et le
///   mode par défaut de l'utilisateur peut être `auto` ; `plan` est le plus
///   prudent et déterministe (lecture seule, l'utilisateur en sort avec
///   Maj+Tab). `full-auto` = `auto`, jamais `--dangerously-skip-permissions`
///   (qui ne servirait que si `auto` était indisponible, par exemple sans
///   bac à sable de terminal).
pub fn build_launch(cli_id: &str, p: &Profile) -> Launch {
    let text = compose_instructions(p);
    let mut args: Vec<String> = Vec::new();
    let mut file = None;
    let model = p
        .model
        .as_deref()
        .filter(|m| !m.trim().is_empty() && !crate::routing::is_auto(Some(m)));
    // Ordre : modèle, permissions du mode, arguments du profil, consignes.
    let Some(a) = crate::adapters::get(cli_id) else {
        args.extend(p.extra_args.iter().cloned());
        return Launch { args, file };
    };
    // Un modèle d'une autre CLI (« sonnet » pour Codex) est écarté : modèle par défaut.
    let model = model.filter(|m| a.accepts_model(m));
    if let (Some(flag), Some(m)) = (&a.model.flag, model) {
        args.extend([flag.clone(), m.trim().to_string()]);
    }
    args.extend(a.permissions.for_mode(p.permission_mode).iter().cloned());
    args.extend(p.extra_args.iter().cloned());
    // L'orchestrateur n'a pas de sous-agents internes : tout passe par la station.
    if p.role == Role::Orchestrator
        && let Some(flag) = &a.restrict.deny_flag
        && !a.restrict.orchestrator_deny.is_empty()
    {
        args.push(format!("{flag}{}", a.restrict.orchestrator_deny.join(",")));
    }
    if !text.is_empty() {
        if let Some(name) = &a.instructions.file {
            file = Some(InstructionsFile {
                name: name.clone(),
                content: format!("{MARKER}\n{text}\n"),
            });
        } else {
            let quoted = toml_string(&text);
            args.extend(
                a.instructions
                    .args
                    .iter()
                    .map(|t| t.replace("{text}", &text).replace("{toml}", &quoted)),
            );
        }
    }
    Launch { args, file }
}

/// Comme `build_launch`, avec le routage : un profil en `auto` reçoit le
/// modèle du niveau de l'agent (`standard` si inconnu) d'après la table.
pub fn build_launch_routed(
    cli_id: &str,
    p: &Profile,
    tier: Option<crate::routing::Tier>,
    routing: &crate::routing::Routing,
) -> Launch {
    let mut routed = p.clone();
    routed.model = crate::routing::effective_model(p.model.as_deref(), tier, cli_id, routing);
    let mut launch = build_launch(cli_id, &routed);
    // Le niveau règle aussi l'effort de raisonnement (CLI qui le déclare, profil en `auto`).
    if crate::routing::is_auto(p.model.as_deref())
        && let Some(flag) = crate::adapters::get(cli_id).and_then(|a| a.model.effort_flag.clone())
        && let Some(e) = routing.effort(cli_id, tier.unwrap_or(crate::routing::Tier::Standard))
    {
        launch.args.extend([flag, e]);
    }
    launch
}

/// Pose le fichier de consignes dans le worktree (`GEMINI.md`). Il n'est pas
/// exclu par git (l'exclusion serait partagée avec le dépôt principal) : le
/// diff de la station l'ignore grâce à `MARKER`. Un fichier existant qui n'est pas le nôtre n'est
/// jamais modifié. Retourne vrai si le fichier a été écrit.
pub fn apply_file(worktree: &Path, f: &InstructionsFile) -> Result<bool, String> {
    let path = worktree.join(&f.name);
    if path.exists() {
        let ours = std::fs::read_to_string(&path)
            .map(|t| t.starts_with(MARKER))
            .unwrap_or(false);
        if !ours {
            return Ok(false);
        }
    } else if crate::git::run(worktree, &["ls-files", "--error-unmatch", &f.name]).is_ok() {
        // Suivi par git mais absent du disque : on n'y touche pas.
        return Ok(false);
    }
    std::fs::write(&path, &f.content).map_err(|e| format!("Fichier de consignes : {e}"))?;
    Ok(true)
}

// ---------------------------------------------------------------------------
// Commandes Tauri

#[tauri::command]
pub async fn list_profiles(app: tauri::AppHandle) -> Result<Vec<Profile>, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        list(&conn)
    })
    .await
}

#[tauri::command]
pub async fn save_profile(app: tauri::AppHandle, profile: ProfileInput) -> Result<Profile, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        save(&conn, &profile)
    })
    .await
}

#[tauri::command]
pub async fn delete_profile(app: tauri::AppHandle, id: i64) -> Result<(), String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        delete(&conn, id)
    })
    .await
}

#[tauri::command]
pub async fn reset_builtin_profiles(app: tauri::AppHandle) -> Result<Vec<Profile>, String> {
    crate::blocking(move || {
        let db = app.state::<Db>();
        let conn = db.0.lock().map_err(|e| e.to_string())?;
        let default_cli = crate::settings::load(&conn)?
            .default_cli_id
            .unwrap_or_else(|| "claude".to_string());
        reset_builtin(&conn, &default_cli)?;
        list(&conn)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::projects::init(&c).unwrap();
        crate::agents::init(&c).unwrap();
        init(&c, "codex").unwrap();
        c
    }

    fn input(name: &str) -> ProfileInput {
        ProfileInput {
            id: None,
            name: name.into(),
            role: Role::Custom,
            cli_id: "claude".into(),
            model: Some("  opus ".into()),
            permission_mode: PermissionMode::AutoEdit,
            extra_args: vec!["--verbose".into(), "  ".into()],
            instructions: "Sois bref.".into(),
            skills: vec!["alpha".into()],
        }
    }

    fn profile(cli: &str, mode: PermissionMode) -> Profile {
        Profile {
            id: 1,
            name: "p".into(),
            role: Role::Dev,
            cli_id: cli.into(),
            model: Some(
                match cli {
                    "codex" => "gpt-6-luna",
                    "grok" => "grok-4.7",
                    "agy" => "gemini-4-neon-high",
                    _ => "opus",
                }
                .into(),
            ),
            permission_mode: mode,
            extra_args: vec!["--x".into()],
            instructions: "Consigne.".into(),
            skills: vec!["a".into(), "b".into()],
            builtin: false,
        }
    }

    #[test]
    fn modele_d_une_autre_cli_ecarte() {
        let mut p = profile("codex", PermissionMode::Ask);
        p.model = Some("sonnet".into());
        assert!(!build_launch("codex", &p).args.contains(&"-m".to_string()));
        p.model = Some("gpt-6-luna".into());
        assert_eq!(build_launch("codex", &p).args[..2], ["-m", "gpt-6-luna"]);
        let mut c = profile("claude", PermissionMode::Ask);
        c.model = Some("sonnet".into());
        assert_eq!(build_launch("claude", &c).args[..2], ["--model", "sonnet"]);
        c.model = Some("gpt-6-luna".into());
        assert!(
            !build_launch("claude", &c)
                .args
                .contains(&"--model".to_string())
        );
    }

    #[test]
    fn ligne_propose_lesson_retiree_pour_les_roles_sans_l_outil() {
        let mut p = profile("claude", PermissionMode::Ask);
        p.skills.clear();
        p.instructions = format!("Consigne.\n{LESSON_LINE}");
        assert_eq!(compose_instructions(&p), "Consigne.");
        p.role = Role::Orchestrator;
        assert!(compose_instructions(&p).contains("propose_lesson"));
    }

    #[test]
    fn migration_ajoute_la_consigne_du_chat_une_fois() {
        let c = Connection::open_in_memory().unwrap();
        init(&c, "claude").unwrap();
        let orch = |c: &Connection| {
            list(c)
                .unwrap()
                .into_iter()
                .find(|p| p.role == Role::Orchestrator)
                .unwrap()
        };
        let id = orch(&c).id;
        c.execute(
            "UPDATE profiles SET instructions = 'Ancienne consigne' WHERE id = ?1",
            [id],
        )
        .unwrap();
        // Un profil personnalisé d'orchestrateur sans la ligne n'est pas touché.
        c.execute(
            "INSERT INTO profiles (name, role, cli_id, permission_mode, instructions, builtin)
             VALUES ('Perso', 'orchestrator', 'claude', 'ask', 'Mienne', 0)",
            [],
        )
        .unwrap();
        init(&c, "claude").unwrap();
        init(&c, "claude").unwrap();
        let ins = orch(&c).instructions;
        assert!(ins.starts_with("Ancienne consigne\n"));
        assert_eq!(ins.matches("post_message").count(), 1);
        let perso: String = c
            .query_row(
                "SELECT instructions FROM profiles WHERE name = 'Perso'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(perso, "Mienne");
    }

    #[test]
    fn migration_ligne_submit_review() {
        let c = Connection::open_in_memory().unwrap();
        init(&c, "claude").unwrap();
        // Les profils neufs ont déjà la ligne, une seule fois.
        let reviewer = |c: &Connection| {
            list(c)
                .unwrap()
                .into_iter()
                .find(|p| p.builtin && p.role == Role::Reviewer)
                .unwrap()
        };
        assert_eq!(
            reviewer(&c).instructions.matches("submit_review").count(),
            1
        );
        // Base d'avant M7.1 : ligne et marqueur absents.
        c.execute(
            "UPDATE profiles SET instructions = 'Ancienne consigne' WHERE builtin = 1",
            [],
        )
        .unwrap();
        c.execute("DELETE FROM settings WHERE key = ?1", params![REVIEW_KEY])
            .unwrap();
        init(&c, "claude").unwrap();
        init(&c, "claude").unwrap();
        for p in list(&c).unwrap().iter().filter(|p| p.builtin) {
            let n = p.instructions.matches("submit_review").count();
            if p.role == Role::Reviewer {
                assert_eq!(n, 1);
                assert!(p.instructions.starts_with("Ancienne consigne\n"));
            } else {
                assert_eq!(n, 0, "{}", p.name);
            }
        }
        // Retirée par l'utilisateur : elle ne revient pas.
        c.execute(
            "UPDATE profiles SET instructions = 'Mienne' WHERE builtin = 1",
            [],
        )
        .unwrap();
        init(&c, "claude").unwrap();
        assert_eq!(reviewer(&c).instructions, "Mienne");
    }

    #[test]
    fn migration_ligne_propose_lesson() {
        let c = Connection::open_in_memory().unwrap();
        init(&c, "claude").unwrap();
        // Base d'avant M6.4 : ligne absente, marqueur absent.
        c.execute("UPDATE profiles SET instructions = 'Ancienne consigne'", [])
            .unwrap();
        c.execute("DELETE FROM settings WHERE key = ?1", params![LESSON_KEY])
            .unwrap();
        c.execute(
            "INSERT INTO profiles (name, role, cli_id, permission_mode, instructions, builtin)
             VALUES ('Perso', 'dev', 'claude', 'ask', 'Mienne', 0)",
            [],
        )
        .unwrap();
        init(&c, "claude").unwrap();
        init(&c, "claude").unwrap();
        for p in list(&c).unwrap() {
            if p.builtin {
                assert!(
                    p.instructions.starts_with("Ancienne consigne\n"),
                    "{}",
                    p.name
                );
                assert_eq!(p.instructions.matches("propose_lesson").count(), 1);
            } else {
                assert_eq!(p.instructions, "Mienne");
            }
        }
        // Une ligne retirée ensuite par l'utilisateur ne revient pas.
        c.execute(
            "UPDATE profiles SET instructions = 'Mienne' WHERE builtin = 1",
            [],
        )
        .unwrap();
        init(&c, "claude").unwrap();
        assert!(
            list(&c)
                .unwrap()
                .iter()
                .all(|p| !p.instructions.contains("propose_lesson"))
        );
        // Les profils neufs la contiennent d'emblée.
        let n = Connection::open_in_memory().unwrap();
        init(&n, "claude").unwrap();
        assert!(
            list(&n)
                .unwrap()
                .iter()
                .filter(|p| p.builtin)
                .all(|p| p.instructions.ends_with(LESSON_LINE))
        );
    }

    #[test]
    fn migration_dev_en_auto_une_seule_fois() {
        let c = Connection::open_in_memory().unwrap();
        init(&c, "claude").unwrap();
        let model = |c: &Connection, role: &str| -> Option<String> {
            c.query_row(
                "SELECT model FROM profiles WHERE builtin = 1 AND role = ?1",
                [role],
                |r| r.get(0),
            )
            .unwrap()
        };
        // Installation neuve : dev en auto, orchestrateur en sonnet (Équilibré).
        assert_eq!(model(&c, "dev").as_deref(), Some("auto"));
        assert_eq!(model(&c, "orchestrator").as_deref(), Some("opus"));
        // Base ancienne : modèle d'origine (aucun) sans marqueur de migration.
        c.execute("UPDATE profiles SET model = NULL WHERE role = 'dev'", [])
            .unwrap();
        c.execute("DELETE FROM settings WHERE key = 'migration.devAuto'", [])
            .unwrap();
        init(&c, "claude").unwrap();
        assert_eq!(model(&c, "dev").as_deref(), Some("auto"));
        // Un choix ultérieur de l'utilisateur n'est plus touché.
        c.execute("UPDATE profiles SET model = NULL WHERE role = 'dev'", [])
            .unwrap();
        init(&c, "claude").unwrap();
        assert_eq!(model(&c, "dev"), None);
        // Un modèle personnalisé n'est jamais remplacé par la migration.
        c.execute("UPDATE profiles SET model = 'opus' WHERE role = 'dev'", [])
            .unwrap();
        c.execute("DELETE FROM settings WHERE key = 'migration.devAuto'", [])
            .unwrap();
        init(&c, "claude").unwrap();
        assert_eq!(model(&c, "dev").as_deref(), Some("opus"));
        // L'orchestrateur a reçu la consigne tier=light, une seule fois.
        let ins: String = c
            .query_row(
                "SELECT instructions FROM profiles WHERE role = 'orchestrator'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(ins.matches("tier=light").count(), 1);
    }

    #[test]
    fn ligne_avec_auto_et_niveau() {
        use crate::routing::{Routing, Tier};
        let routing = Routing::default();
        let mut p = profile("claude", PermissionMode::AutoEdit);
        p.model = Some("auto".into());
        // Sans routage, `auto` ne devient jamais un `--model auto`.
        assert!(
            !build_launch("claude", &p)
                .args
                .contains(&"--model".to_string())
        );
        for (tier, want) in [
            (Some(Tier::Light), "haiku"),
            (None, "sonnet"),
            (Some(Tier::Heavy), "opus"),
        ] {
            let l = build_launch_routed("claude", &p, tier, &routing);
            assert_eq!(l.args[..2], ["--model", want], "{tier:?}");
        }
        // CLI sans défaut : modèle par défaut de la CLI.
        let x = build_launch_routed("codex", &p, Some(crate::routing::Tier::Light), &routing);
        assert!(!x.args.contains(&"-m".to_string()));
        // Table remplie par l'utilisateur.
        let mut custom = Routing::default();
        custom
            .0
            .get_mut("codex")
            .unwrap()
            .insert("light".into(), "gpt-6-luna".into());
        let x = build_launch_routed("codex", &p, Some(Tier::Light), &custom);
        assert_eq!(x.args[..2], ["-m", "gpt-6-luna"]);
        // Modèle explicite : jamais remplacé.
        p.model = Some("opus".into());
        let l = build_launch_routed("claude", &p, Some(crate::routing::Tier::Light), &routing);
        assert_eq!(l.args[..2], ["--model", "opus"]);
    }

    #[test]
    fn migration_modeles_equilibres_sans_ecraser_un_choix() {
        let c = Connection::open_in_memory().unwrap();
        init(&c, "claude").unwrap();
        let model = |c: &Connection, role: &str| -> Option<String> {
            c.query_row(
                "SELECT model FROM profiles WHERE builtin = 1 AND role = ?1",
                [role],
                |r| r.get(0),
            )
            .unwrap()
        };
        // Graine neuve sur claude : modèles équilibrés d'emblée.
        assert_eq!(model(&c, "orchestrator").as_deref(), Some("opus"));
        assert_eq!(model(&c, "reviewer").as_deref(), Some("sonnet"));
        assert_eq!(model(&c, "tester").as_deref(), Some("haiku"));
        assert_eq!(model(&c, "dev").as_deref(), Some("auto"));
        // Base ancienne : ancien défaut (vide) et choix utilisateur (opus).
        c.execute("DELETE FROM settings WHERE key = ?1", [BALANCED_KEY])
            .unwrap();
        c.execute(
            "UPDATE profiles SET model = NULL WHERE role IN ('orchestrator','tester')",
            [],
        )
        .unwrap();
        c.execute(
            "UPDATE profiles SET model = 'opus' WHERE role = 'reviewer'",
            [],
        )
        .unwrap();
        init(&c, "claude").unwrap();
        assert_eq!(model(&c, "orchestrator").as_deref(), Some("opus"));
        assert_eq!(model(&c, "tester").as_deref(), Some("haiku"));
        assert_eq!(model(&c, "reviewer").as_deref(), Some("opus"));
        // Idempotente : un modèle vidé ensuite n'est plus réécrit.
        c.execute("UPDATE profiles SET model = NULL WHERE role = 'tester'", [])
            .unwrap();
        init(&c, "claude").unwrap();
        assert_eq!(model(&c, "tester"), None);
    }

    #[test]
    fn migration_modeles_equilibres_ignore_les_autres_cli() {
        let c = Connection::open_in_memory().unwrap();
        init(&c, "codex").unwrap();
        let n: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM profiles WHERE role NOT IN ('dev', 'researcher') AND model IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0);
    }

    fn orchestrateur(c: &Connection) -> Profile {
        list(c)
            .unwrap()
            .into_iter()
            .find(|p| p.role == Role::Orchestrator)
            .unwrap()
    }

    #[test]
    fn consignes_orchestrateur_plan_et_parallele() {
        let t = builtin_instructions(Role::Orchestrator).unwrap();
        assert!(t.contains("plan") && t.contains("parallèle"));
        assert!(t.contains("chercheur") && t.contains("relecteur"));
        assert!(t.contains("tier=light") && t.contains("post_message"));
        assert!(!t.contains("une à la fois"));
    }

    #[test]
    fn migration_orchestrateur_vers_opus_seulement_si_non_modifie() {
        let rewind = |c: &Connection| {
            c.execute("DELETE FROM settings WHERE key = ?1", [ORCH_PLAN_KEY])
                .unwrap();
        };
        // Non modifié : anciennes consignes et sonnet -> nouvelles consignes et opus.
        let c = Connection::open_in_memory().unwrap();
        init(&c, "claude").unwrap();
        rewind(&c);
        c.execute(
            "UPDATE profiles SET model = 'sonnet', instructions = ?1 WHERE role = 'orchestrator'",
            [OLD_ORCHESTRATOR_INSTRUCTIONS],
        )
        .unwrap();
        init(&c, "claude").unwrap();
        let o = orchestrateur(&c);
        assert_eq!(o.model.as_deref(), Some("opus"));
        assert_eq!(
            o.instructions,
            builtin_instructions(Role::Orchestrator).unwrap()
        );
        // Consignes modifiées : rien ne change.
        rewind(&c);
        c.execute(
            "UPDATE profiles SET model = 'sonnet', instructions = 'à moi' WHERE role = 'orchestrator'",
            [],
        )
        .unwrap();
        init(&c, "claude").unwrap();
        let o = orchestrateur(&c);
        assert_eq!(o.model.as_deref(), Some("sonnet"));
        assert!(o.instructions.starts_with("à moi") && !o.instructions.contains("parallèle"));
        // Modèle choisi par l'utilisateur : conservé, consignes mises à jour.
        rewind(&c);
        c.execute(
            "UPDATE profiles SET model = 'haiku', instructions = ?1 WHERE role = 'orchestrator'",
            [OLD_ORCHESTRATOR_INSTRUCTIONS],
        )
        .unwrap();
        init(&c, "claude").unwrap();
        let o = orchestrateur(&c);
        assert_eq!(o.model.as_deref(), Some("haiku"));
        assert!(o.instructions.contains("parallèle"));
        // Idempotente : les autres migrations ne réécrivent pas les nouvelles consignes.
        init(&c, "claude").unwrap();
        assert_eq!(
            orchestrateur(&c).instructions,
            builtin_instructions(Role::Orchestrator).unwrap()
        );
    }

    #[test]
    fn consignes_orchestrateur_submit_plan_et_boutons() {
        let t = builtin_instructions(Role::Orchestrator).unwrap();
        assert!(t.contains("submit_plan") && t.contains("taskId"));
        assert!(t.contains("ask_user") && t.contains("git.push"));
        assert!(t.contains("open"));
        assert!(!t.contains("écris d'abord le plan"));
    }

    #[test]
    fn migration_submit_plan_seulement_si_non_modifie() {
        let c = Connection::open_in_memory().unwrap();
        init(&c, "claude").unwrap();
        let rewind = |c: &Connection, text: &str| {
            c.execute("DELETE FROM settings WHERE key = ?1", [ORCH_SUBMIT_KEY])
                .unwrap();
            c.execute(
                "UPDATE profiles SET instructions = ?1 WHERE role = 'orchestrator'",
                [text],
            )
            .unwrap();
        };
        rewind(&c, ORCHESTRATOR_INSTRUCTIONS_V2);
        init(&c, "claude").unwrap();
        assert_eq!(
            orchestrateur(&c).instructions,
            builtin_instructions(Role::Orchestrator).unwrap()
        );
        rewind(&c, "à moi");
        init(&c, "claude").unwrap();
        assert!(orchestrateur(&c).instructions.starts_with("à moi"));
    }

    #[test]
    fn orchestrateur_sans_sous_agents_internes() {
        let c = Connection::open_in_memory().unwrap();
        init(&c, "claude").unwrap();
        let o = orchestrateur(&c);
        assert!(o.instructions.contains(NO_SUBAGENTS_LINE));
        let deny = |l: &Launch| -> Vec<String> {
            l.args
                .iter()
                .filter(|a| a.starts_with("--disallowedTools="))
                .cloned()
                .collect()
        };
        // Orchestrateur : sous-agents refusés, en une seule valeur jointe (variadique).
        assert_eq!(
            deny(&build_launch("claude", &o)),
            vec!["--disallowedTools=Task,Agent".to_string()]
        );
        // Les autres rôles et les autres CLI ne reçoivent rien.
        let mut dev = o.clone();
        dev.role = Role::Dev;
        assert!(deny(&build_launch("claude", &dev)).is_empty());
        assert!(deny(&build_launch("codex", &o)).is_empty());
        // Migration : consignes d'avant → ligne ajoutée ; profil modifié → intact.
        let rewind = |c: &Connection, text: &str| {
            c.execute(
                "DELETE FROM settings WHERE key = ?1",
                [ORCH_NO_SUBAGENTS_KEY],
            )
            .unwrap();
            c.execute(
                "UPDATE profiles SET instructions = ?1 WHERE role = 'orchestrator'",
                [text],
            )
            .unwrap();
        };
        let full = builtin_instructions(Role::Orchestrator).unwrap();
        rewind(&c, &without_no_subagents(&full));
        init(&c, "claude").unwrap();
        assert_eq!(orchestrateur(&c).instructions, full);
        rewind(&c, "à moi");
        init(&c, "claude").unwrap();
        assert!(orchestrateur(&c).instructions.starts_with("à moi"));
    }

    #[test]
    fn migration_verdict_du_testeur_seulement_si_non_modifie() {
        let c = Connection::open_in_memory().unwrap();
        init(&c, "claude").unwrap();
        let full = builtin_instructions(Role::Tester).unwrap();
        assert!(full.contains(VERDICT_LINE) && full.ends_with(LESSON_LINE));
        let tester = |c: &Connection| -> String {
            c.query_row(
                "SELECT instructions FROM profiles WHERE role = 'tester'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        let rewind = |c: &Connection, text: &str| {
            c.execute("DELETE FROM settings WHERE key = ?1", [TESTER_VERDICT_KEY])
                .unwrap();
            c.execute(
                "UPDATE profiles SET instructions = ?1 WHERE role = 'tester'",
                [text],
            )
            .unwrap();
        };
        rewind(&c, &without_verdict(full));
        assert!(!tester(&c).contains("submit_verdict"));
        init(&c, "claude").unwrap();
        assert_eq!(tester(&c), full);
        rewind(&c, "à moi");
        init(&c, "claude").unwrap();
        assert_eq!(tester(&c), "à moi");
    }

    #[test]
    fn migration_ligne_image_jointe_seulement_si_non_modifie() {
        let c = Connection::open_in_memory().unwrap();
        init(&c, "claude").unwrap();
        let full = builtin_instructions(Role::Orchestrator).unwrap();
        assert!(full.contains(IMAGE_LINE_FULL));
        let rewind = |c: &Connection, text: &str| {
            c.execute(
                "DELETE FROM settings WHERE key IN (?1, ?2)",
                [ORCH_IMAGES_KEY, ORCH_NO_SUBAGENTS_KEY],
            )
            .unwrap();
            c.execute(
                "UPDATE profiles SET instructions = ?1 WHERE role = 'orchestrator'",
                [text],
            )
            .unwrap();
        };
        rewind(
            &c,
            &without_no_subagents(&full).replace(IMAGE_LINE_FULL, ""),
        );
        init(&c, "claude").unwrap();
        assert_eq!(orchestrateur(&c).instructions, full);
        rewind(&c, "à moi");
        init(&c, "claude").unwrap();
        assert!(orchestrateur(&c).instructions.starts_with("à moi"));
    }

    #[test]
    fn migration_recettes_seulement_si_non_modifie() {
        let c = Connection::open_in_memory().unwrap();
        init(&c, "claude").unwrap();
        let full = builtin_instructions(Role::Orchestrator).unwrap();
        assert!(full.contains("submit_recipe") && full.contains("list_recipes"));
        let rewind = |c: &Connection, text: &str| {
            c.execute(
                "DELETE FROM settings WHERE key IN (?1, ?2)",
                [ORCH_RECIPES_KEY, ORCH_NO_SUBAGENTS_KEY],
            )
            .unwrap();
            c.execute(
                "UPDATE profiles SET instructions = ?1 WHERE role = 'orchestrator'",
                [text],
            )
            .unwrap();
        };
        rewind(&c, &without_no_subagents(&full).replace(RECIPE_LINES, ""));
        init(&c, "claude").unwrap();
        assert_eq!(orchestrateur(&c).instructions, full);
        rewind(&c, "à moi");
        init(&c, "claude").unwrap();
        assert!(orchestrateur(&c).instructions.starts_with("à moi"));
    }

    #[test]
    fn migration_boucle_de_relecture_seulement_si_non_modifie() {
        let c = Connection::open_in_memory().unwrap();
        init(&c, "claude").unwrap();
        let full = builtin_instructions(Role::Orchestrator).unwrap();
        assert!(full.contains("send_review") && full.contains("final=true"));
        let rewind = |c: &Connection, text: &str| {
            c.execute(
                "DELETE FROM settings WHERE key IN (?1, ?2)",
                [ORCH_LOOP_KEY, ORCH_NO_SUBAGENTS_KEY],
            )
            .unwrap();
            c.execute(
                "UPDATE profiles SET instructions = ?1 WHERE role = 'orchestrator'",
                [text],
            )
            .unwrap();
        };
        rewind(
            &c,
            &without_no_subagents(&full).replace(ORCH_LOOP_LINES, ""),
        );
        init(&c, "claude").unwrap();
        assert_eq!(orchestrateur(&c).instructions, full);
        rewind(&c, "à moi");
        init(&c, "claude").unwrap();
        assert!(orchestrateur(&c).instructions.starts_with("à moi"));
    }

    #[test]
    fn migration_ajoute_le_chercheur_sans_toucher_les_autres() {
        let c = Connection::open_in_memory().unwrap();
        init(&c, "claude").unwrap();
        c.execute("DELETE FROM profiles WHERE role = 'researcher'", [])
            .unwrap();
        c.execute("DELETE FROM settings WHERE key = ?1", [RESEARCHER_KEY])
            .unwrap();
        c.execute(
            "UPDATE profiles SET name = 'Mon dev' WHERE role = 'dev'",
            [],
        )
        .unwrap();
        init(&c, "codex").unwrap();
        let v = list(&c).unwrap();
        assert_eq!(v.len(), 5);
        let r = v.iter().find(|p| p.role == Role::Researcher).unwrap();
        assert!(r.builtin);
        assert_eq!(
            (r.name.as_str(), r.cli_id.as_str()),
            ("Chercheur", "claude")
        );
        assert_eq!(r.permission_mode, PermissionMode::Ask);
        assert_eq!(r.model.as_deref(), Some("auto"));
        assert!(r.instructions.contains("20 lignes"));
        assert!(v.iter().any(|p| p.name == "Mon dev"));
        // Une seule fois.
        init(&c, "claude").unwrap();
        assert_eq!(list(&c).unwrap().len(), 5);
    }

    #[test]
    fn seed_cinq_profils_sur_la_cli_par_defaut() {
        let c = conn();
        let v = list(&c).unwrap();
        assert_eq!(v.len(), 5);
        assert!(v.iter().all(|p| p.builtin && p.cli_id == "codex"));
        let roles: Vec<Role> = v.iter().map(|p| p.role).collect();
        assert_eq!(
            roles,
            vec![
                Role::Orchestrator,
                Role::Dev,
                Role::Reviewer,
                Role::Tester,
                Role::Researcher
            ]
        );
        let reviewer = v.iter().find(|p| p.role == Role::Reviewer).unwrap();
        assert_eq!(reviewer.permission_mode, PermissionMode::Ask);
        assert!(reviewer.instructions.contains("ne modifies jamais"));
        // Un second init ne recrée rien.
        init(&c, "claude").unwrap();
        assert_eq!(list(&c).unwrap().len(), 5);
    }

    #[test]
    fn crud_et_protection_des_integres() {
        let c = conn();
        let p = save(&c, &input("  Mon profil ")).unwrap();
        assert_eq!(p.name, "Mon profil");
        assert_eq!(p.model.as_deref(), Some("opus"));
        assert_eq!(p.extra_args, vec!["--verbose".to_string()]);
        assert!(!p.builtin);
        let mut upd = input("Renommé");
        upd.id = Some(p.id);
        upd.model = None;
        upd.skills = vec![];
        let q = save(&c, &upd).unwrap();
        assert_eq!((q.name.as_str(), q.model.clone()), ("Renommé", None));
        assert!(q.skills.is_empty());
        assert_eq!(list(&c).unwrap().len(), 6);
        // Un agent lié perd son profil à la suppression.
        c.execute(
            "INSERT INTO projects (name, path, added_at) VALUES ('x', 'y', 0)",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO agents (project_id, name, cli_id, branch, base_branch, worktree_path, created_at, profile_id)
             VALUES (1, 'a', NULL, 'b', 'main', 'w', 0, ?1)",
            params![p.id],
        )
        .unwrap();
        delete(&c, p.id).unwrap();
        let pid: Option<i64> = c
            .query_row("SELECT profile_id FROM agents", [], |r| r.get(0))
            .unwrap();
        assert_eq!(pid, None);
        let builtin = list(&c).unwrap()[0].id;
        assert!(delete(&c, builtin).is_err());
        assert!(save(&c, &input("  ")).is_err());
        // Le rôle d'un intégré est figé.
        let mut b = input("Chef");
        b.id = Some(builtin);
        b.role = Role::Tester;
        let saved = save(&c, &b).unwrap();
        assert_eq!(saved.role, Role::Orchestrator);
        assert!(saved.builtin);
    }

    #[test]
    fn reset_remet_les_integres_et_garde_les_perso() {
        let c = conn();
        let custom = save(&c, &input("Perso")).unwrap();
        let dev = list(&c)
            .unwrap()
            .into_iter()
            .find(|p| p.role == Role::Dev)
            .unwrap()
            .id;
        let mut b = input("Modifié");
        b.id = Some(dev);
        save(&c, &b).unwrap();
        c.execute("DELETE FROM profiles WHERE role = 'tester'", [])
            .unwrap();
        reset_builtin(&c, "claude").unwrap();
        let v = list(&c).unwrap();
        assert_eq!(v.len(), 6);
        let d = v.iter().find(|p| p.id == dev).unwrap();
        assert_eq!((d.name.as_str(), d.cli_id.as_str()), ("Dev", "claude"));
        assert!(d.skills.is_empty());
        assert_eq!(d.model.as_deref(), Some("auto"));
        assert!(v.iter().any(|p| p.id == custom.id && p.name == "Perso"));
        assert!(v.iter().any(|p| p.role == Role::Tester && p.builtin));
    }

    #[test]
    fn consignes_citent_les_skills() {
        let p = profile("claude", PermissionMode::Ask);
        assert_eq!(
            compose_instructions(&p),
            "Consigne.\n\nSkills à privilégier : a, b."
        );
        let mut q = p;
        q.instructions = String::new();
        q.skills = vec![];
        assert_eq!(compose_instructions(&q), "");
    }

    #[test]
    fn ligne_claude() {
        let l = build_launch("claude", &profile("claude", PermissionMode::AutoEdit));
        assert_eq!(
            l.args,
            [
                "--model",
                "opus",
                "--permission-mode",
                "acceptEdits",
                "--x",
                "--append-system-prompt",
                "Consigne.\n\nSkills à privilégier : a, b."
            ]
        );
        assert!(l.file.is_none());
        let ask = build_launch("claude", &profile("claude", PermissionMode::Ask));
        assert_eq!(ask.args[3], "manual");
        let full = build_launch("claude", &profile("claude", PermissionMode::FullAuto));
        assert_eq!(full.args[3], "bypassPermissions");
    }

    #[test]
    fn ligne_codex_consignes_en_ligne() {
        let l = build_launch("codex", &profile("codex", PermissionMode::Ask));
        assert_eq!(
            l.args[..7],
            [
                "-m",
                "gpt-6-luna",
                "-s",
                "read-only",
                "-a",
                "on-request",
                "--x"
            ]
        );
        assert_eq!(l.args[7], "-c");
        assert_eq!(
            l.args[8],
            "developer_instructions=\"Consigne.\\n\\nSkills à privilégier : a, b.\""
        );
        assert!(l.file.is_none());
        let full = build_launch("codex", &profile("codex", PermissionMode::FullAuto));
        assert_eq!(full.args[3..6], ["workspace-write", "-a", "never"]);
        let auto = build_launch("codex", &profile("codex", PermissionMode::AutoEdit));
        assert_eq!(auto.args[3..6], ["workspace-write", "-a", "on-request"]);
    }

    #[test]
    fn ligne_grok() {
        let g = build_launch("grok", &profile("grok", PermissionMode::FullAuto));
        assert_eq!(
            g.args,
            [
                "-m",
                "grok-4.7",
                "--permission-mode",
                "bypassPermissions",
                "--x",
                "--rules",
                "Consigne.\n\nSkills à privilégier : a, b."
            ]
        );
        assert!(g.file.is_none());
        let mut p = profile("agy", PermissionMode::AutoEdit);
        p.model = None;
        assert_eq!(build_launch("inconnue", &p).args, ["--x".to_string()]);
    }

    #[test]
    fn ligne_agy_modes_modele_consignes_et_effort() {
        let mut p = profile("agy", PermissionMode::AutoEdit);
        let l = build_launch("agy", &p);
        assert_eq!(
            l.args[..4],
            ["--model", "gemini-4-neon-high", "--mode", "accept-edits"]
        );
        assert_eq!(l.file.as_ref().unwrap().name, "GEMINI.md");
        assert!(l.file.unwrap().content.starts_with(MARKER));
        let mode = |m| build_launch("agy", &profile("agy", m)).args[3].clone();
        assert_eq!(mode(PermissionMode::Ask), "plan");
        assert_eq!(mode(PermissionMode::FullAuto), "auto");
        // Jamais le drapeau qui coupe toutes les protections.
        for m in [
            PermissionMode::Ask,
            PermissionMode::AutoEdit,
            PermissionMode::FullAuto,
        ] {
            let a = build_launch("agy", &profile("agy", m)).args;
            assert!(!a.iter().any(|x| x == "--dangerously-skip-permissions"));
        }
        // Routage : `auto` met le niveau en effort, un modèle fixe ne le touche pas.
        p.model = Some("auto".into());
        let routing = crate::routing::Routing::default();
        let light = build_launch_routed("agy", &p, Some(crate::routing::Tier::Light), &routing);
        assert_eq!(
            light.args[..4],
            ["--mode", "accept-edits", "--x", "--effort"]
        );
        assert_eq!(light.args[4], "low");
        let heavy = build_launch_routed("agy", &p, Some(crate::routing::Tier::Heavy), &routing);
        assert_eq!(heavy.args.last().unwrap(), "high");
        let std = build_launch_routed("agy", &p, None, &routing);
        assert!(!std.args.iter().any(|x| x == "--effort"));
        p.model = Some("gemini-4-neon-high".into());
        let fixed = build_launch_routed("agy", &p, Some(crate::routing::Tier::Light), &routing);
        assert!(!fixed.args.iter().any(|x| x == "--effort"));
        assert_eq!(fixed.args[1], "gemini-4-neon-high");
    }

    #[test]
    fn fichier_de_consignes_ignore_du_diff_et_jamais_ecrase() {
        let repo = crate::git::test_util::temp_repo("profiles");
        let f = InstructionsFile {
            name: "GEMINI.md".into(),
            content: format!("{MARKER}\nv1\n"),
        };
        assert!(apply_file(&repo, &f).unwrap());
        // Non exclu par git, mais absent du diff de la station.
        let status = crate::git::run(&repo, &["status", "--porcelain"]).unwrap();
        assert!(status.contains("GEMINI.md"), "{status}");
        let ex = std::fs::read_to_string(repo.join(".git/info/exclude")).unwrap();
        assert!(!ex.contains("GEMINI.md"));
        assert_eq!(
            crate::git::diff_stats(&repo, "HEAD").unwrap().files_changed,
            0
        );
        assert!(crate::git::diff_files(&repo, "HEAD").unwrap().is_empty());
        let f2 = InstructionsFile {
            content: format!("{MARKER}\nv2\n"),
            ..f.clone()
        };
        assert!(apply_file(&repo, &f2).unwrap());
        assert!(
            std::fs::read_to_string(repo.join("GEMINI.md"))
                .unwrap()
                .contains("v2")
        );
        // Un fichier de l'utilisateur n'est jamais modifié, et reste dans le diff.
        std::fs::write(repo.join("GEMINI.md"), "mien").unwrap();
        assert!(!apply_file(&repo, &f).unwrap());
        assert_eq!(
            std::fs::read_to_string(repo.join("GEMINI.md")).unwrap(),
            "mien"
        );
        assert_eq!(
            crate::git::diff_stats(&repo, "HEAD").unwrap().files_changed,
            1
        );
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn autonomie_borne_le_mode_du_profil() {
        use PermissionMode::*;
        assert_eq!(Autonomy::Cautious.effective(FullAuto, true), Ask);
        assert_eq!(Autonomy::Cautious.effective(AutoEdit, true), Ask);
        assert_eq!(Autonomy::Balanced.effective(FullAuto, true), AutoEdit);
        assert_eq!(Autonomy::Balanced.effective(Ask, true), Ask);
        assert_eq!(Autonomy::Autonomous.effective(Ask, true), FullAuto);
        // Sans isolation, jamais full-auto.
        assert_eq!(Autonomy::Autonomous.effective(FullAuto, false), AutoEdit);
        assert_eq!(Autonomy::default(), Autonomy::Balanced);
    }

    #[test]
    fn autonomie_mapping_par_cli() {
        let args = |cli: &str, a: Autonomy| {
            let mut p = profile(cli, PermissionMode::AutoEdit);
            p.permission_mode = a.effective(p.permission_mode, true);
            build_launch(cli, &p).args.join(" ")
        };
        assert!(args("claude", Autonomy::Cautious).contains("--permission-mode manual"));
        assert!(args("claude", Autonomy::Balanced).contains("acceptEdits"));
        assert!(args("claude", Autonomy::Autonomous).contains("bypassPermissions"));
        assert!(args("codex", Autonomy::Cautious).contains("-s read-only -a on-request"));
        assert!(args("codex", Autonomy::Autonomous).contains("-s workspace-write -a never"));
        assert!(args("grok", Autonomy::Cautious).contains("--permission-mode default"));
        assert!(args("grok", Autonomy::Autonomous).contains("bypassPermissions"));
        assert!(args("agy", Autonomy::Cautious).contains("--mode plan"));
        assert!(args("agy", Autonomy::Autonomous).contains("--mode auto"));
        for a in [Autonomy::Cautious, Autonomy::Balanced, Autonomy::Autonomous] {
            assert!(!args("agy", a).contains("dangerously-skip-permissions"));
        }
    }
}
