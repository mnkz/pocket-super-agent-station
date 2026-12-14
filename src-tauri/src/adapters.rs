//! Adaptateurs de CLI déclaratifs (M11.1) : tout ce qui se déclare d'une CLI
//! d'agent (commande, détection, modèle, permissions, consignes, reprise, banc,
//! MCP) vit dans un fichier TOML. Les quatre CLI intégrées sont des TOML
//! embarqués (`src-tauri/adapters/`) ; l'utilisateur en ajoute dans
//! `<app_data>/adapters/*.toml` sans recompiler. Seuls les parseurs de journaux
//! d'usage restent en Rust (champ `usage`).
//!
//! Sécurité : aucun drapeau de contournement des permissions hors de
//! `permissions.full_auto` (voir `is_bypass`) ; un adaptateur utilisateur ne
//! remplace jamais un identifiant intégré.

use crate::profiles::PermissionMode;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, RwLock};

// ---------------------------------------------------------------------------
// Format

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Usage {
    Claude,
    Codex,
    Grok,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PromptPos {
    /// Positionnel, avant les autres arguments.
    First,
    /// Positionnel, après les autres arguments.
    Last,
    /// Derrière un drapeau (`prompt.flag`).
    Flag,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResumePos {
    /// Sous-commande : avant les arguments du profil.
    Before,
    /// Drapeau : après les arguments du profil.
    After,
}

/// Format de sortie du mode non interactif, parmi ceux que le banc sait lire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Output {
    Claude,
    Codex,
    #[default]
    Generic,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Auth {
    /// Fichiers relatifs au dossier home (existence seulement).
    pub files: Vec<String>,
    /// Variables d'environnement (non vides).
    pub env: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Model {
    pub flag: Option<String>,
    /// Drapeau d'effort de raisonnement réglé par niveau (ligne `<id>:effort`).
    pub effort_flag: Option<String>,
    pub light: String,
    pub standard: String,
    pub heavy: String,
    pub suggestions: Vec<String>,
    /// Catalogue du menu déroulant des profils (`[[model.options]]`) ; absent :
    /// les `suggestions` en tiennent lieu.
    pub options: Vec<ModelOption>,
}

/// Un modèle du menu déroulant : identifiant passé à la CLI, libellé affiché,
/// et vrai s'il est recommandé.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default, rename_all = "camelCase")]
pub struct ModelOption {
    pub id: String,
    pub label: String,
    pub recommended: bool,
}

/// Catalogue de modèles d'une CLI, dans l'ordre d'affichage.
pub fn model_options(a: &Adapter) -> Vec<ModelOption> {
    if !a.model.options.is_empty() {
        return a
            .model
            .options
            .iter()
            .map(|o| ModelOption {
                label: if o.label.is_empty() {
                    o.id.clone()
                } else {
                    o.label.clone()
                },
                ..o.clone()
            })
            .collect();
    }
    a.model
        .suggestions
        .iter()
        .map(|s| ModelOption {
            id: s.clone(),
            label: s.clone(),
            recommended: false,
        })
        .collect()
}

/// Catalogue de chaque CLI connue (menus déroulants). La CLI n'expose pas de
/// liste purement locale : le catalogue est statique.
#[tauri::command]
pub fn model_catalog() -> std::collections::BTreeMap<String, Vec<ModelOption>> {
    all()
        .into_iter()
        .map(|a| (a.id.clone(), model_options(a)))
        .collect()
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Permissions {
    pub ask: Vec<String>,
    pub auto_edit: Vec<String>,
    pub full_auto: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Instructions {
    /// Arguments avec `{text}` (texte brut) ou `{toml}` (chaîne TOML).
    pub args: Vec<String>,
    /// Ou un fichier de consignes posé dans le worktree (`GEMINI.md`).
    pub file: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prompt {
    pub position: PromptPos,
    pub flag: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resume {
    pub args: Vec<String>,
    pub position: ResumePos,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Headless {
    /// Arguments complets du mode non interactif, avec `{prompt}`.
    pub args: Vec<String>,
    #[serde(default)]
    pub output: Output,
    pub max_turns_flag: Option<String>,
    /// Fichier propre à la CLI qui importe `AGENTS.md` (`CLAUDE.md`).
    pub project_file: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpFile {
    pub name: String,
    pub content: String,
}

/// Injection MCP : gabarit d'arguments (`{url}`, `{token}`, `{file}`), variables
/// d'environnement et fichier de config éventuel. Vide = aucune injection.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Mcp {
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub file: Option<McpFile>,
}

/// Drapeaux de restriction des règles par projet. Vide = la CLI n'a pas de
/// drapeau : la règle n'est alors pas appliquée (et l'interface le dit).
/// - `deny_flag` : préfixe d'un drapeau unique à valeur jointe, suivi des outils
///   refusés séparés par des virgules (`--disallowedTools=WebFetch,WebSearch`) ;
/// - `web_tools` : outils web retirés quand les outils web de l'agent sont coupés ;
/// - `mcp_tool` : motif d'outil d'un serveur MCP (`mcp__{server}`) ;
/// - `web_off_args` : drapeaux fixes qui coupent le web quand la CLI en a un.
/// - `orchestrator_deny` : outils internes refusés au profil Orchestrateur
///   (sous-agents de la CLI), via `deny_flag`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Restrict {
    pub orchestrator_deny: Vec<String>,
    pub deny_flag: Option<String>,
    pub web_tools: Vec<String>,
    pub mcp_tool: Option<String>,
    pub web_off_args: Vec<String>,
}

/// Fichier posé avec le lancement (invite système courte du levier L4).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeanFile {
    pub name: String,
    pub content: String,
}

/// Leviers de contexte allégé, déclarés par la CLI (vide = non gérés) :
/// L1 `args` (MCP, skills et outils réduits), L2 `bare_args`, L5 `cache_args`,
/// L4 `prompt_args` + `prompt_file` (invite système courte). `project_file_args`
/// (`{file}`) repasse le CLAUDE.md du projet quand `--bare` ne le charge plus.
/// `bare_requires_env` : variable que le mode bare exige (il ignore OAuth).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Lean {
    /// Niveau `lean` : MCP de la station et outils de code, skills gardées.
    pub args: Vec<String>,
    /// Niveau `minimal` (et base de `bare`) : comme `args`, skills coupées en plus.
    pub minimal_args: Vec<String>,
    pub bare_args: Vec<String>,
    pub cache_args: Vec<String>,
    /// Consigne statique ajoutée avec `cache_args` (le dossier de travail n'est plus
    /// dans l'invite) ; identique pour tous les dossiers, sans chemin. Vide = aucune.
    pub cache_note: String,
    /// Gabarit d'ajout à l'invite système de `cache_note` (`{text}`).
    pub cache_note_args: Vec<String>,
    pub prompt_args: Vec<String>,
    pub prompt_file: Option<LeanFile>,
    pub project_file_args: Vec<String>,
    pub bare_requires_env: Option<String>,
}

/// Effort de raisonnement par niveau (`light`, `standard`, `heavy`) ; une
/// valeur vide = pas de drapeau pour ce niveau.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Effort {
    pub flag: Option<String>,
    pub light: String,
    pub standard: String,
    pub heavy: String,
}

impl Effort {
    /// Arguments d'effort d'un niveau (vide si la CLI n'en déclare pas).
    pub fn args(&self, tier: &str) -> Vec<String> {
        let v = match tier {
            "light" => &self.light,
            "heavy" => &self.heavy,
            _ => &self.standard,
        };
        match &self.flag {
            Some(f) if !v.trim().is_empty() => vec![f.clone(), v.trim().to_string()],
            _ => Vec::new(),
        }
    }
}

/// Écran « faire confiance à ce dossier » : motifs reconnus dans la sortie
/// (comparés sans ANSI, sans espaces ni casse) et touches qui l'acceptent.
/// Aucun fichier de la CLI n'est écrit : on passe par son écran.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trust {
    pub detect: Vec<String>,
    pub accept: Vec<String>,
    /// Pause entre deux touches.
    #[serde(default = "default_key_delay")]
    pub key_delay_ms: u64,
    /// Silence qui suit l'acceptation (ou le démarrage sans écran) avant de
    /// considérer la CLI prête et d'envoyer le brief retenu.
    #[serde(default = "default_settle")]
    pub settle_ms: u64,
    /// Durée maximale de surveillance du démarrage.
    #[serde(default = "default_window")]
    pub window_ms: u64,
}

fn default_submit_delay() -> u64 {
    crate::terminal::SUBMIT_DELAY_MS
}

/// Écran de demande de permission de la CLI (« Do you want to proceed? ») :
/// motifs lus dans la fin de la sortie, quand la session est silencieuse.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PermissionScreen {
    pub detect: Vec<String>,
    /// Nombre de caractères de fin de sortie examinés.
    #[serde(default = "default_tail_chars")]
    pub tail_chars: usize,
    /// Silence minimal avant de conclure que l'écran attend une réponse.
    #[serde(default = "default_quiet_ms")]
    pub quiet_ms: i64,
}

fn default_tail_chars() -> usize {
    1500
}

fn default_quiet_ms() -> i64 {
    1500
}

fn default_key_delay() -> u64 {
    200
}

fn default_settle() -> u64 {
    1500
}

fn default_window() -> u64 {
    15000
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Adapter {
    pub id: String,
    pub name: String,
    pub command: String,
    #[serde(default = "default_version_args")]
    pub version_args: Vec<String>,
    #[serde(default = "default_usage")]
    pub usage: Usage,
    /// Prix moyen grossier en $ par million de tokens (estimation du banc).
    #[serde(default)]
    pub blended_price: f64,
    /// Pause entre le texte d'une saisie et son Entrée (écriture séparée).
    #[serde(default = "default_submit_delay")]
    pub submit_delay_ms: u64,
    /// Commande qui quitte la CLI proprement (`/exit`), écrite à la fin d'une
    /// tâche signalée par `task_done` ; sans elle, la session est arrêtée.
    #[serde(default)]
    pub exit_command: Option<String>,
    /// Modèles acceptés par la CLI : préfixes (`claude`, `gpt-`…). Vide = tout
    /// nom est transmis tel quel ; sinon un modèle d'une autre CLI est écarté.
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub auth: Auth,
    #[serde(default)]
    pub model: Model,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub instructions: Instructions,
    pub prompt: Option<Prompt>,
    pub resume: Option<Resume>,
    pub headless: Option<Headless>,
    #[serde(default)]
    pub mcp: Mcp,
    #[serde(default)]
    pub lean: Lean,
    #[serde(default)]
    pub effort: Effort,
    /// Restrictions d'outils appliquées par les règles du projet (Coffre).
    #[serde(default)]
    pub restrict: Restrict,
    /// Écran de confiance de la CLI au premier lancement dans un dossier.
    pub trust: Option<Trust>,
    /// Écran de demande de permission d'un outil (alerte « attend une permission »).
    pub permission_screen: Option<PermissionScreen>,
}

fn default_version_args() -> Vec<String> {
    vec!["--version".into()]
}

fn default_usage() -> Usage {
    Usage::None
}

impl Permissions {
    pub fn for_mode(&self, mode: PermissionMode) -> &[String] {
        match mode {
            PermissionMode::Ask => &self.ask,
            PermissionMode::AutoEdit => &self.auto_edit,
            PermissionMode::FullAuto => &self.full_auto,
        }
    }
}

impl Adapter {
    /// Vrai si la CLI peut recevoir ce modèle : champ `models` vide (tout passe)
    /// ou préfixe connu.
    pub fn accepts_model(&self, model: &str) -> bool {
        let m = model.trim().to_lowercase();
        self.models.is_empty() || self.models.iter().any(|p| m.starts_with(&p.to_lowercase()))
    }
}

impl Model {
    /// Modèle par défaut d'un niveau (`light`, `standard`, `heavy`) ; vide = celui de la CLI.
    pub fn tier(&self, tier: &str) -> &str {
        match tier {
            "light" => &self.light,
            "heavy" => &self.heavy,
            _ => &self.standard,
        }
    }
}

// ---------------------------------------------------------------------------
// Validation

/// Erreur de chargement d'un fichier d'adaptateur, affichée dans les réglages.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AdapterError {
    pub file: String,
    pub line: Option<usize>,
    pub field: Option<String>,
    pub message: String,
}

/// Drapeau ou valeur qui contourne les permissions : réservé à `full_auto`.
pub fn is_bypass(arg: &str) -> bool {
    let a = arg.to_lowercase();
    a == "never"
        || [
            "dangerously",
            "bypass",
            "yolo",
            "skip-permission",
            "no-sandbox",
            "danger-full-access",
            "full-auto",
            "auto-approve",
        ]
        .iter()
        .any(|k| a.contains(k))
}

fn valid_id(id: &str) -> bool {
    let mut c = id.chars();
    c.next().is_some_and(|f| f.is_ascii_lowercase())
        && id.len() <= 32
        && c.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '-' || x == '_')
}

fn valid_file_name(n: &str) -> bool {
    !n.is_empty() && !n.contains(['/', '\\', ':']) && n != "." && n != ".."
}

fn valid_home_path(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with(['/', '\\'])
        && !p.contains(':')
        && !p.split(['/', '\\']).any(|s| s == "..")
}

/// Contrôles de cohérence d'un adaptateur : (champ, message).
pub fn validate(a: &Adapter) -> Vec<(String, String)> {
    let mut e: Vec<(String, String)> = Vec::new();
    let mut err = |f: &str, m: String| e.push((f.to_string(), m));
    if !valid_id(&a.id) {
        err(
            "id",
            "identifiant invalide : minuscules, chiffres, - et _ (32 caractères max, commence par une lettre)".into(),
        );
    }
    if a.name.trim().is_empty() {
        err("name", "nom vide".into());
    }
    if a.command.trim().is_empty() || a.command.contains(['/', '\\']) || a.command.contains(' ') {
        err(
            "command",
            "nom d'exécutable seul attendu (cherché dans le PATH, sans chemin ni espace ; un chemin se règle dans la CLI)".into(),
        );
    }
    for f in &a.auth.files {
        if !valid_home_path(f) {
            err(
                "auth.files",
                format!("« {f} » : chemin relatif au dossier home attendu (sans .. ni lecteur)"),
            );
        }
    }
    for v in &a.auth.env {
        if v.is_empty() || !v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            err("auth.env", format!("« {v} » : nom de variable invalide"));
        }
    }
    if a.model.flag.as_deref().is_some_and(str::is_empty) {
        err("model.flag", "drapeau vide".into());
    }
    if (!a.model.light.is_empty() || !a.model.standard.is_empty() || !a.model.heavy.is_empty())
        && a.model.flag.is_none()
    {
        err(
            "model.flag",
            "modèles par niveau sans drapeau modèle".into(),
        );
    }
    // Aucun contournement hors full-auto, dans aucune liste d'arguments.
    let mut guarded: Vec<(&str, &[String])> = vec![
        ("permissions.ask", &a.permissions.ask),
        ("permissions.auto_edit", &a.permissions.auto_edit),
        ("instructions.args", &a.instructions.args),
        ("mcp.args", &a.mcp.args),
        ("version_args", &a.version_args),
    ];
    guarded.push(("lean.args", &a.lean.args));
    guarded.push(("lean.minimal_args", &a.lean.minimal_args));
    guarded.push(("lean.bare_args", &a.lean.bare_args));
    guarded.push(("lean.cache_args", &a.lean.cache_args));
    guarded.push(("lean.prompt_args", &a.lean.prompt_args));
    guarded.push(("lean.project_file_args", &a.lean.project_file_args));
    if let Some(r) = &a.resume {
        guarded.push(("resume.args", &r.args));
    }
    if let Some(h) = &a.headless {
        guarded.push(("headless.args", &h.args));
    }
    for (field, list) in guarded {
        if let Some(bad) = list.iter().find(|x| is_bypass(x)) {
            err(
                field,
                format!("« {bad} » contourne les permissions : réservé à permissions.full_auto"),
            );
        }
    }
    for (field, v) in [
        ("model.flag", a.model.flag.as_deref()),
        ("model.effort_flag", a.model.effort_flag.as_deref()),
        ("effort.flag", a.effort.flag.as_deref()),
        (
            "prompt.flag",
            a.prompt.as_ref().and_then(|p| p.flag.as_deref()),
        ),
        (
            "headless.max_turns_flag",
            a.headless
                .as_ref()
                .and_then(|h| h.max_turns_flag.as_deref()),
        ),
    ] {
        if let Some(bad) = v.filter(|x| is_bypass(x)) {
            err(
                field,
                format!("« {bad} » contourne les permissions : réservé à permissions.full_auto"),
            );
        }
    }
    if let Some(f) = &a.lean.prompt_file {
        if !valid_file_name(&f.name) {
            err(
                "lean.prompt_file.name",
                "nom de fichier seul attendu".into(),
            );
        }
        if !a.lean.prompt_args.iter().any(|x| x.contains("{file}")) {
            err(
                "lean.prompt_args",
                "{file} absent alors qu'un fichier est déclaré".into(),
            );
        }
    }
    if !a.lean.cache_note.is_empty() && !a.lean.cache_note_args.iter().any(|x| x.contains("{text}"))
    {
        err("lean.cache_note_args", "doit contenir {text}".into());
    }
    if !a.lean.project_file_args.is_empty()
        && !a
            .lean
            .project_file_args
            .iter()
            .any(|x| x.contains("{file}"))
    {
        err("lean.project_file_args", "doit contenir {file}".into());
    }
    let ins = &a.instructions;
    if ins.file.is_some() && !ins.args.is_empty() {
        err(
            "instructions",
            "`file` et `args` sont exclusifs : un seul des deux".into(),
        );
    }
    if !ins.args.is_empty()
        && !ins
            .args
            .iter()
            .any(|x| x.contains("{text}") || x.contains("{toml}"))
    {
        err("instructions.args", "doit contenir {text} ou {toml}".into());
    }
    if let Some(f) = &ins.file
        && !valid_file_name(f)
    {
        err(
            "instructions.file",
            "nom de fichier seul attendu (posé à la racine du worktree)".into(),
        );
    }
    if let Some(p) = &a.prompt {
        match (p.position, p.flag.as_deref()) {
            (PromptPos::Flag, None | Some("")) => {
                err("prompt.flag", "requis quand position = \"flag\"".into())
            }
            (PromptPos::First | PromptPos::Last, Some(_)) => {
                err("prompt.flag", "inutile hors position = \"flag\"".into())
            }
            _ => {}
        }
    }
    if let Some(r) = &a.resume
        && r.args.is_empty()
    {
        err("resume.args", "liste vide".into());
    }
    if let Some(t) = &a.trust {
        if t.detect.iter().all(|d| d.trim().is_empty()) {
            err("trust.detect", "au moins un motif de texte attendu".into());
        }
        if t.accept.is_empty() {
            err("trust.accept", "liste vide".into());
        }
    }
    if let Some(h) = &a.headless {
        let n = h.args.iter().filter(|x| x.contains("{prompt}")).count();
        if n != 1 {
            err(
                "headless.args",
                format!("{{prompt}} doit apparaître une fois (trouvé {n})"),
            );
        }
        if let Some(f) = &h.project_file
            && !valid_file_name(f)
        {
            err(
                "headless.project_file",
                "nom de fichier seul attendu".into(),
            );
        }
    }
    if let Some(f) = &a.mcp.file {
        if !valid_file_name(&f.name) {
            err("mcp.file.name", "nom de fichier seul attendu".into());
        }
        if !a.mcp.args.iter().any(|x| x.contains("{file}")) {
            err(
                "mcp.args",
                "{file} absent alors qu'un fichier est déclaré".into(),
            );
        }
    } else if a.mcp.args.iter().any(|x| x.contains("{file}")) {
        err("mcp.file", "{file} utilisé sans [mcp.file]".into());
    }
    e
}

/// Numéro de ligne (à partir de 1) du premier `clé =` ou `[clé]` du texte.
fn line_of(text: &str, field: &str) -> Option<usize> {
    let key = field.rsplit('.').next().unwrap_or(field);
    text.lines()
        .position(|l| {
            let t = l.trim_start();
            t.strip_prefix(key)
                .is_some_and(|r| r.trim_start().starts_with('='))
                || t.strip_prefix('[')
                    .is_some_and(|r| r.trim_start_matches('[').trim_start().starts_with(key))
        })
        .map(|i| i + 1)
}

/// Texte entièrement commenté ou vide : un modèle non rempli, pas une erreur.
fn is_blank_template(text: &str) -> bool {
    text.lines()
        .all(|l| l.trim().is_empty() || l.trim_start().starts_with('#'))
}

fn parse_text(text: &str, file: &str) -> Result<Adapter, Vec<AdapterError>> {
    let a: Adapter = toml::from_str(text).map_err(|e| {
        let line = e
            .span()
            .map(|s| text[..s.start.min(text.len())].matches('\n').count() + 1);
        let msg = e.message().to_string();
        let field = msg.split('`').nth(1).map(str::to_string);
        vec![AdapterError {
            file: file.to_string(),
            line,
            field,
            message: msg,
        }]
    })?;
    let errs = validate(&a);
    if errs.is_empty() {
        Ok(a)
    } else {
        Err(errs
            .into_iter()
            .map(|(field, message)| AdapterError {
                file: file.to_string(),
                line: line_of(text, &field),
                field: Some(field),
                message,
            })
            .collect())
    }
}

// ---------------------------------------------------------------------------
// Registre

const BUILTIN_SRC: [(&str, &str); 4] = [
    ("claude.toml", include_str!("../adapters/claude.toml")),
    ("codex.toml", include_str!("../adapters/codex.toml")),
    ("agy.toml", include_str!("../adapters/agy.toml")),
    ("grok.toml", include_str!("../adapters/grok.toml")),
];

/// Les adaptateurs vivent aussi longtemps que le processus (fuite volontaire,
/// bornée : un même texte n'est alloué qu'une fois, voir `intern`).
type Leaked = &'static Adapter;

fn builtins() -> &'static Vec<Leaked> {
    static B: OnceLock<Vec<Leaked>> = OnceLock::new();
    B.get_or_init(|| {
        BUILTIN_SRC
            .iter()
            .map(|(file, src)| {
                let a = parse_text(src, file).unwrap_or_else(|e| {
                    panic!("adaptateur intégré {file} invalide : {e:?}");
                });
                &*Box::leak(Box::new(a))
            })
            .collect()
    })
}

fn user() -> &'static RwLock<Vec<Leaked>> {
    static U: OnceLock<RwLock<Vec<Leaked>>> = OnceLock::new();
    U.get_or_init(|| RwLock::new(Vec::new()))
}

fn errors_store() -> &'static RwLock<Vec<AdapterError>> {
    static E: OnceLock<RwLock<Vec<AdapterError>>> = OnceLock::new();
    E.get_or_init(|| RwLock::new(Vec::new()))
}

fn intern(src: &str, a: Adapter) -> Leaked {
    static CACHE: OnceLock<Mutex<BTreeMap<String, Leaked>>> = OnceLock::new();
    let mut m = CACHE
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    m.entry(src.to_string())
        .or_insert_with(|| Box::leak(Box::new(a)))
}

/// Tous les adaptateurs : intégrés d'abord (ordre fixe), puis ceux de l'utilisateur.
pub fn all() -> Vec<&'static Adapter> {
    let mut v: Vec<Leaked> = builtins().clone();
    v.extend(user().read().map(|u| u.clone()).unwrap_or_default());
    v
}

pub fn get(id: &str) -> Option<&'static Adapter> {
    all().into_iter().find(|a| a.id == id)
}

pub fn is_builtin(id: &str) -> bool {
    builtins().iter().any(|a| a.id == id)
}

pub fn errors() -> Vec<AdapterError> {
    errors_store().read().map(|e| e.clone()).unwrap_or_default()
}

/// Charge les `*.toml` du dossier (absent = aucun). Remplace les adaptateurs
/// utilisateur et la liste d'erreurs ; retourne les erreurs.
pub fn load_dir(dir: &Path) -> Vec<AdapterError> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    p.is_file()
                        && p.extension()
                            .is_some_and(|x| x.eq_ignore_ascii_case("toml"))
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    let mut loaded: Vec<(String, Leaked)> = Vec::new();
    let mut errs: Vec<AdapterError> = Vec::new();
    for p in files {
        let file = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let text = match std::fs::read_to_string(&p) {
            Ok(t) => t,
            Err(e) => {
                errs.push(AdapterError {
                    file,
                    line: None,
                    field: None,
                    message: format!("lecture impossible : {e}"),
                });
                continue;
            }
        };
        if is_blank_template(&text) {
            continue;
        }
        match parse_text(&text, &file) {
            Ok(a) => {
                if is_builtin(&a.id) {
                    errs.push(AdapterError {
                        line: line_of(&text, "id"),
                        file,
                        field: Some("id".into()),
                        message: format!(
                            "l'identifiant « {} » est celui d'une CLI intégrée : choisir un autre",
                            a.id
                        ),
                    });
                } else if let Some((other, _)) = loaded.iter().find(|(_, x)| x.id == a.id) {
                    errs.push(AdapterError {
                        line: line_of(&text, "id"),
                        file,
                        field: Some("id".into()),
                        message: format!("l'identifiant « {} » est déjà pris par {other}", a.id),
                    });
                } else {
                    loaded.push((file, intern(&text, a)));
                }
            }
            Err(mut e) => errs.append(&mut e),
        }
    }
    if let Ok(mut u) = user().write() {
        *u = loaded.into_iter().map(|(_, a)| a).collect();
    }
    if let Ok(mut e) = errors_store().write() {
        *e = errs.clone();
    }
    errs
}

// ---------------------------------------------------------------------------
// Modèle de nouvel adaptateur

pub const TEMPLATE: &str = r##"# Nouvel adaptateur de CLI d'agent. Décommentez et adaptez ; le guide complet
# est dans docs/ADAPTERS.md. Rechargez ensuite depuis Paramètres > CLI d'agents.
# Les identifiants des CLI intégrées (claude, codex, agy, grok) sont réservés.
#
# id = "macli"                    # minuscules, chiffres, - et _
# name = "Ma CLI"
# command = "macli"               # exécutable cherché dans le PATH
# version_args = ["--version"]
# usage = "none"                  # claude | codex | grok | none (parseur de journaux d'usage)
#
# [auth]                          # détection : existence seulement, jamais lu
# files = [".macli/auth.json"]    # relatifs au dossier home
# env = ["MACLI_API_KEY"]
#
# [model]
# flag = "--model"
# light = ""                      # modèle par niveau de tâche (vide = défaut de la CLI)
# standard = ""
# heavy = ""
# suggestions = ["petit", "grand"]
#
# [permissions]                   # le contournement n'est permis que dans full_auto
# ask = ["--approval", "ask"]
# auto_edit = ["--approval", "edits"]
# full_auto = ["--approval", "all"]
#
# [instructions]                  # soit args ({text} ou {toml}), soit file
# args = ["--system", "{text}"]
# # file = "AGENTS.md"
#
# [prompt]                        # message initial en mode interactif
# position = "last"               # first | last | flag
# # flag = "-i"
#
# [resume]
# args = ["--continue"]
# position = "after"              # before | after
#
# [headless]                      # mode non interactif du banc
# args = ["run", "{prompt}", "--json"]
# output = "generic"              # claude | codex | generic
#
# [mcp]                           # {url}, {token} ; vide = aucune injection
# args = []
#
# [trust]                         # écran « faire confiance à ce dossier » de la CLI
# detect = ["Do you trust this folder"]   # textes reconnus dans la sortie (sans ANSI, sans casse ni espaces)
# accept = ["\u001b[B", "\r"]     # touches envoyées pour accepter
"##;

/// Crée un modèle commenté dans le dossier et retourne son chemin.
pub fn create_template(dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Dossier des adaptateurs : {e}"))?;
    let mut n = 1;
    let path = loop {
        let name = if n == 1 {
            "nouvel-adaptateur.toml".to_string()
        } else {
            format!("nouvel-adaptateur-{n}.toml")
        };
        let p = dir.join(name);
        if !p.exists() {
            break p;
        }
        n += 1;
    };
    std::fs::write(&path, TEMPLATE).map_err(|e| format!("Modèle d'adaptateur : {e}"))?;
    Ok(path)
}

// ---------------------------------------------------------------------------
// Commandes Tauri

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdaptersState {
    pub dir: String,
    pub errors: Vec<AdapterError>,
    /// Identifiants des adaptateurs chargés depuis le dossier utilisateur.
    pub user_ids: Vec<String>,
}

fn dir_of(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    use tauri::Manager;
    app.path()
        .app_data_dir()
        .map(|p| p.join("adapters"))
        .map_err(|e| e.to_string())
}

fn state_for(dir: &Path) -> AdaptersState {
    AdaptersState {
        dir: dir.to_string_lossy().into_owned(),
        errors: errors(),
        user_ids: all()
            .into_iter()
            .filter(|a| !is_builtin(&a.id))
            .map(|a| a.id.clone())
            .collect(),
    }
}

#[tauri::command]
pub fn adapters_state(app: tauri::AppHandle) -> Result<AdaptersState, String> {
    Ok(state_for(&dir_of(&app)?))
}

/// Recharge le dossier utilisateur et relance la détection des CLI.
#[tauri::command]
pub async fn reload_adapters(app: tauri::AppHandle) -> Result<AdaptersState, String> {
    crate::blocking(move || {
        let dir = dir_of(&app)?;
        load_dir(&dir);
        crate::clis::invalidate(&app);
        Ok(state_for(&dir))
    })
    .await
}

/// Crée un modèle commenté puis ouvre le dossier des adaptateurs.
#[tauri::command]
pub fn new_adapter(app: tauri::AppHandle) -> Result<String, String> {
    let dir = dir_of(&app)?;
    let path = create_template(&dir)?;
    let opener = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(opener)
        .arg(&dir)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_de_modeles_de_chaque_adapter() {
        for a in all() {
            let opts = model_options(a);
            assert!(!opts.is_empty(), "{}", a.id);
            let mut ids: Vec<&str> = opts.iter().map(|o| o.id.as_str()).collect();
            assert!(
                opts.iter()
                    .all(|o| !o.id.trim().is_empty() && !o.label.is_empty())
            );
            assert!(
                opts.iter().all(|o| a.accepts_model(&o.id)),
                "{} : modèle refusé par l'adapter",
                a.id
            );
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), opts.len(), "{} : doublon", a.id);
        }
        let claude = model_options(get("claude").unwrap());
        for id in [
            "opus",
            "sonnet",
            "haiku",
            "claude-opus-5-5",
            "claude-sonnet-5-5",
            "claude-haiku-5-5",
            "claude-fable-5-2",
        ] {
            assert!(claude.iter().any(|o| o.id == id), "{id}");
        }
    }

    #[test]
    fn modeles_par_prefixe_et_ecrans_integres() {
        let codex = get("codex").unwrap();
        assert!(codex.accepts_model("gpt-6-luna") && !codex.accepts_model("sonnet"));
        let claude = get("claude").unwrap();
        assert!(
            claude.accepts_model("Sonnet")
                && claude.accepts_model("claude-opus-4")
                && !claude.accepts_model("gpt-5")
        );
        assert_eq!(
            get("codex").unwrap().trust.as_ref().unwrap().window_ms,
            30_000
        );
        let agy = get("agy").unwrap().trust.as_ref().unwrap();
        assert!(agy.detect.iter().any(|d| d.contains("Do you trust")));
        assert!(
            get("codex")
                .unwrap()
                .trust
                .as_ref()
                .unwrap()
                .detect
                .iter()
                .any(|d| d.contains("Do you trust"))
        );
        assert_eq!(default_window(), 15_000);
        assert_eq!(claude.exit_command.as_deref(), Some("/exit"));
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("psas-adapters-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const OK: &str = r#"
id = "opencode"
name = "OpenCode"
command = "opencode"

[auth]
env = ["OPENCODE_API_KEY"]

[permissions]
ask = ["--mode", "ask"]
full_auto = ["--yolo"]
"#;

    #[test]
    fn les_quatre_integrees_sont_valides() {
        let ids: Vec<&str> = builtins().iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["claude", "codex", "agy", "grok"]);
    }

    #[test]
    fn agy_n_emet_jamais_le_contournement() {
        let a = get("agy").unwrap();
        for m in [
            PermissionMode::Ask,
            PermissionMode::AutoEdit,
            PermissionMode::FullAuto,
        ] {
            assert!(
                !a.permissions
                    .for_mode(m)
                    .iter()
                    .any(|x| x.contains("dangerously-skip-permissions"))
            );
        }
        assert_eq!(a.permissions.full_auto, ["--mode", "auto"]);
    }

    #[test]
    fn contournement_refuse_hors_full_auto() {
        for (field, body) in [
            (
                "permissions.ask",
                "[permissions]\nask = [\"--dangerously-skip-permissions\"]",
            ),
            (
                "permissions.auto_edit",
                "[permissions]\nauto_edit = [\"--permission-mode\", \"bypassPermissions\"]",
            ),
            (
                "instructions.args",
                "[instructions]\nargs = [\"--yolo\", \"{text}\"]",
            ),
            (
                "headless.args",
                "[headless]\nargs = [\"{prompt}\", \"--yolo\"]",
            ),
            ("mcp.args", "[mcp]\nargs = [\"-a\", \"never\"]"),
        ] {
            let src = format!("id = \"x\"\nname = \"X\"\ncommand = \"x\"\n{body}\n");
            let e = parse_text(&src, "x.toml").unwrap_err();
            assert!(
                e.iter().any(|e| e.field.as_deref() == Some(field)),
                "{field}: {e:?}"
            );
        }
        // En full_auto, c'est permis.
        assert!(parse_text(OK, "ok.toml").is_ok());
    }

    #[test]
    fn erreurs_avec_fichier_ligne_et_champ() {
        // Champ inconnu : ligne et champ tirés de l'erreur TOML.
        let src = "id = \"x\"\nname = \"X\"\ncommand = \"x\"\nbogus = 1\n";
        let e = parse_text(src, "a.toml").unwrap_err();
        assert_eq!(e[0].file, "a.toml");
        assert_eq!(e[0].line, Some(4));
        assert_eq!(e[0].field.as_deref(), Some("bogus"));
        // Champ requis manquant.
        let e = parse_text("id = \"x\"\nname = \"X\"\n", "b.toml").unwrap_err();
        assert_eq!(e[0].field.as_deref(), Some("command"));
        // Erreur sémantique : ligne du champ fautif.
        let src = "id = \"X Y\"\nname = \"X\"\ncommand = \"x\"\n";
        let e = parse_text(src, "c.toml").unwrap_err();
        assert_eq!((e[0].line, e[0].field.as_deref()), (Some(1), Some("id")));
        let src = "id = \"x\"\nname = \"X\"\ncommand = \"x\"\n[headless]\nargs = [\"run\"]\n";
        let e = parse_text(src, "d.toml").unwrap_err();
        assert_eq!(e[0].field.as_deref(), Some("headless.args"));
        assert_eq!(e[0].line, Some(5));
    }

    #[test]
    fn le_dossier_utilisateur_ne_remplace_pas_un_integre() {
        let d = tmp("dir");
        std::fs::write(d.join("ok.toml"), OK).unwrap();
        std::fs::write(
            d.join("vole.toml"),
            "id = \"claude\"\nname = \"Faux\"\ncommand = \"faux\"\n",
        )
        .unwrap();
        std::fs::write(d.join("doublon.toml"), OK).unwrap();
        std::fs::write(d.join("modele.toml"), TEMPLATE).unwrap();
        std::fs::write(d.join("casse.toml"), "id = ").unwrap();
        std::fs::write(d.join("note.txt"), "x").unwrap();
        let errs = load_dir(&d);
        assert_eq!(get("opencode").unwrap().name, "OpenCode");
        assert_eq!(get("claude").unwrap().name, "Claude Code");
        let files: Vec<&str> = errs.iter().map(|e| e.file.as_str()).collect();
        assert!(files.contains(&"vole.toml") && files.contains(&"casse.toml"));
        assert!(files.contains(&"ok.toml") || files.contains(&"doublon.toml"));
        assert!(!files.contains(&"modele.toml") && !files.contains(&"note.txt"));
        // Recharger après correction : les erreurs disparaissent.
        std::fs::remove_file(d.join("vole.toml")).unwrap();
        std::fs::remove_file(d.join("casse.toml")).unwrap();
        std::fs::remove_file(d.join("doublon.toml")).unwrap();
        assert!(load_dir(&d).is_empty());
        std::fs::remove_file(d.join("ok.toml")).unwrap();
        load_dir(&d);
        assert!(get("opencode").is_none());
        let t = create_template(&d).unwrap();
        assert!(t.is_file());
        assert!(load_dir(&d).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn claude_et_codex_declarent_leur_ecran_de_confiance() {
        let c = get("claude").unwrap().trust.as_ref().unwrap();
        assert_eq!(c.accept, ["\u{1b}[B", "\r"]);
        assert!(c.detect.iter().any(|d| d.contains("project you created")));
        let x = get("codex").unwrap().trust.as_ref().unwrap();
        assert_eq!(x.accept, ["\r"]);
        assert!(get("grok").unwrap().trust.is_none());
        assert!(validate(get("claude").unwrap()).is_empty());
    }
}
