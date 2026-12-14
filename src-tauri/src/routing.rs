//! Routage du modèle par tâche : 3 niveaux (`light`, `standard`, `heavy`), une
//! table éditable par CLI (réglages) et un classifieur heuristique, sans IA,
//! qui range une tâche dans un niveau d'après son texte. Un profil dont le
//! modèle vaut `auto` suit ce routage ; un modèle explicite n'est jamais
//! remplacé.
//!
//! Défauts : claude utilise les alias de `--model` (`haiku`, `sonnet`,
//! `opus`). Les autres CLI n'ont aucun défaut : modèle par défaut de la CLI,
//! sauf si l'utilisateur remplit la table.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Valeur du champ modèle d'un profil qui active le routage.
pub const AUTO: &str = "auto";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    Light,
    Standard,
    Heavy,
}

impl Tier {
    pub const ALL: [Tier; 3] = [Tier::Light, Tier::Standard, Tier::Heavy];

    pub fn as_str(self) -> &'static str {
        match self {
            Tier::Light => "light",
            Tier::Standard => "standard",
            Tier::Heavy => "heavy",
        }
    }

    pub fn parse(s: &str) -> Option<Tier> {
        match s.trim().to_lowercase().as_str() {
            "light" => Some(Tier::Light),
            "standard" => Some(Tier::Standard),
            "heavy" => Some(Tier::Heavy),
            _ => None,
        }
    }
}

/// Réponse donnée quand `heavy` est demandé sans `reason`.
pub const HEAVY_NOTE: &str = "tier=heavy refusé faute de `reason` : ramené à standard. heavy n'est permis, avec une `reason` courte, que pour de la conception/architecture ou un problème que standard a déjà raté ; retouches, corrections et réglages = standard.";

/// `heavy` exige une raison non vide. Renvoie le niveau effectif et vrai si
/// `heavy` a été ramené à `standard`.
pub fn gate_heavy(tier: Tier, reason: Option<&str>) -> (Tier, bool) {
    if tier == Tier::Heavy && reason.is_none_or(|r| r.trim().is_empty()) {
        (Tier::Standard, true)
    } else {
        (tier, false)
    }
}

/// Modèle par défaut d'un (CLI, niveau) : celui que déclare l'adaptateur.
fn default_model(cli: &str, tier: Tier) -> &'static str {
    crate::adapters::get(cli).map_or("", |a| a.model.tier(tier.as_str()))
}

/// Ligne de la table qui règle l'effort de raisonnement d'agy (`--effort`) par
/// niveau, au lieu d'un modèle. Valeurs : `none|low|medium|high|xhigh|max`.
#[cfg(test)]
pub const AGY_EFFORT_ROW: &str = "agy:effort";

/// Ligne d'effort d'une CLI (`<id>:effort`).
fn effort_row(cli: &str) -> String {
    format!("{cli}:effort")
}

/// La CLI déclare un drapeau d'effort réglé par niveau.
fn has_effort(cli: &str) -> bool {
    crate::adapters::get(cli).is_some_and(|a| a.model.effort_flag.is_some())
}
const EFFORTS: [&str; 6] = ["none", "low", "medium", "high", "xhigh", "max"];

/// Effort par défaut d'un niveau pour agy : léger = `low`, lourd = `high`.
fn default_effort(tier: Tier) -> &'static str {
    match tier {
        Tier::Light => "low",
        Tier::Standard => "",
        Tier::Heavy => "high",
    }
}

/// Table CLI → niveau → modèle. Une chaîne vide = modèle par défaut de la CLI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct Routing(pub BTreeMap<String, BTreeMap<String, String>>);

impl Default for Routing {
    fn default() -> Self {
        let mut r = Routing(BTreeMap::new());
        r.normalize(&crate::clis::known_ids());
        r
    }
}

impl Routing {
    /// Une entrée complète par CLI connue (valeurs manquantes = défaut), rien
    /// pour les CLI inconnues, valeurs nettoyées.
    pub fn normalize(&mut self, known: &[&str]) {
        let efforts: Vec<&str> = known.iter().copied().filter(|c| has_effort(c)).collect();
        let rows: Vec<String> = efforts.iter().map(|c| effort_row(c)).collect();
        self.0
            .retain(|k, _| known.contains(&k.as_str()) || rows.contains(k));
        for cli in &efforts {
            let row = self.0.entry(effort_row(cli)).or_default();
            row.retain(|t, _| Tier::parse(t).is_some());
            for tier in Tier::ALL {
                let slot = row
                    .entry(tier.as_str().to_string())
                    .or_insert_with(|| default_effort(tier).to_string());
                *slot = slot.trim().to_lowercase();
                if !slot.is_empty() && !EFFORTS.contains(&slot.as_str()) {
                    *slot = default_effort(tier).to_string();
                }
            }
        }
        for cli in known {
            let row = self.0.entry((*cli).to_string()).or_default();
            row.retain(|t, _| Tier::parse(t).is_some());
            for tier in Tier::ALL {
                let slot = row
                    .entry(tier.as_str().to_string())
                    .or_insert_with(|| default_model(cli, tier).to_string());
                *slot = slot.trim().to_string();
            }
        }
    }

    /// Modèle à passer à la CLI, `None` pour garder son modèle par défaut.
    pub fn model(&self, cli: &str, tier: Tier) -> Option<String> {
        self.0
            .get(cli)
            .and_then(|r| r.get(tier.as_str()))
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
    }
}

impl Routing {
    /// Effort `--effort` du niveau (agy seulement), `None` = effort par défaut.
    pub fn effort(&self, cli: &str, tier: Tier) -> Option<String> {
        if !has_effort(cli) {
            return None;
        }
        self.0
            .get(&effort_row(cli))
            .and_then(|r| r.get(tier.as_str()))
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
    }
}

/// Le champ modèle d'un profil demande le routage.
pub fn is_auto(model: Option<&str>) -> bool {
    model.is_some_and(|m| m.trim().eq_ignore_ascii_case(AUTO))
}

/// Modèle réellement passé à la CLI : le routage pour `auto` (niveau
/// `standard` si inconnu), sinon le modèle explicite du profil.
pub fn effective_model(
    model: Option<&str>,
    tier: Option<Tier>,
    cli: &str,
    routing: &Routing,
) -> Option<String> {
    if is_auto(model) {
        return routing.model(cli, tier.unwrap_or(Tier::Standard));
    }
    model
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string)
}

/// Niveau d'un agent : paramètre explicite d'abord, sinon classifieur.
pub fn pick_tier(explicit: Option<Tier>, task: &str) -> Tier {
    explicit.unwrap_or_else(|| classify(task))
}

// ---------------------------------------------------------------------------
// Classifieur

/// Mots-clés d'une tâche mécanique. Un mot-clé est comparé sans accents ni
/// casse, au début d'un mot ; il doit aussi finir un mot, sauf s'il se termine
/// par `*` (radical).
pub const LIGHT_KEYWORDS: &[&str] = &[
    // FR
    "renomm*",
    "formate",
    "formater",
    "formatage",
    "reformat*",
    "faute",
    "fautes",
    "typo",
    "coquille",
    "orthograph*",
    "met a jour les imports",
    "mets a jour les imports",
    "mettre a jour les imports",
    "trie les imports",
    "corrige les imports",
    "mets a jour la doc*",
    "mettre a jour la doc*",
    "met a jour la doc*",
    "mise a jour de la doc*",
    "met a jour le changelog",
    "mettre a jour le changelog",
    "mets a jour le changelog",
    "changelog",
    "ajoute un test simple",
    "test simple",
    "indentation",
    // FR : tests à écrire, questions et recherches dans le code
    "ajoute un test*",
    "ajoute des tests",
    "ecris un test*",
    "ecris des tests",
    "ecris les tests",
    "ou est",
    "ou se trouve",
    "ou sont",
    "quel fichier",
    "quelle fonction",
    "explique*",
    // EN
    "rename*",
    "renaming",
    "formatting",
    "formatter",
    "reformat*",
    "typo",
    "typos",
    "spelling",
    "misspell*",
    "update the imports",
    "update imports",
    "fix imports",
    "sort imports",
    "update the docs",
    "update docs",
    "update the documentation",
    "update the readme",
    "add a simple test",
    "add a unit test",
    "simple test",
    "whitespace",
    "indent",
    "lint fixes",
    // EN : tests à écrire, questions et recherches dans le code
    "add a test*",
    "add tests",
    "write a test*",
    "write tests",
    "write unit tests",
    "where is",
    "where are",
    "where does",
    "which file",
    "which function",
    "what does",
    "how does",
    "explain*",
];

/// Mots-clés d'une tâche de fond : l'emporte sur les mots mécaniques.
pub const HEAVY_KEYWORDS: &[&str] = &[
    // FR
    "architectur*",
    "refonte",
    "refondre",
    "refactorisation",
    "conception",
    "concevoir",
    "concois",
    "bug difficile",
    "bug complexe",
    "bug tordu",
    "bug subtil",
    "securite",
    "securiser",
    "faille*",
    "vulnerabilite*",
    "concurrence",
    "interblocage",
    // EN
    "redesign*",
    "rewrite",
    "overhaul",
    "design",
    "hard bug",
    "tricky bug",
    "difficult bug",
    "subtle bug",
    "security",
    "secure",
    "vulnerab*",
    "race condition*",
    "deadlock*",
    "concurrency",
    "threat model*",
];

/// Minuscules, sans accents, tout ce qui n'est pas alphanumérique devient un
/// espace ; le résultat est encadré d'espaces.
fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push(' ');
    let mut last_space = true;
    for c in s.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        };
        if c.is_alphanumeric() {
            out.push(c);
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    if !last_space {
        out.push(' ');
    }
    out
}

fn matches(text: &str, keyword: &str) -> bool {
    match keyword.strip_suffix('*') {
        Some(stem) => text.contains(&format!(" {stem}")),
        None => text.contains(&format!(" {keyword} ")),
    }
}

/// Le classifieur ne lit que la première ligne (200 caractères max), qui porte
/// l'objectif d'un brief : la suite cite des fichiers et des commandes dont
/// les mots (« docs », « test ») ne disent rien de la difficulté.
const HEAD_CHARS: usize = 200;

/// Niveau d'une tâche d'après son texte : `heavy` si un mot de fond y figure,
/// sinon `light` si un mot mécanique y figure, sinon `standard`.
pub fn classify(task: &str) -> Tier {
    let head: String = task
        .trim()
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(HEAD_CHARS)
        .collect();
    let text = normalize(&head);
    if HEAVY_KEYWORDS.iter().any(|k| matches(&text, k)) {
        Tier::Heavy
    } else if LIGHT_KEYWORDS.iter().any(|k| matches(&text, k)) {
        Tier::Light
    } else {
        Tier::Standard
    }
}

/// Mots-clés d'une tâche d'interface visible. Le marqueur `[UI]` posé par
/// l'orchestrateur en tête du titre ou du brief s'y reconnaît aussi (`ui`).
pub const UI_KEYWORDS: &[&str] = &[
    "ui",
    "ux",
    "interface*",
    "frontend",
    "front",
    "front end",
    "css",
    "scss",
    "tailwind",
    "html",
    "tsx",
    "jsx",
    "svelte",
    "composant*",
    "component*",
    "layout*",
    "mise en page",
    "ecran*",
    "screen*",
    "page",
    "pages",
    "landing",
    "style*",
    "stylis*",
    "bouton*",
    "button*",
    "modale*",
    "modal*",
    "responsive",
    "animation*",
    "animer",
    "theme*",
    "mode sombre",
    "dark mode",
    "sidebar",
    "navbar",
    "menu*",
    "dashboard",
    "tableau de bord",
    "maquette*",
    "mockup*",
    "visuel*",
    "visual*",
    "affichage",
    "typograph*",
    "couleur*",
    "icone*",
    "icon*",
];

/// La tâche touche l'interface visible : même lecture que `classify` (première
/// ligne seulement, mots entiers), sans IA.
pub fn is_ui_task(task: &str) -> bool {
    let head: String = task
        .trim()
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(HEAD_CHARS)
        .collect();
    let text = normalize(&head);
    UI_KEYWORDS.iter().any(|k| matches(&text, k))
}

/// Modèles proposés en suggestion (jamais appliqués d'office) : alias claude,
/// noms vus dans `grok models` et dans le cache de modèles de codex.
pub fn suggestions(cli: &str) -> Vec<&'static str> {
    if cli.ends_with(":effort") {
        return EFFORTS.to_vec();
    }
    crate::adapters::get(cli).map_or_else(Vec::new, |a| {
        a.model.suggestions.iter().map(String::as_str).collect()
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutingInfo {
    pub light: Vec<&'static str>,
    pub heavy: Vec<&'static str>,
    pub suggestions: BTreeMap<String, Vec<&'static str>>,
}

#[tauri::command]
pub fn routing_info() -> RoutingInfo {
    RoutingInfo {
        light: LIGHT_KEYWORDS.to_vec(),
        heavy: HEAVY_KEYWORDS.to_vec(),
        suggestions: crate::clis::known_ids()
            .into_iter()
            .flat_map(|c| {
                let mut rows = vec![c.to_string()];
                if has_effort(c) {
                    rows.push(effort_row(c));
                }
                rows
            })
            .map(|c| (c.clone(), suggestions(&c)))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifieur_sur_des_phrases_fr_et_en() {
        let cases: &[(&str, Tier)] = &[
            (
                "Renomme la fonction parse_total en compute_total",
                Tier::Light,
            ),
            (
                "Rename the helper `fetchUser` to `loadUser` everywhere",
                Tier::Light,
            ),
            ("Formate le dossier src avec rustfmt", Tier::Light),
            ("Run the formatter on the whole repo", Tier::Light),
            ("Corrige une faute dans le README", Tier::Light),
            ("Fix a typo in the error message", Tier::Light),
            (
                "Mets à jour les imports après le déplacement du module",
                Tier::Light,
            ),
            ("Update the imports in utils.py", Tier::Light),
            ("Mets à jour la doc de l'API publique", Tier::Light),
            ("Update the docs for the new flag", Tier::Light),
            ("Mets à jour le changelog pour la 1.2", Tier::Light),
            ("Ajoute un test simple pour la fonction clamp", Tier::Light),
            ("Add a simple test for slugify", Tier::Light),
            ("Écris des tests pour le panier", Tier::Light),
            ("Write tests for the cart module", Tier::Light),
            ("Où se trouve le calcul de la TVA ?", Tier::Light),
            ("Which function computes the total?", Tier::Light),
            ("Explique comment le panier est validé", Tier::Light),
            ("Explique l'architecture du cache", Tier::Heavy),
            (
                "Conçois l'architecture du module de synchronisation",
                Tier::Heavy,
            ),
            ("Refonte du système de cache", Tier::Heavy),
            ("Redesign the plugin loader", Tier::Heavy),
            ("Investigate a hard bug in the scheduler", Tier::Heavy),
            ("Audit de sécurité des entrées utilisateur", Tier::Heavy),
            ("Fix the security hole in the login form", Tier::Heavy),
            // Le mot de fond l'emporte sur le mot mécanique.
            (
                "Renomme les types lors de la refonte de l'architecture",
                Tier::Heavy,
            ),
            ("Implémente la pagination des résultats", Tier::Standard),
            ("Add retry logic to the HTTP client", Tier::Standard),
            (
                "Corrige le bug du calcul de TVA dans le panier",
                Tier::Standard,
            ),
            // Pas de faux positif sur un mot qui en contient un autre.
            ("Gère l'information importante du profil", Tier::Standard),
            ("Ajoute la formation des groupes", Tier::Standard),
            ("", Tier::Standard),
        ];
        for (text, want) in cases {
            assert_eq!(classify(text), *want, "{text}");
        }
    }

    #[test]
    fn seule_la_premiere_ligne_compte() {
        let brief = "Implémente le moteur de règles\nFichiers : docs/PRD.md, CHANGELOG\nVérifie : renomme rien";
        assert_eq!(classify(brief), Tier::Standard);
        let brief = "Renomme foo en bar\nContexte : voir l'architecture";
        assert_eq!(classify(brief), Tier::Light);
    }

    #[test]
    fn niveau_explicite_prioritaire() {
        assert_eq!(pick_tier(Some(Tier::Heavy), "Renomme x en y"), Tier::Heavy);
        assert_eq!(pick_tier(None, "Renomme x en y"), Tier::Light);
        assert_eq!(Tier::parse(" HEAVY "), Some(Tier::Heavy));
        assert_eq!(Tier::parse("lourd"), None);
    }

    #[test]
    fn table_par_defaut_et_normalisation() {
        let r = Routing::default();
        assert_eq!(r.model("claude", Tier::Light).as_deref(), Some("haiku"));
        assert_eq!(r.model("claude", Tier::Standard).as_deref(), Some("sonnet"));
        assert_eq!(r.model("claude", Tier::Heavy).as_deref(), Some("opus"));
        for cli in ["codex", "grok"] {
            assert!(
                Tier::ALL.iter().all(|t| r.model(cli, *t).is_none()),
                "{cli}"
            );
        }
        let mut custom = Routing(BTreeMap::from([
            (
                "codex".to_string(),
                BTreeMap::from([("light".to_string(), "  gpt-6-luna ".to_string())]),
            ),
            ("inconnue".to_string(), BTreeMap::new()),
        ]));
        custom.normalize(&["claude", "codex"]);
        assert_eq!(
            custom.model("codex", Tier::Light).as_deref(),
            Some("gpt-6-luna")
        );
        assert_eq!(custom.model("codex", Tier::Heavy), None);
        assert_eq!(
            custom.model("claude", Tier::Light).as_deref(),
            Some("haiku")
        );
        assert!(!custom.0.contains_key("inconnue"));
    }

    #[test]
    fn modele_effectif() {
        let r = Routing::default();
        let e = |m: Option<&str>, t: Option<Tier>, c: &str| effective_model(m, t, c, &r);
        assert_eq!(
            e(Some("auto"), Some(Tier::Light), "claude").as_deref(),
            Some("haiku")
        );
        assert_eq!(e(Some(" AUTO "), None, "claude").as_deref(), Some("sonnet"));
        assert_eq!(e(Some("auto"), Some(Tier::Heavy), "codex"), None);
        // Un modèle explicite n'est jamais remplacé, même avec un niveau.
        assert_eq!(
            e(Some(" opus "), Some(Tier::Light), "claude").as_deref(),
            Some("opus")
        );
        assert_eq!(e(None, Some(Tier::Light), "claude"), None);
        assert_eq!(e(Some("  "), None, "claude"), None);
    }

    #[test]
    fn effort_agy_par_defaut_configurable_et_valide() {
        let mut r = Routing::default();
        assert_eq!(r.effort("agy", Tier::Light).as_deref(), Some("low"));
        assert_eq!(r.effort("agy", Tier::Standard), None);
        assert_eq!(r.effort("agy", Tier::Heavy).as_deref(), Some("high"));
        assert_eq!(r.effort("claude", Tier::Light), None);
        // Aucun modèle par défaut : niveaux vides, suggestions seulement.
        assert_eq!(r.model("agy", Tier::Light), None);
        assert!(
            suggestions("agy")
                .iter()
                .all(|m| m.starts_with("gemini-4-"))
        );
        r.0.get_mut(AGY_EFFORT_ROW).unwrap().extend([
            ("heavy".into(), " XHigh ".into()),
            ("light".into(), "nimporte".into()),
        ]);
        r.normalize(&["agy", "claude"]);
        assert_eq!(r.effort("agy", Tier::Heavy).as_deref(), Some("xhigh"));
        assert_eq!(r.effort("agy", Tier::Light).as_deref(), Some("low"));
        // Sans agy parmi les CLI connues, la ligne disparaît.
        r.normalize(&["claude"]);
        assert!(!r.0.contains_key(AGY_EFFORT_ROW));
    }

    #[test]
    fn heavy_exige_une_raison() {
        assert_eq!(gate_heavy(Tier::Heavy, None), (Tier::Standard, true));
        assert_eq!(gate_heavy(Tier::Heavy, Some("  ")), (Tier::Standard, true));
        assert_eq!(gate_heavy(Tier::Heavy, Some("archi")), (Tier::Heavy, false));
        assert_eq!(gate_heavy(Tier::Light, None), (Tier::Light, false));
        assert_eq!(gate_heavy(Tier::Standard, None), (Tier::Standard, false));
    }
}
