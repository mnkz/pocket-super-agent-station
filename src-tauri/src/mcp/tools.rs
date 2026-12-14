//! Protocole MCP (JSON-RPC 2.0) et outils d'orchestration. Les outils
//! réutilisent `agents`, `terminal`, `git` et `profiles` sans dupliquer leur
//! logique ; un jeton ne voit que les agents de son projet.

use super::Grant;
use crate::agents::{self, Agent};
use crate::chat;
use crate::profiles::{self, Role};
use crate::routing;
use crate::terminal::{Status, Terminals};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Versions du protocole que la station sait parler, de la plus récente à la
/// plus ancienne. Le serveur est sans état : toute version est servie.
const VERSIONS: [&str; 5] = [
    "2026-07-28",
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
];
const DEFAULT_LINES: usize = 60;
const MAX_LINES: usize = 500;
const MAX_CHARS: usize = 20_000;
const MAX_TASK: usize = 20_000;
const MAX_REVIEW_COMMENTS: usize = 100;
const MAX_VERDICT_FAILURES: usize = 30;
const MAX_VERDICT_TEXT: usize = 1000;

/// Ce dont les outils ont besoin ; l'app et les tests fournissent chacun le leur.
pub trait Host: Send + Sync {
    fn db(&self) -> &Mutex<Connection>;
    fn terminals(&self) -> &Terminals;
    fn worktrees_root(&self) -> Result<PathBuf, String>;
    /// Démarre le terminal de l'agent avec `prompt` comme message initial.
    fn start_session(&self, agent: &Agent, prompt: Option<&str>) -> Result<u32, String>;
    /// Silence (ms) à partir duquel un agent est dit « waiting ».
    fn waiting_ms(&self) -> i64;
    /// Un message vient d'être ajouté au chat du projet (événement `chat-changed`).
    fn chat_changed(&self, project_id: i64);
    /// L'orchestrateur pose une question : alerte « attend ta réponse ».
    fn ask_alert(&self, msg: &chat::ChatMessage);
    /// Les commentaires de diff d'un agent ont changé (événement `diff-comments-changed`).
    fn comments_changed(&self, agent_id: i64);
    /// Le graphe de tâches du projet vient d'être alimenté par un plan : à
    /// rafraîchir ; en mode auto, les tâches prêtes sont lancées.
    fn plan_changed(&self, project_id: i64);
    /// Une recette vient d'être soumise ou son état a changé : événement, et
    /// démarrage du moteur si le run tourne.
    fn recipe_changed(&self, _project_id: i64) {}
    /// Fin de demande : retire les worktrees des agents terminés et fusionnés.
    fn cleanup_merged(&self, _project_id: i64) {}
}

fn rpc_error(id: &Value, code: i64, msg: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}})
}

fn rpc_result(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

/// Traite un message (ou un lot) JSON-RPC. None pour une notification : le
/// transport répond alors 202 sans corps.
pub fn handle(host: &dyn Host, grant: Grant, body: &str) -> Option<Value> {
    let msg: Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(_) => return Some(rpc_error(&Value::Null, -32700, "JSON invalide")),
    };
    if let Value::Array(items) = msg {
        let out: Vec<Value> = items
            .iter()
            .filter_map(|m| handle_one(host, grant, m))
            .collect();
        return (!out.is_empty()).then_some(Value::Array(out));
    }
    handle_one(host, grant, &msg)
}

fn handle_one(host: &dyn Host, grant: Grant, msg: &Value) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        // Une réponse du client : rien à faire.
        return None;
    };
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    Some(match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str);
            let version = asked
                .filter(|v| VERSIONS.contains(v))
                .unwrap_or(VERSIONS[1]);
            rpc_result(
                &id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "psas", "title": "Pocket Super Agent Station",
                        "version": env!("CARGO_PKG_VERSION")},
                    "instructions": "Orchestration d'agents de la station : spawn_agent crée un agent \
                        (worktree + terminal) avec une tâche, get_status et read_result suivent son avancement. \
                        list_profiles donne les profils avec une description : choisis le plus adapté à la tâche \
                        (par exemple un profil de recherche X et Reddit pour des avis ou des tendances)."
                }),
            )
        }
        "ping" => rpc_result(&id, json!({})),
        "tools/list" => {
            let role = grant_role(host, grant);
            let all = tool_defs();
            let tools: Vec<Value> = all
                .as_array()
                .into_iter()
                .flatten()
                .filter(|t| {
                    t.get("name").and_then(Value::as_str).is_some_and(|n| {
                        role_allows(role, n) && (!is_compact_tool(n) || compact_on(host))
                    })
                })
                .cloned()
                .collect();
            rpc_result(&id, json!({"tools": tools}))
        }
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(rpc_error(&id, -32602, "Paramètre `name` manquant"));
            };
            let role = grant_role(host, grant);
            if is_known_tool(name) && !role_allows(role, name) {
                return Some(rpc_error(
                    &id,
                    -32601,
                    &format!(
                        "Outil `{name}` refusé : le rôle {} n'y a pas droit",
                        role_str(role)
                    ),
                ));
            }
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match call_tool(host, grant, name, &args) {
                None => rpc_error(&id, -32602, &format!("Outil inconnu : {name}")),
                Some(Ok(v)) => rpc_result(
                    &id,
                    json!({"content": [{"type": "text", "text": v.to_string()}], "isError": false}),
                ),
                Some(Err(e)) => rpc_result(
                    &id,
                    json!({"content": [{"type": "text", "text": e}], "isError": true}),
                ),
            }
        }
        _ => rpc_error(&id, -32601, &format!("Méthode inconnue : {method}")),
    })
}

fn tool_defs() -> Value {
    let agent_id = json!({"type": "integer", "description": "Identifiant renvoyé par spawn_agent ou list_agents"});
    json!([
        {
            "name": "list_profiles",
            "description": "Liste les profils d'agents disponibles (nom, rôle, CLI, modèle).",
            "inputSchema": {"type": "object", "properties": {}}
        },
        {
            "name": "spawn_agent",
            "description": "Crée un agent dans un worktree isolé du projet, démarre son terminal et lui transmet la tâche comme premier message. Renvoie son agentId.",
            "inputSchema": {"type": "object", "properties": {
                "profile": {"type": "string", "description": "Nom (ou identifiant) d'un profil de list_profiles"},
                "task": {"type": "string", "description": "Brief de la tâche : objectif, fichiers, critère de fin, commande de vérification"},
                "name": {"type": "string", "description": "Nom de l'agent (par défaut : nom du profil)"},
                "reviewOf": {"type": "integer", "description": "Profil relecteur : identifiant de l'agent à relire (donné ensuite à submit_review)"},
                "tier": {"type": "string", "enum": ["light", "standard", "heavy"], "description": "Niveau de modèle, pour un profil dont le modèle est auto : light pour une tâche mécanique (renommer, formater, doc, import, test simple), heavy seulement pour de la conception/architecture ou un problème que standard a raté (exige `reason`, sinon ramené à standard). Absent : choisi d'après le texte de la tâche."},
                "reason": {"type": "string", "description": "Obligatoire avec tier=heavy : raison courte (une phrase)."},
                "taskId": {"type": "string", "description": "Identifiant d'une tâche du plan (submit_plan) que cet agent exécute : elle est marquée terminée ou en échec à la fin de l'agent. Ses dépendances doivent être terminées."}
            }, "required": ["profile", "task"]}
        },
        {
            "name": "list_agents",
            "description": "Liste les agents du projet avec leur état réel : state, outcome (running, waiting, done, stopped, failed), durationSecs (durée réelle depuis le démarrage, figée à la fin), startedAt et endedAt (ms epoch, null tant qu'il tourne).",
            "inputSchema": {"type": "object", "properties": {}}
        },
        {
            "name": "get_status",
            "description": "État réel d'un agent : state (running, waiting = silencieux, attend sans doute une réponse, exited), outcome (running, waiting, done, stopped, failed), code de sortie, durationSecs (durée réelle depuis le démarrage, figée à la fin), startedAt, endedAt (ms epoch, null tant qu'il tourne) et statistiques du diff.",
            "inputSchema": {"type": "object", "properties": {"agentId": agent_id}, "required": ["agentId"]}
        },
        {
            "name": "read_result",
            "description": "Dernières lignes du terminal de l'agent (sans codes ANSI, plafonnées) et statistiques du diff.",
            "inputSchema": {"type": "object", "properties": {
                "agentId": agent_id,
                "lines": {"type": "integer", "description": format!("Nombre de lignes (défaut {DEFAULT_LINES}, max {MAX_LINES})")}
            }, "required": ["agentId"]}
        },
        {
            "name": "send_input",
            "description": "Écrit du texte dans le terminal de l'agent (réponse à une question, consigne). Entrée est ajoutée sauf si enter vaut false.",
            "inputSchema": {"type": "object", "properties": {
                "agentId": agent_id,
                "text": {"type": "string"},
                "enter": {"type": "boolean", "description": "Valider par Entrée (défaut true)"}
            }, "required": ["agentId", "text"]}
        },
        {
            "name": "stop_agent",
            "description": "Arrête le terminal de l'agent ; son worktree et sa branche sont conservés pour relecture.",
            "inputSchema": {"type": "object", "properties": {"agentId": agent_id}, "required": ["agentId"]}
        },
        {
            "name": "post_message",
            "description": "Répond à l'utilisateur dans le chat de la station : réponse, compte rendu, avancement.",
            "inputSchema": {"type": "object", "properties": {
                "text": {"type": "string", "description": "Message court, en texte simple"},
                "final": {"type": "boolean", "description": "Orchestrateur : vrai pour le bilan de fin de demande (le chat affiche alors la carte « Demande terminée »)"},
                "options": {"type": "array", "minItems": 2, "maxItems": 4, "items": {"type": "string"}, "description": "Avec final : 2 à 4 réponses courtes si le bilan propose une suite (fusion, APK, déploiement…) ; la carte « Demande terminée » les montre en boutons (optionnel)"},
                "key": {"type": "string", "description": "Avec final et options : identifiant stable d'une décision récurrente (merge…) ; ajoute « Oui, toujours », et si déjà choisi pour ce projet la réponse est « oui (règle du projet) » sans boutons (optionnel)"},
                "open": {"type": "string", "description": "Fichier à montrer à l'utilisateur (.html, image, pdf, md…), chemin dans le projet ou dans le worktree de l'agent : le chat affiche un bouton « Ouvrir ». Préfère-le à un chemin écrit dans le texte."}
            }, "required": ["text"]}
        },
        {
            "name": "propose_lesson",
            "description": "Propose une règle utile pour ce projet (convention, piège, commande à lancer). L'utilisateur l'accepte, la modifie ou la rejette ; une règle acceptée rejoint les règles du projet.",
            "inputSchema": {"type": "object", "properties": {
                "text": {"type": "string", "description": "La règle, en une phrase courte et impérative"},
                "reason": {"type": "string", "description": "Pourquoi (optionnel)"}
            }, "required": ["text"]}
        },
        {
            "name": "ask_user",
            "description": "Pose une question à l'utilisateur : message mis en évidence dans le chat et alerte « attend ta réponse ». La réponse arrive comme un nouveau message dans ton terminal.",
            "inputSchema": {"type": "object", "properties": {
                "question": {"type": "string", "description": "Question précise, idéalement avec des choix"},
                "options": {"type": "array", "maxItems": 3, "items": {"type": "string"}, "description": "Réponses courtes proposées (3 au plus, 24 caractères) : l'utilisateur peut répondre d'un clic, même depuis la notification Windows (optionnel)"},
                "key": {"type": "string", "description": "Identifiant stable d'une décision récurrente (git.push, git.commit, merge) : le chat propose « Oui, toujours » ; si l'utilisateur l'a déjà choisi pour ce projet, l'outil répond tout de suite « oui (règle du projet) » sans rien afficher (optionnel)"}
            }, "required": ["question"]}
        },
        {
            "name": "submit_plan",
            "description": "Soumet ton plan au graphe de tâches du projet (visible dans l'interface) : à utiliser dès qu'il y a 2 livrables indépendants ou plus. Valide les identifiants, dépendances et cycles. Mode auto du projet : les tâches prêtes sont lancées par la station. Sinon lance-les toi-même avec spawn_agent en citant taskId.",
            "inputSchema": {"type": "object", "properties": {
                "tasks": {"type": "array", "maxItems": crate::taskgraph::MAX_PLAN_TASKS, "items": {"type": "object", "properties": {
                    "id": {"type": "string", "description": "Identifiant court et unique (T1, T2…)"},
                    "title": {"type": "string", "description": "Titre court"},
                    "brief": {"type": "string", "description": "Brief : objectif, fichiers, critère de fin, commande de vérification"},
                    "deps": {"type": "array", "items": {"type": "string"}, "description": "Identifiants des tâches à terminer d'abord"},
                    "tier": {"type": "string", "enum": ["light", "standard", "heavy"]},
                    "reason": {"type": "string", "description": "Obligatoire avec tier=heavy (une phrase), sinon ramené à standard"},
                    "role": {"type": "string", "enum": ["dev", "reviewer", "tester", "researcher", "designer"], "description": "Rôle de l'agent (défaut dev)"},
                    "profile": {"type": "string", "description": "Nom d'un profil de list_profiles (remplace role)"}
                }, "required": ["id", "title", "brief"]}},
                "replace": {"type": "boolean", "description": "Remplace un plan existant (défaut false)"}
            }, "required": ["tasks"]}
        },
        {
            "name": "submit_recipe",
            "description": "Soumet une recette : un plan JSON que la station exécute seule, sans toi (étapes agent, check, review, test, merge). Elle relance un agent dont le check échoue, renvoie les remarques du relecteur à l'auteur et fusionne. Tu n'es réveillé qu'en cas d'échec définitif, de budget atteint ou à la fin (bilan). Vérifie d'abord list_recipes. Réponse : runId et status (proposed = attend la validation de l'utilisateur dans l'app, running = lancée).",
            "inputSchema": {"type": "object", "properties": {
                "recipe": {"type": "object", "description": "{name, budgetUsd?, steps:[{id, kind: agent|check|review|test|merge, title?, brief (agent, test), profile?, tier? (light|standard|heavy ; heavy exige reason, sinon standard), reason?, check? (commande après l'agent, une ligne ≤300 car.), retries? (0-3, défaut 1), run (kind check), of (review/check: un id ; merge: liste d'ids d'étapes agent), deps:[ids]}]}, 30 étapes max"},
                "saved": {"type": "string", "description": "Nom d'une recette de list_recipes à rejouer telle quelle (à la place de recipe)"}
            }}
        },
        {
            "name": "list_recipes",
            "description": "Liste les recettes enregistrées par l'utilisateur (nom et étapes en résumé). À consulter avant d'en écrire une : rejoue-la avec submit_recipe(saved=nom).",
            "inputSchema": {"type": "object", "properties": {}}
        },
        {
            "name": "recipe_status",
            "description": "État d'une recette soumise : statut du run, coût dépensé, et pour chaque étape statut, essais, coût, dernière ligne de sortie.",
            "inputSchema": {"type": "object", "properties": {
                "runId": {"type": "integer", "description": "Identifiant renvoyé par submit_recipe"}
            }, "required": ["runId"]}
        },
        {
            "name": "task_done",
            "description": "Signale que ta tâche est terminée : la station traite ta fin de session (suite du graphe, revue, comparaison) puis ferme ton terminal. À appeler en dernier, une seule fois.",
            "inputSchema": {"type": "object", "properties": {}}
        },
        {
            "name": "submit_review",
            "description": "Relecteur : dépose tes remarques sur le travail de l'agent relu. Elles deviennent des commentaires sur son diff, visibles par l'utilisateur. Un seul appel avec toutes les remarques.",
            "inputSchema": {"type": "object", "properties": {
                "agentId": {"type": "integer", "description": "Identifiant de l'agent relu, donné dans ton brief"},
                "comments": {"type": "array", "maxItems": MAX_REVIEW_COMMENTS, "items": {"type": "object", "properties": {
                    "file": {"type": "string", "description": "Chemin du fichier, relatif à la racine du dépôt"},
                    "line": {"type": "integer", "description": "Numéro de ligne dans la nouvelle version du fichier (à partir de 1)"},
                    "text": {"type": "string", "description": "La remarque, courte et précise"},
                    "severity": {"type": "string", "enum": ["blocking", "important", "minor"], "description": "Gravité (défaut minor)"}
                }, "required": ["file", "line", "text"]}}
            }, "required": ["agentId", "comments"]}
        },
        {
            "name": "submit_verdict",
            "description": "Testeur : rends ton verdict final (obligatoire, une fois, en dernier). pass=true seulement si tout passe ; sinon failures liste chaque échec.",
            "inputSchema": {"type": "object", "properties": {
                "pass": {"type": "boolean", "description": "Vrai si tout passe"},
                "summary": {"type": "string", "description": "Bilan en une ou deux phrases"},
                "failures": {"type": "array", "maxItems": MAX_VERDICT_FAILURES, "items": {"type": "string"}, "description": "Un échec par entrée : commande, sortie utile, cause probable"}
            }, "required": ["pass", "summary"]}
        },
        {
            "name": "read_review",
            "description": "Orchestrateur : lit les remarques non envoyées déposées par le relecteur sur le diff d'un agent (fichier, ligne, gravité, texte), format compact. À appeler quand un relecteur a fini.",
            "inputSchema": {"type": "object", "properties": {"agentId": {"type": "integer", "description": "Identifiant de l'agent relu (l'auteur du diff)"}}, "required": ["agentId"]}
        },
        {
            "name": "send_review",
            "description": "Orchestrateur : envoie les remarques de relecture à l'agent auteur (dans son terminal s'il tourne, sinon il est relancé dans son worktree avec les remarques) : pas de nouveau dev à lancer. Les remarques envoyées sont marquées comme telles.",
            "inputSchema": {"type": "object", "properties": {
                "agentId": {"type": "integer", "description": "Identifiant de l'agent relu (l'auteur du diff)"},
                "ids": {"type": "array", "items": {"type": "integer"}, "description": "Identifiants de remarques (de read_review) à envoyer ; absent : toutes"}
            }, "required": ["agentId"]}
        },
        {
            "name": "spec_template",
            "description": "Mode « Spec d'abord » : gabarit Markdown (format Spec Kit) du document à rédiger : spec, plan ou tasks.",
            "inputSchema": {"type": "object", "properties": {
                "stage": {"type": "string", "enum": ["spec", "plan", "tasks"]}
            }, "required": ["stage"]}
        },
        {
            "name": "submit_spec",
            "description": "Mode « Spec d'abord » : dépose spec.md, plan.md ou tasks.md. La station l'écrit dans specs/NNN-nom/ de ton worktree, le commite et l'affiche à l'utilisateur, qui le valide ou demande des changements (sa décision arrive dans ton terminal). Une étape à la fois : spec, puis plan, puis tasks.",
            "inputSchema": {"type": "object", "properties": {
                "stage": {"type": "string", "enum": ["spec", "plan", "tasks"]},
                "title": {"type": "string", "description": "Titre court de la fonctionnalité (obligatoire pour la spec)"},
                "content": {"type": "string", "description": "Document Markdown complet"}
            }, "required": ["stage", "content"]}
        },
        {
            "name": "search_output",
            "description": "Cherche dans une sortie gardée par le compacteur (id donné dans le résumé « sortie compactée »; mots-clés, plein texte) ou lit des lignes (`from`, `to`). Renvoie des extraits numérotés.",
            "inputSchema": {"type": "object", "properties": {
                "id": {"type": "integer", "description": "id lu dans le résumé « sortie compactée » (`id=N`)"},
                "query": {"type": "string", "description": "Mots à chercher"},
                "limit": {"type": "integer", "description": "Nombre d'extraits (défaut 8, max 30)"},
                "from": {"type": "integer", "description": "Première ligne à lire (sans query)"},
                "to": {"type": "integer", "description": "Dernière ligne à lire (200 lignes au plus)"}
            }, "required": ["id"]}
        },
        {
            "name": "read_compact",
            "description": "Lit un gros fichier de ton dossier de travail : plan (fonctions, types, titres) plus les extraits demandés (`ranges`, `query`). Un petit fichier est renvoyé en entier.",
            "inputSchema": {"type": "object", "properties": {
                "path": {"type": "string", "description": "Chemin relatif à ton dossier de travail"},
                "ranges": {"type": "array", "items": {"type": "array", "items": {"type": "integer"}, "minItems": 2, "maxItems": 2}, "description": "Plages de lignes [[début, fin]]"},
                "query": {"type": "string", "description": "Texte à retrouver (lignes qui le contiennent)"}
            }, "required": ["path"]}
        }
    ])
}

type ToolResult = Result<Value, String>;

fn call_tool(host: &dyn Host, grant: Grant, name: &str, args: &Value) -> Option<ToolResult> {
    Some(match name {
        "list_profiles" => list_profiles(host),
        "spawn_agent" => spawn_agent(host, grant, args),
        "list_agents" => list_agents(host, grant),
        "get_status" => get_status(host, grant, args),
        "read_result" => read_result(host, grant, args),
        "send_input" => send_input(host, grant, args),
        "stop_agent" => stop_agent(host, grant, args),
        "post_message" => post_message(host, grant, args),
        "ask_user" => ask_user(host, grant, args),
        "propose_lesson" => propose_lesson(host, grant, args),
        "submit_review" => submit_review(host, grant, args),
        "submit_verdict" => submit_verdict(host, grant, args),
        "read_review" => read_review(host, grant, args),
        "send_review" => send_review(host, grant, args),
        "task_done" => task_done(host, grant),
        "submit_plan" => submit_plan(host, grant, args),
        "submit_recipe" => submit_recipe(host, grant, args),
        "list_recipes" => list_recipes(host),
        "recipe_status" => recipe_status(host, grant, args),
        "spec_template" => spec_template(args),
        "submit_spec" => submit_spec(host, grant, args),
        "search_output" | "read_compact" => compact_tool(host, grant, name, args),
        _ => return None,
    })
}

const ALL_TOOLS: [&str; 23] = [
    "submit_recipe",
    "list_recipes",
    "recipe_status",
    "read_review",
    "send_review",
    "spec_template",
    "submit_spec",
    "list_profiles",
    "spawn_agent",
    "list_agents",
    "get_status",
    "read_result",
    "send_input",
    "stop_agent",
    "post_message",
    "ask_user",
    "propose_lesson",
    "submit_review",
    "submit_verdict",
    "task_done",
    "submit_plan",
    "search_output",
    "read_compact",
];

/// Outils du compacteur de sorties (listés seulement si le réglage est actif).
fn is_compact_tool(name: &str) -> bool {
    matches!(name, "search_output" | "read_compact")
}

fn compact_on(host: &dyn Host) -> bool {
    lock(host).is_ok_and(|c| crate::compact::enabled(&c))
}

fn is_known_tool(name: &str) -> bool {
    ALL_TOOLS.contains(&name)
}

/// Liste blanche d'outils par rôle : l'orchestrateur a tout, le relecteur et
/// le testeur lisent et rendent compte, dev et custom parlent seulement.
fn role_allows(role: Role, tool: &str) -> bool {
    match role {
        // Le verdict est celui du testeur : l'orchestrateur ne le rend pas.
        Role::Orchestrator => is_known_tool(tool) && tool != "submit_verdict",
        Role::Tester if tool == "submit_verdict" => true,
        Role::Reviewer | Role::Tester => matches!(
            tool,
            "search_output"
                | "read_compact"
                | "submit_review"
                | "task_done"
                | "post_message"
                | "ask_user"
                | "propose_lesson"
                | "get_status"
                | "read_result"
        ),
        Role::Dev | Role::Researcher | Role::Designer | Role::Custom => matches!(
            tool,
            "post_message"
                | "ask_user"
                | "propose_lesson"
                | "task_done"
                | "search_output"
                | "read_compact"
        ),
    }
}

/// Rôle de l'agent qui porte le jeton ; sans profil lisible : le plus restreint (dev).
fn grant_role(host: &dyn Host, grant: Grant) -> Role {
    let Ok(conn) = lock(host) else {
        return Role::Dev;
    };
    agents::get(&conn, grant.agent_id)
        .ok()
        .and_then(|a| a.profile_id)
        .and_then(|pid| profiles::get(&conn, pid).ok().flatten())
        .map_or(Role::Dev, |p| p.role)
}

fn lock(host: &dyn Host) -> Result<std::sync::MutexGuard<'_, Connection>, String> {
    host.db().lock().map_err(|e| e.to_string())
}

fn role_str(r: Role) -> &'static str {
    match r {
        Role::Orchestrator => "orchestrator",
        Role::Dev => "dev",
        Role::Reviewer => "reviewer",
        Role::Tester => "tester",
        Role::Researcher => "researcher",
        Role::Designer => "designer",
        Role::Custom => "custom",
    }
}

/// `search_output`, `read_compact` : limités au dossier et aux sorties de l'agent appelant ; base de sorties sous le
/// dossier de données de l'app (jamais la base de l'utilisateur).
fn compact_tool(host: &dyn Host, grant: Grant, name: &str, args: &Value) -> ToolResult {
    let (enabled, threshold, agent) = {
        let conn = lock(host)?;
        (
            crate::compact::enabled(&conn),
            crate::compact::configured_threshold(&conn),
            agents::get(&conn, grant.agent_id)?,
        )
    };
    if !enabled {
        return Err("Compacteur de sorties désactivé dans les réglages".into());
    }
    let root = host.worktrees_root()?;
    let data = root.parent().unwrap_or(&root).to_path_buf();
    let dir = Path::new(&agent.worktree_path);
    if !dir.is_dir() {
        return Err("Dossier de l'agent introuvable".into());
    }
    let open = || crate::compact::Store::open(&crate::compact::db_path(&data));
    match name {
        "search_output" => crate::compact::tool_search_output(&open()?, agent.id, args),
        _ => crate::compact::tool_read_compact(dir, threshold, args),
    }
}

/// Description d'une ligne d'un profil : la première ligne de ses consignes.
fn profile_description(instructions: &str) -> String {
    let line = instructions.lines().map(str::trim).find(|l| !l.is_empty());
    line.unwrap_or_default().chars().take(160).collect()
}

fn list_profiles(host: &dyn Host) -> ToolResult {
    let list = profiles::list(&*lock(host)?)?;
    Ok(json!(
        list.iter()
            .map(|p| json!({
                "id": p.id, "name": p.name, "role": role_str(p.role),
                "cli": p.cli_id, "model": p.model,
                "description": profile_description(&p.instructions),
            }))
            .collect::<Vec<_>>()
    ))
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("Paramètre `{key}` manquant (texte attendu)"))
}

fn agent_id_arg(args: &Value) -> Result<i64, String> {
    args.get("agentId")
        .and_then(Value::as_i64)
        .ok_or_else(|| "Paramètre `agentId` manquant (entier attendu)".to_string())
}

/// Agent du projet du jeton ; un agent d'un autre projet est « introuvable ».
fn owned(host: &dyn Host, grant: Grant, id: i64) -> Result<Agent, String> {
    let conn = lock(host)?;
    agents::get(&conn, id)
        .ok()
        .filter(|a| a.project_id == grant.project_id)
        .ok_or_else(|| "Agent introuvable".to_string())
}

fn spawn_agent(host: &dyn Host, grant: Grant, args: &Value) -> ToolResult {
    let wanted = match args.get("profile") {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return Err("Paramètre `profile` manquant".into()),
    };
    let task = str_arg(args, "task")?.trim();
    if task.is_empty() {
        return Err("La tâche est vide".into());
    }
    if task.chars().count() > MAX_TASK {
        return Err(format!("Tâche trop longue (max {MAX_TASK} caractères)"));
    }
    let profile = {
        let all = profiles::list(&*lock(host)?)?;
        let found = all
            .iter()
            .find(|p| p.id.to_string() == wanted || p.name.eq_ignore_ascii_case(&wanted))
            .cloned();
        found.ok_or_else(|| {
            let names: Vec<&str> = all.iter().map(|p| p.name.as_str()).collect();
            format!(
                "Profil inconnu : {wanted}. Disponibles : {}",
                names.join(", ")
            )
        })?
    };
    if profile.role == Role::Orchestrator {
        return Err("Un orchestrateur ne peut pas lancer un autre orchestrateur".into());
    }
    let name = args
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or(&profile.name);
    let explicit = match args.get("tier") {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) => Some(routing::Tier::parse(t).ok_or_else(|| {
            format!("Paramètre `tier` invalide : {t} (light, standard ou heavy)")
        })?),
        Some(_) => return Err("Paramètre `tier` invalide (texte attendu)".into()),
    };
    // heavy exige une raison courte ; sans elle, standard.
    let (explicit, tier_note) = match explicit {
        Some(t) => {
            let (t, downgraded) =
                routing::gate_heavy(t, args.get("reason").and_then(Value::as_str));
            (Some(t), downgraded.then_some(routing::HEAVY_NOTE))
        }
        None => (None, None),
    };
    let review_of = match args.get("reviewOf") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let id = v
                .as_i64()
                .ok_or("Paramètre `reviewOf` invalide (entier attendu)")?;
            Some(owned(host, grant, id)?.id)
        }
    };
    let task_ext = match args.get("taskId") {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) if !t.trim().is_empty() => Some(t.trim().to_string()),
        Some(_) => return Err("Paramètre `taskId` invalide (texte attendu)".into()),
    };
    if let Some(ext) = &task_ext {
        // Vérifie avant de créer quoi que ce soit (worktree, branche).
        let conn = lock(host)?;
        let tasks = crate::taskgraph::list(&conn, grant.project_id)?;
        let t = tasks
            .iter()
            .find(|t| &t.ext_id == ext)
            .ok_or_else(|| format!("Tâche inconnue : {ext}"))?;
        if !crate::taskgraph::ready_ids(&tasks).contains(&t.id) {
            return Err(format!(
                "La tâche {ext} n'est pas prête (état {}, dépendances : {})",
                t.status,
                t.deps.join(", ")
            ));
        }
    }
    let root = host.worktrees_root()?;
    let mut agent = agents::create_child(
        host.db(),
        &root,
        grant.project_id,
        name,
        Some(&profile.cli_id),
        Some(profile.id),
        grant.agent_id,
    )?;
    // Profil en `auto` : niveau explicite, sinon classé d'après la tâche.
    if routing::is_auto(profile.model.as_deref()) {
        let tier = routing::pick_tier(explicit, task);
        let tier = crate::visual_quality::tier_for(
            &*lock(host)?,
            grant.project_id,
            profile.role,
            tier,
            task,
        );
        if let Err(e) = agents::set_tier(&*lock(host)?, &mut agent, tier) {
            let _ = agents::remove(host.db(), agent.id, true);
            return Err(e);
        }
    }
    if let Some(author) = review_of
        && profile.role == Role::Reviewer
        && let Err(e) = agents::set_review_of(&*lock(host)?, &mut agent, author)
    {
        let _ = agents::remove(host.db(), agent.id, true);
        return Err(e);
    }
    // Lancé par l'orchestrateur : fermé à `task_done`.
    host.terminals().mark_auto(agent.id);
    let claimed = match &task_ext {
        Some(ext) => {
            match crate::taskgraph::claim(&*lock(host)?, grant.project_id, ext, agent.id) {
                Ok(id) => Some(id),
                Err(e) => {
                    let _ = agents::remove(host.db(), agent.id, true);
                    return Err(e);
                }
            }
        }
        None => None,
    };
    // Relecteur d'une spec en cours : critères de succès à vérifier.
    let brief = if profile.role == Role::Reviewer {
        format!(
            "{task}{}",
            crate::spec::review_addendum(&*lock(host)?, grant.project_id)
        )
    } else {
        task.to_string()
    };
    match host.start_session(&agent, Some(&brief)) {
        Ok(session) => {
            let meta = chat::agent_started_meta(&agent.name, &profile.name);
            if chat::add(
                &*lock(host)?,
                grant.project_id,
                chat::ROLE_EVENT,
                &agent.name,
                Some(agent.id),
                chat::KIND_STARTED,
                Some(&meta),
            )
            .is_ok()
            {
                host.chat_changed(grant.project_id);
            }
            if claimed.is_some() {
                host.plan_changed(grant.project_id);
            }
            Ok(json!({
            "agentId": agent.id, "sessionId": session, "name": agent.name,
            "profile": profile.name, "cli": profile.cli_id, "branch": agent.branch,
            "tier": agent.tier, "taskId": task_ext, "tierNote": tier_note,
            }))
        }
        Err(e) => {
            if let (Some(id), Ok(conn)) = (claimed, lock(host)) {
                crate::taskgraph::unclaim(&conn, id);
            }
            let _ = agents::remove(host.db(), agent.id, true);
            Err(format!("Démarrage de l'agent impossible : {e}"))
        }
    }
}

/// (état, code de sortie, durée en secondes) d'après la session de l'agent.
fn state_of(host: &dyn Host, agent: &Agent) -> (&'static str, Option<u32>, Option<u64>) {
    let Some(s) = host.terminals().session_for_agent(agent.id) else {
        return ("none", None, None);
    };
    let now_s = crate::usage::ingest::now_ms().max(0) as u64 / 1000;
    match s.status {
        Status::Running => {
            let idle = host
                .terminals()
                .idle_ms(s.session_id, crate::usage::ingest::now_ms());
            let waiting = idle.is_some_and(|i| i >= host.waiting_ms());
            (
                if waiting { "waiting" } else { "running" },
                None,
                Some(now_s.saturating_sub(s.started_at)),
            )
        }
        Status::Exited => (
            "exited",
            s.exit_code,
            Some(s.ended_at.unwrap_or(now_s).saturating_sub(s.started_at)),
        ),
    }
}

/// État réel d'un agent d'après sa session : état, issue, durée écoulée (figée
/// à la fin), heures de début et de fin. Sans session (app redémarrée), l'état
/// enregistré en base et l'heure de création.
fn live_json(host: &dyn Host, agent: &Agent) -> Value {
    let (state, code, secs) = state_of(host, agent);
    let session = host.terminals().session_for_agent(agent.id);
    let outcome = match (state, &session) {
        ("exited", Some(s)) => chat::end_kind(code, s.stopped),
        ("none", _) => "none",
        (st, _) => st,
    };
    let started = session
        .as_ref()
        .map(|s| s.started_at as i64 * 1000)
        .unwrap_or(agent.created_at * 1000);
    let ended = session
        .as_ref()
        .filter(|s| s.status == Status::Exited)
        .and_then(|s| s.ended_at)
        .map(|t| t as i64 * 1000);
    json!({
        "state": state, "outcome": outcome, "exitCode": code,
        "durationSecs": secs, "elapsed": secs.map(chat::fmt_duration),
        "startedAt": started, "endedAt": ended,
        "sessionState": agent.session_state,
    })
}

fn merge(mut base: Value, extra: Value) -> Value {
    if let (Some(b), Value::Object(e)) = (base.as_object_mut(), extra) {
        b.extend(e);
    }
    base
}

fn diff_of(agent: &Agent) -> Value {
    crate::git::diff_stats(Path::new(&agent.worktree_path), agent.diff_base())
        .map(|d| json!({"filesChanged": d.files_changed, "insertions": d.insertions, "deletions": d.deletions}))
        .unwrap_or(Value::Null)
}

fn list_agents(host: &dyn Host, grant: Grant) -> ToolResult {
    let (list, profs) = {
        let conn = lock(host)?;
        (
            agents::list(&conn, grant.project_id)?,
            profiles::list(&conn)?,
        )
    };
    Ok(json!(
        list.iter()
            .map(|a| {
                let profile = profs.iter().find(|p| Some(p.id) == a.profile_id);
                merge(
                    live_json(host, a),
                    json!({
                        "agentId": a.id, "name": a.name,
                        "profile": profile.map(|p| p.name.clone()),
                        "role": profile.map(|p| role_str(p.role)),
                        "cli": a.cli_id, "branch": a.branch,
                        "parentAgentId": a.parent_agent_id,
                        "you": a.id == grant.agent_id,
                    }),
                )
            })
            .collect::<Vec<_>>()
    ))
}

fn get_status(host: &dyn Host, grant: Grant, args: &Value) -> ToolResult {
    let agent = owned(host, grant, agent_id_arg(args)?)?;
    Ok(merge(
        live_json(host, &agent),
        json!({"agentId": agent.id, "name": agent.name, "diff": diff_of(&agent)}),
    ))
}

/// Retire les séquences d'échappement ANSI (CSI, OSC, autres ESC) et les
/// caractères de contrôle, en gardant les retours à la ligne et tabulations.
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\u{1b}' => match it.next() {
                Some('[') => {
                    // CSI : paramètres puis un octet final 0x40-0x7E.
                    for n in it.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&n) {
                            break;
                        }
                    }
                }
                Some(']' | 'P' | '^' | '_') => {
                    // OSC et chaînes de contrôle : jusqu'à BEL ou ESC \.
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
                // ESC ( B et assimilés : un octet d'intermédiaire puis le final.
                Some('(' | ')' | '*' | '+' | '#' | '%') => {
                    it.next();
                }
                _ => {}
            },
            '\n' | '\t' | '\r' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Dernières lignes lisibles : `\r` seul = la ligne est réécrite (on garde la
/// dernière version), lignes vides finales retirées, plafond en caractères.
pub fn tail_lines(raw: &str, lines: usize) -> String {
    let clean = strip_ansi(raw);
    let mut v: Vec<String> = clean
        .split('\n')
        .map(|l| {
            l.rsplit('\r')
                .find(|p| !p.trim().is_empty())
                .unwrap_or("")
                .trim_end()
                .to_string()
        })
        .collect();
    while v.last().is_some_and(|l| l.is_empty()) {
        v.pop();
    }
    let from = v.len().saturating_sub(lines);
    let text = v[from..].join("\n");
    let n = text.chars().count();
    if n > MAX_CHARS {
        text.chars().skip(n - MAX_CHARS).collect()
    } else {
        text
    }
}

fn read_result(host: &dyn Host, grant: Grant, args: &Value) -> ToolResult {
    let agent = owned(host, grant, agent_id_arg(args)?)?;
    let lines = args
        .get("lines")
        .and_then(Value::as_u64)
        .map_or(DEFAULT_LINES, |n| (n as usize).clamp(1, MAX_LINES));
    let (state, code, _) = state_of(host, &agent);
    let output = host
        .terminals()
        .session_for_agent(agent.id)
        .and_then(|s| host.terminals().buffer(s.session_id))
        .map(|raw| tail_lines(&raw, lines))
        .unwrap_or_default();
    Ok(json!({
        "agentId": agent.id, "state": state, "exitCode": code,
        "output": output, "diff": diff_of(&agent),
    }))
}

fn send_input(host: &dyn Host, grant: Grant, args: &Value) -> ToolResult {
    let agent = owned(host, grant, agent_id_arg(args)?)?;
    let text = str_arg(args, "text")?;
    let enter = args.get("enter").and_then(Value::as_bool).unwrap_or(true);
    let session = host
        .terminals()
        .session_for_agent(agent.id)
        .filter(|s| s.status == Status::Running)
        .ok_or("L'agent n'a pas de terminal en cours")?;
    if enter {
        host.terminals().submit_line(session.session_id, text)?;
    } else {
        host.terminals().write(session.session_id, text)?;
    }
    Ok(json!({"sent": true}))
}

fn stop_agent(host: &dyn Host, grant: Grant, args: &Value) -> ToolResult {
    let agent = owned(host, grant, agent_id_arg(args)?)?;
    if agent.id == grant.agent_id {
        return Err("Un orchestrateur ne peut pas s'arrêter lui-même".into());
    }
    let session = host
        .terminals()
        .session_for_agent(agent.id)
        .filter(|s| s.status == Status::Running);
    match session {
        Some(s) => {
            host.terminals().kill(s.session_id)?;
            Ok(json!({"stopped": true}))
        }
        None => Ok(json!({"stopped": false, "reason": "déjà arrêté"})),
    }
}

/// Ajoute un message de l'orchestrateur au chat du projet du jeton.
fn chat_post(
    host: &dyn Host,
    grant: Grant,
    text: &str,
    kind: &str,
    meta: Option<&Value>,
) -> Result<chat::ChatMessage, String> {
    let text = chat::clean_text(text)?;
    let msg = chat::add(
        &*lock(host)?,
        grant.project_id,
        chat::ROLE_ORCHESTRATOR,
        &text,
        Some(grant.agent_id),
        kind,
        meta,
    )?;
    host.chat_changed(grant.project_id);
    Ok(msg)
}

fn post_message(host: &dyn Host, grant: Grant, args: &Value) -> ToolResult {
    // `open` : fichier du projet ou du worktree, validé ici puis à chaque clic.
    let mut meta = match args.get("open") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) if raw.trim().is_empty() => None,
        Some(Value::String(raw)) => {
            let path = chat::resolve_open(&*lock(host)?, grant.project_id, grant.agent_id, raw)?;
            Some(json!({ "open": path }))
        }
        Some(_) => return Err("Paramètre `open` invalide (texte attendu)".into()),
    };
    let asked_final = args.get("final").and_then(Value::as_bool) == Some(true);
    // `final` (bilan de fin de demande) est réservé à l'orchestrateur.
    let is_final = asked_final && grant_role(host, grant) == Role::Orchestrator;
    let options = parse_options(args);
    let key = args
        .get("key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|k| chat::valid_key(k));
    let mut auto = false;
    if is_final {
        // Choix du bilan : mêmes règles que `ask_user` (2 à 4 libellés).
        if !options.is_empty() && options.len() < 2 {
            return Err("`options` : 2 à 4 libellés courts (ou aucun)".into());
        }
        // Règle « toujours » déjà prise : pas de boutons, réponse automatique « oui ».
        let key = match key {
            Some(k) if crate::vault::always_has(&*lock(host)?, grant.project_id, k) => {
                auto = true;
                None
            }
            k => k,
        };
        let choices = if auto {
            None
        } else {
            choices_meta(&options, key)
        };
        let m = meta.get_or_insert_with(|| json!({}));
        if let Some(o) = m.as_object_mut() {
            o.insert("final".into(), json!(true));
            if let Some(Value::Object(c)) = choices {
                o.extend(c);
            }
        }
    }
    let msg = chat_post(host, grant, str_arg(args, "text")?, "", meta.as_ref())?;
    if is_final {
        host.cleanup_merged(grant.project_id);
    }
    let mut out = json!({"posted": true, "messageId": msg.id});
    if asked_final && !is_final {
        out["note"] = json!(
            "`final` ignoré : réservé à l'orchestrateur ; ton message est posté normalement."
        );
    } else if auto {
        out["auto"] = json!(true);
        out["answer"] = json!("oui (règle du projet)");
        out["note"] =
            json!("Règle « toujours » du projet : considère que l'utilisateur a répondu oui.");
    } else if !options.is_empty() && !is_final {
        out["note"] = json!("`options` ignorées : réservées au bilan `final`.");
    }
    Ok(out)
}

fn propose_lesson(host: &dyn Host, grant: Grant, args: &Value) -> ToolResult {
    let text = str_arg(args, "text")?;
    let reason = args.get("reason").and_then(Value::as_str);
    let lesson = crate::lessons::propose(
        &*lock(host)?,
        grant.project_id,
        Some(grant.agent_id),
        text,
        reason,
    )?;
    host.chat_changed(grant.project_id);
    Ok(json!({
        "proposed": true, "lessonId": lesson.id, "status": lesson.status,
        "note": "L'utilisateur décidera d'accepter, de modifier ou de rejeter cette règle."
    }))
}

/// Libellés de réponse proposés (`options`) : nettoyés, vides écartés, 4 au plus.
fn parse_options(args: &Value) -> Vec<String> {
    args.get("options")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .take(crate::toast::MAX_BUTTONS + 1)
                .collect()
        })
        .unwrap_or_default()
}

/// Meta d'un message à choix (`ask` ou bilan final) : `options` et `key` éventuelle.
fn choices_meta(options: &[String], key: Option<&str>) -> Option<Value> {
    (!options.is_empty() || key.is_some()).then(|| {
        let mut m = json!({ "options": options });
        if let (Some(k), Some(o)) = (key, m.as_object_mut()) {
            o.insert("key".into(), json!(k));
        }
        m
    })
}

fn ask_user(host: &dyn Host, grant: Grant, args: &Value) -> ToolResult {
    let key = args
        .get("key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|k| chat::valid_key(k));
    // Décision « toujours » déjà prise pour ce projet : réponse immédiate, sans
    // question affichée ni attente ; une ligne discrète reste dans le chat.
    if let Some(key) = key
        && crate::vault::always_has(&*lock(host)?, grant.project_id, key)
    {
        let name = agents::get(&*lock(host)?, grant.agent_id)
            .map(|a| a.name)
            .unwrap_or_default();
        let meta = json!({"key": key, "name": name});
        chat::add(
            &*lock(host)?,
            grant.project_id,
            chat::ROLE_EVENT,
            key,
            Some(grant.agent_id),
            chat::KIND_AUTO,
            Some(&meta),
        )?;
        host.chat_changed(grant.project_id);
        return Ok(json!({
            "asked": false, "auto": true, "answer": "oui (règle du projet)",
            "note": "Règle « toujours » du projet : considère que l'utilisateur a répondu oui."
        }));
    }
    // Réponses courtes proposées (3 au plus) : boutons de la notification.
    let options = parse_options(args);
    let meta = choices_meta(&options, key);
    let msg = chat_post(
        host,
        grant,
        str_arg(args, "question")?,
        chat::KIND_ASK,
        meta.as_ref(),
    )?;
    host.ask_alert(&msg);
    Ok(json!({
        "asked": true, "messageId": msg.id,
        "note": "La réponse de l'utilisateur arrivera comme un nouveau message dans ton terminal."
    }))
}

/// `submit_recipe` : la recette est validée et enregistrée (`proposed`, ou
/// `running` si l'autonomie du projet est « Autonome »).
fn submit_recipe(host: &dyn Host, grant: Grant, args: &Value) -> ToolResult {
    let recipe = args.get("recipe").filter(|v| !v.is_null());
    let saved = args.get("saved").and_then(Value::as_str);
    let done = crate::recipes::submit(
        &*lock(host)?,
        grant.project_id,
        Some(grant.agent_id),
        recipe,
        saved,
    )?;
    host.recipe_changed(grant.project_id);
    Ok(json!({
        "runId": done.run_id, "status": done.status,
        "tierNote": (!done.heavy_downgraded.is_empty()).then(|| format!("Étapes {} : {}", done.heavy_downgraded.join(", "), routing::HEAVY_NOTE)),
        "note": if done.status == crate::recipes::RUN_RUNNING {
            "Recette lancée par la station. Ne lance aucun agent toi-même : attends le message de fin."
        } else {
            "Recette en attente : l'utilisateur la démarre depuis l'app. Attends le message de fin, ne lance aucun agent toi-même."
        }
    }))
}

/// `list_recipes` : recettes enregistrées, en résumé.
fn list_recipes(host: &dyn Host) -> ToolResult {
    let list = crate::recipes::saved_list(&*lock(host)?)?;
    Ok(json!(
        list.iter()
            .map(|r| json!({"name": r.name, "steps": r.steps}))
            .collect::<Vec<_>>()
    ))
}

/// `recipe_status` : état d'un run du projet.
fn recipe_status(host: &dyn Host, grant: Grant, args: &Value) -> ToolResult {
    let id = args
        .get("runId")
        .and_then(Value::as_i64)
        .ok_or("Paramètre `runId` manquant (entier attendu)")?;
    let conn = lock(host)?;
    let run = crate::recipes::get_run(&conn, id)?;
    if run.project_id != grant.project_id {
        return Err("Recette introuvable".into());
    }
    let steps = crate::recipes::load_steps(&conn, id)?;
    Ok(crate::recipes::status_json(&run, &steps))
}

/// `submit_plan` : le plan de l'orchestrateur rejoint le graphe de tâches du projet.
fn submit_plan(host: &dyn Host, grant: Grant, args: &Value) -> ToolResult {
    let list = args
        .get("tasks")
        .and_then(Value::as_array)
        .ok_or("Paramètre `tasks` manquant (tableau attendu)")?;
    let replace = args
        .get("replace")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let all = profiles::list(&*lock(host)?)?;
    let mut tasks = Vec::new();
    let mut downgrades: Vec<String> = Vec::new();
    for (i, t) in list.iter().enumerate() {
        let field = |k: &str| t.get(k).and_then(Value::as_str).map(str::trim);
        let id = field("id")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("Tâche {} : `id` manquant", i + 1))?;
        if id.chars().count() > 40 || id.chars().any(char::is_whitespace) {
            return Err(format!("Tâche {id} : id trop long ou avec des espaces"));
        }
        let title = field("title")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("Tâche {id} : `title` manquant"))?;
        let brief = field("brief")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("Tâche {id} : `brief` manquant"))?;
        if brief.chars().count() > MAX_TASK {
            return Err(format!(
                "Tâche {id} : brief trop long (max {MAX_TASK} caractères)"
            ));
        }
        let deps: Vec<String> = match t.get("deps") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(Value::as_str)
                .map(|d| d.trim().to_string())
                .filter(|d| !d.is_empty())
                .collect(),
            Some(_) => return Err(format!("Tâche {id} : `deps` doit être un tableau")),
        };
        let tier = match field("tier") {
            None | Some("") => None,
            Some(v) => {
                let parsed = routing::Tier::parse(v)
                    .ok_or_else(|| format!("Tâche {id} : tier invalide : {v}"))?;
                let (eff, downgraded) = routing::gate_heavy(parsed, field("reason"));
                if downgraded {
                    downgrades.push(id.to_string());
                }
                Some(eff.as_str().to_string())
            }
        };
        // Profil nommé, sinon premier profil du rôle demandé (dev par défaut).
        let profile = match (field("profile").filter(|s| !s.is_empty()), field("role")) {
            (Some(name), _) => all
                .iter()
                .find(|p| p.id.to_string() == name || p.name.eq_ignore_ascii_case(name)),
            (None, Some(role)) if !role.is_empty() => {
                all.iter().find(|p| role_str(p.role) == role.to_lowercase())
            }
            _ => None,
        };
        let asked = field("profile").or(field("role")).filter(|s| !s.is_empty());
        if asked.is_some() && profile.is_none() {
            return Err(format!("Tâche {id} : profil ou rôle inconnu"));
        }
        if profile.is_some_and(|p| p.role == Role::Orchestrator) {
            return Err(format!(
                "Tâche {id} : un orchestrateur ne peut pas être assigné"
            ));
        }
        tasks.push(crate::taskgraph::PlanTask {
            ext_id: id.to_string(),
            title: title.to_string(),
            brief: brief.to_string(),
            deps,
            tier,
            profile: profile.map(|p| p.name.clone()),
        });
    }
    let ready = crate::taskgraph::submit_plan(
        &*lock(host)?,
        grant.project_id,
        grant.agent_id,
        &tasks,
        replace,
    )?;
    let auto = crate::taskgraph::is_auto(&*lock(host)?, grant.project_id);
    host.plan_changed(grant.project_id);
    Ok(json!({
        "submitted": true, "tasks": tasks.len(), "ready": ready, "auto": auto,
        "tierNote": (!downgrades.is_empty()).then(|| format!("Tâches {} : {}", downgrades.join(", "), routing::HEAVY_NOTE)),
        "note": if auto {
            "Mode auto : la station lance les tâches prêtes et les suivantes à mesure des fins."
        } else {
            "Lance les tâches prêtes avec spawn_agent (taskId = l'identifiant de la tâche), puis les suivantes à mesure des fins (get_status, read_result)."
        }
    }))
}

/// Remarques du relecteur : elles deviennent des commentaires sur le diff de
/// l'auteur, sources « revue par <CLI du relecteur> ». Seul le relecteur d'un
/// agent peut déposer sur lui.
fn submit_review(host: &dyn Host, grant: Grant, args: &Value) -> ToolResult {
    let author = owned(host, grant, agent_id_arg(args)?)?;
    let mut reviewer = owned(host, grant, grant.agent_id)?;
    match reviewer.review_of {
        Some(id) if id == author.id => {}
        // Relecteur lancé par l'orchestrateur sans `reviewOf` : l'agent désigné par
        // l'appel est accepté (même projet, rôle relecteur, pas lui-même).
        None if author.id != reviewer.id && grant_role(host, grant) == Role::Reviewer => {
            agents::set_review_of(&*lock(host)?, &mut reviewer, author.id)?;
        }
        _ => return Err("Tu n'es pas le relecteur de cet agent".into()),
    }
    let list = args
        .get("comments")
        .and_then(Value::as_array)
        .ok_or("Paramètre `comments` manquant (liste attendue)")?;
    if list.len() > MAX_REVIEW_COMMENTS {
        return Err(format!("Trop de remarques (max {MAX_REVIEW_COMMENTS})"));
    }
    // Tout est validé avant la première écriture : tout ou rien.
    let mut parsed = Vec::new();
    for (i, c) in list.iter().enumerate() {
        let n = i + 1;
        let file = c
            .get("file")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .ok_or_else(|| format!("Remarque {n} : `file` manquant (texte attendu)"))?;
        let line = c
            .get("line")
            .and_then(Value::as_i64)
            .filter(|l| *l >= 1)
            .ok_or_else(|| format!("Remarque {n} : `line` invalide (entier >= 1 attendu)"))?;
        let text = c
            .get("text")
            .and_then(Value::as_str)
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| format!("Remarque {n} : `text` manquant"))?;
        let severity = match c.get("severity") {
            None | Some(Value::Null) => "minor",
            Some(Value::String(s)) if crate::diff_comments::SEVERITIES.contains(&s.as_str()) => {
                s.as_str()
            }
            Some(_) => {
                return Err(format!(
                    "Remarque {n} : `severity` invalide (blocking, important ou minor)"
                ));
            }
        };
        parsed.push((file, line, text, severity));
    }
    let source = reviewer
        .cli_id
        .clone()
        .unwrap_or_else(|| reviewer.name.clone());
    {
        let conn = lock(host)?;
        for (file, line, text, severity) in &parsed {
            crate::diff_comments::add(
                &conn, author.id, file, *line, *line, text, &source, severity,
            )?;
        }
        let meta = json!({
            "name": author.name, "reviewer": source, "count": parsed.len(), "direction": "received"
        });
        let _ = chat::add(
            &conn,
            grant.project_id,
            chat::ROLE_EVENT,
            &author.name,
            Some(author.id),
            chat::KIND_REVIEW,
            Some(&meta),
        );
    }
    host.comments_changed(author.id);
    host.chat_changed(grant.project_id);
    // Un relecteur lancé par l'app a rendu sa revue : sa session se ferme.
    finish_if_auto(host, grant);
    Ok(json!({
        "submitted": parsed.len(), "agentId": author.id,
        "verdict": if parsed.is_empty() { "ready_to_merge" } else { "changes_requested" }
    }))
}

/// `submit_verdict` : verdict du testeur. Dans une recette, il décide de l'étape
/// `test` (la station lit la base à la fin de la session) ; sinon il est posté
/// dans le chat, attribué au testeur.
fn submit_verdict(host: &dyn Host, grant: Grant, args: &Value) -> ToolResult {
    if grant_role(host, grant) != Role::Tester {
        return Err("Seul le testeur rend un verdict".into());
    }
    let pass = args
        .get("pass")
        .and_then(Value::as_bool)
        .ok_or("Paramètre `pass` manquant (booléen attendu)")?;
    let summary = str_arg(args, "summary")?.trim().to_string();
    if summary.is_empty() {
        return Err("Paramètre `summary` vide".into());
    }
    let failures: Vec<String> = match args.get("failures") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) if a.len() <= MAX_VERDICT_FAILURES => a
            .iter()
            .map(|f| {
                f.as_str()
                    .map(|t| t.trim().chars().take(MAX_VERDICT_TEXT).collect::<String>())
                    .filter(|t| !t.is_empty())
                    .ok_or("`failures` : textes non vides attendus")
            })
            .collect::<Result<_, _>>()?,
        Some(_) => {
            return Err(format!(
                "`failures` invalide (liste de textes, {MAX_VERDICT_FAILURES} max)"
            ));
        }
    };
    if !pass && failures.is_empty() {
        return Err("Un verdict négatif liste ses échecs dans `failures`".into());
    }
    let verdict = crate::recipes::Verdict {
        pass,
        summary: summary.chars().take(MAX_VERDICT_TEXT).collect(),
        failures,
    };
    let in_recipe = {
        let conn = lock(host)?;
        crate::recipes::save_verdict(&conn, grant.agent_id, &verdict)?;
        crate::recipes::is_recipe_agent(&conn, grant.agent_id)
    };
    if !in_recipe {
        chat_post(
            host,
            grant,
            &crate::recipes::verdict_text(&verdict),
            "",
            Some(&json!({"verdict": if pass { "pass" } else { "fail" }})),
        )?;
    }
    // Un testeur lancé par l'app a rendu son verdict : sa session se ferme.
    finish_if_auto(host, grant);
    Ok(json!({"recorded": true, "pass": pass, "inRecipe": in_recipe}))
}

/// Remarques non envoyées sur le diff de `agent_id`.
fn open_comments(
    host: &dyn Host,
    agent_id: i64,
) -> Result<Vec<crate::diff_comments::DiffComment>, String> {
    Ok(crate::diff_comments::list(&*lock(host)?, agent_id)?
        .into_iter()
        .filter(|c| c.status == crate::diff_comments::STATUS_OPEN)
        .collect())
}

/// `read_review` : les remarques du relecteur, lisibles par l'orchestrateur.
fn read_review(host: &dyn Host, grant: Grant, args: &Value) -> ToolResult {
    let author = owned(host, grant, agent_id_arg(args)?)?;
    let open = open_comments(host, author.id)?;
    let items: Vec<Value> = open
        .iter()
        .map(|c| {
            json!({
                "id": c.id, "file": c.file, "line": c.line, "endLine": c.end_line,
                "severity": c.severity, "text": c.text,
            })
        })
        .collect();
    Ok(json!({
        "agentId": author.id, "count": open.len(), "comments": items,
        "note": if open.is_empty() {
            "Aucune remarque en attente : rien à corriger."
        } else {
            "Envoie-les à l'auteur avec send_review (pas de nouveau dev)."
        }
    }))
}

/// `send_review` : les remarques partent à l'agent auteur, dans son terminal
/// s'il tourne, sinon il est relancé dans son worktree avec elles comme message.
fn send_review(host: &dyn Host, grant: Grant, args: &Value) -> ToolResult {
    let author = owned(host, grant, agent_id_arg(args)?)?;
    let mut open = open_comments(host, author.id)?;
    if let Some(ids) = args.get("ids") {
        let ids: Vec<i64> = ids
            .as_array()
            .ok_or("Paramètre `ids` invalide (liste d'entiers attendue)")?
            .iter()
            .filter_map(Value::as_i64)
            .collect();
        open.retain(|c| ids.contains(&c.id));
    }
    if open.is_empty() {
        return Err("Aucune remarque à envoyer".into());
    }
    let msg = crate::diff_comments::compose_message(&open);
    let running = host
        .terminals()
        .session_for_agent(author.id)
        .filter(|s| s.status == Status::Running);
    let mode = match running {
        Some(s) => {
            let on = host
                .terminals()
                .buffer(s.session_id)
                .is_some_and(|b| crate::diff_comments::bracketed_paste_on(&b));
            host.terminals().submit_line(
                s.session_id,
                &crate::diff_comments::terminal_payload(&msg, on),
            )?;
            "terminal"
        }
        None => {
            let unusable = author.cli_id.is_none() || !Path::new(&author.worktree_path).is_dir();
            if unusable {
                return Err(format!(
                    "L'agent {} ne peut pas être relancé (CLI ou worktree introuvable) : utilise spawn_agent avec ces remarques comme brief :\n{msg}",
                    author.id
                ));
            }
            host.terminals().mark_auto(author.id);
            host.start_session(&author, Some(&msg)).map_err(|e| {
                format!(
                    "L'agent {} ne peut pas reprendre ({e}) : utilise spawn_agent avec ces remarques comme brief :\n{msg}",
                    author.id
                )
            })?;
            "relaunched"
        }
    };
    {
        let conn = lock(host)?;
        let ids: Vec<i64> = open.iter().map(|c| c.id).collect();
        crate::diff_comments::mark_sent(&conn, &ids)?;
        let meta = json!({"name": author.name, "count": open.len(), "direction": "sent"});
        let _ = chat::add(
            &conn,
            grant.project_id,
            chat::ROLE_EVENT,
            &msg,
            Some(author.id),
            chat::KIND_REVIEW,
            Some(&meta),
        );
    }
    host.comments_changed(author.id);
    host.chat_changed(grant.project_id);
    Ok(json!({"sent": open.len(), "agentId": author.id, "mode": mode}))
}

fn spec_template(args: &Value) -> ToolResult {
    let stage = str_arg(args, "stage")?;
    crate::spec::template(stage)
        .map(|t| json!({"stage": stage, "template": t}))
        .ok_or_else(|| "Paramètre `stage` invalide (spec, plan ou tasks)".to_string())
}

/// `submit_spec` : écrit et commite le document dans le worktree de l'orchestrateur,
/// puis prévient l'utilisateur dans le chat.
fn submit_spec(host: &dyn Host, grant: Grant, args: &Value) -> ToolResult {
    let stage = str_arg(args, "stage")?;
    let content = str_arg(args, "content")?;
    let title = args.get("title").and_then(Value::as_str);
    let agent = owned(host, grant, grant.agent_id)?;
    let dir = PathBuf::from(&agent.worktree_path);
    if !dir.is_dir() {
        return Err("Ton dossier de travail est introuvable".into());
    }
    let done = crate::spec::submit(
        &*lock(host)?,
        &dir,
        grant.project_id,
        agent.id,
        &agent.branch,
        stage,
        title,
        content,
    )?;
    let name = format!("{}.md", stage);
    chat_post(
        host,
        grant,
        &format!(
            "{name} de la spec « {} » est prêt dans le panneau Spec ({}) : valide-le ou demande des changements.",
            done.flow.title, done.path
        ),
        "",
        None,
    )?;
    Ok(json!({
        "submitted": true, "path": done.path, "committed": done.committed,
        "clarifications": done.clarifications, "stage": stage,
        "note": "Attends maintenant la décision de l'utilisateur : elle arrivera comme un nouveau message dans ton terminal. N'écris pas de code."
    }))
}

/// Ferme la session de l'agent du jeton s'il a été lancé par l'app.
fn finish_if_auto(host: &dyn Host, grant: Grant) -> bool {
    let terminals = host.terminals();
    // Le drapeau en mémoire se perd à un redémarrage ou une reprise : la base
    // dit aussi si l'agent a été lancé par un orchestrateur ou par le graphe.
    let launched = terminals.is_auto(grant.agent_id)
        || lock(host).is_ok_and(|c| crate::terminal::is_app_launched(&c, grant.agent_id));
    if !launched {
        return false;
    }
    match terminals
        .session_for_agent(grant.agent_id)
        .filter(|s| s.status == Status::Running)
    {
        Some(s) => {
            terminals.signal_done(s.session_id);
            true
        }
        None => false,
    }
}

/// Signal de fin d'un agent lancé par l'app (graphe, best-of, `spawn_agent`).
/// Un agent lancé à la main n'est jamais fermé.
fn task_done(host: &dyn Host, grant: Grant) -> ToolResult {
    let closing = finish_if_auto(host, grant);
    // Session fermée : sa fin sera annoncée à l'orchestrateur dès qu'elle sera
    // terminée. Sinon (agent lancé à la main), l'annonce part maintenant.
    if !closing && let Ok(agent) = owned(host, grant, grant.agent_id) {
        let review = lock(host).ok().and_then(|c| chat::review_info(&c, &agent));
        chat::notify_parent(host.terminals(), &agent, chat::KIND_DONE, Some(0), review);
    }
    Ok(json!({
        "done": true, "closing": closing,
        "note": if closing { "Session fermée par la station." } else { "Noté ; ta session n'est pas fermée automatiquement." }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::{HttpReq, McpState, route};
    use crate::{projects, station};
    use std::sync::Arc;
    use std::time::Duration;

    struct TestHost {
        db: Mutex<Connection>,
        terminals: Terminals,
        root: PathBuf,
        /// Lance vraiment `echo <prompt>` dans un terminal (sinon session factice).
        real: bool,
        /// Alertes « attend ta réponse » demandées (agent, question).
        asks: Mutex<Vec<(i64, String)>>,
        /// Projets dont le chat a changé.
        changed: Mutex<Vec<i64>>,
    }

    impl Host for TestHost {
        fn chat_changed(&self, project_id: i64) {
            self.changed.lock().unwrap().push(project_id);
        }
        fn comments_changed(&self, _agent_id: i64) {}
        fn plan_changed(&self, project_id: i64) {
            self.changed.lock().unwrap().push(project_id);
        }
        fn ask_alert(&self, msg: &chat::ChatMessage) {
            self.asks
                .lock()
                .unwrap()
                .push((msg.agent_id.unwrap_or(0), msg.text.clone()));
        }
        fn db(&self) -> &Mutex<Connection> {
            &self.db
        }
        fn terminals(&self) -> &Terminals {
            &self.terminals
        }
        fn worktrees_root(&self) -> Result<PathBuf, String> {
            Ok(self.root.clone())
        }
        fn start_session(&self, agent: &Agent, prompt: Option<&str>) -> Result<u32, String> {
            if !self.real {
                return Ok(0);
            }
            let script = format!("echo {}", prompt.unwrap_or(""));
            let (prog, a) = if cfg!(windows) {
                ("cmd", vec!["/c".to_string(), script])
            } else {
                ("sh", vec!["-c".to_string(), script])
            };
            self.terminals.spawn(
                agent.project_id,
                Some(agent.id),
                None,
                &std::env::temp_dir(),
                Some(Path::new(prog)),
                &a,
                &[],
                80,
                24,
                Arc::new(|| {}),
            )
        }
        fn waiting_ms(&self) -> i64 {
            30_000
        }
    }

    /// Deux projets (dépôts git temporaires), un orchestrateur dans chacun.
    struct Fixture {
        host: TestHost,
        state: McpState,
        a: Grant,
        b: Grant,
        tok_a: String,
        tok_b: String,
    }

    fn fixture(name: &str, real: bool) -> Fixture {
        let c = Connection::open_in_memory().unwrap();
        projects::init(&c).unwrap();
        agents::init(&c).unwrap();
        station::init(&c).unwrap();
        chat::init(&c).unwrap();
        crate::lessons::init(&c).unwrap();
        crate::diff_comments::init(&c).unwrap();
        crate::taskgraph::init(&c).unwrap();
        crate::recipes::init(&c).unwrap();
        crate::secrets::init(&c).unwrap();
        crate::spec::init(&c).unwrap();
        profiles::init(&c, "claude").unwrap();
        let ra = crate::git::test_util::temp_repo(&format!("{name}-a"));
        let rb = crate::git::test_util::temp_repo(&format!("{name}-b"));
        let pa = projects::add(&c, &ra.to_string_lossy()).unwrap();
        let pb = projects::add(&c, &rb.to_string_lossy()).unwrap();
        let root = std::env::temp_dir().join(format!("psas-mcp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let host = TestHost {
            db: Mutex::new(c),
            terminals: Terminals::default(),
            root: root.clone(),
            real,
            asks: Mutex::new(Vec::new()),
            changed: Mutex::new(Vec::new()),
        };
        let orch = |pid: i64, n: &str| {
            let p = profiles::list(&host.db.lock().unwrap())
                .unwrap()
                .into_iter()
                .find(|p| p.role == Role::Orchestrator)
                .unwrap();
            agents::create(&host.db, &root, pid, n, Some("claude"), Some(p.id)).unwrap()
        };
        let oa = orch(pa.id, "chef-a");
        let ob = orch(pb.id, "chef-b");
        let state = McpState::default();
        let tok_a = state.token_for_agent(pa.id, oa.id);
        let tok_b = state.token_for_agent(pb.id, ob.id);
        Fixture {
            host,
            state,
            a: Grant {
                project_id: pa.id,
                agent_id: oa.id,
            },
            b: Grant {
                project_id: pb.id,
                agent_id: ob.id,
            },
            tok_a,
            tok_b,
        }
    }

    fn post(f: &Fixture, auth: Option<&str>, body: Value) -> crate::mcp::HttpResp {
        route(
            &f.state,
            &f.host,
            &HttpReq {
                method: "POST",
                path: "/mcp",
                auth,
                origin: None,
                body: &body.to_string(),
            },
        )
    }

    fn call(f: &Fixture, tok: &str, name: &str, args: Value) -> (bool, Value) {
        let r = post(
            f,
            Some(&format!("Bearer {tok}")),
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": name, "arguments": args}}),
        );
        assert_eq!(r.status, 200);
        let v: Value = serde_json::from_str(&r.body.unwrap()).unwrap();
        let res = &v["result"];
        let text = res["content"][0]["text"].as_str().unwrap();
        let is_err = res["isError"].as_bool().unwrap();
        let parsed = serde_json::from_str(text).unwrap_or(Value::String(text.to_string()));
        (is_err, parsed)
    }

    fn raw_call(f: &Fixture, tok: &str, name: &str, args: Value) -> Value {
        let r = post(
            f,
            Some(&format!("Bearer {tok}")),
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": name, "arguments": args}}),
        );
        serde_json::from_str(&r.body.unwrap()).unwrap()
    }

    fn listed(f: &Fixture, tok: &str) -> Vec<String> {
        let r = post(
            f,
            Some(&format!("Bearer {tok}")),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        );
        let v: Value = serde_json::from_str(&r.body.unwrap()).unwrap();
        v["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn les_outils_dependent_du_role() {
        let f = fixture("roles", false);
        let root = f.host.root.clone();
        let mk = |role: Role, name: &str| {
            let p = profiles::list(&f.host.db.lock().unwrap())
                .unwrap()
                .into_iter()
                .find(|p| p.role == role)
                .unwrap();
            let a = agents::create(
                &f.host.db,
                &root,
                f.a.project_id,
                name,
                Some("claude"),
                Some(p.id),
            )
            .unwrap();
            f.state.token_for_agent(f.a.project_id, a.id)
        };
        assert_eq!(listed(&f, &f.tok_a).len(), 20);
        let reviewer = mk(Role::Reviewer, "rel");
        assert_eq!(
            listed(&f, &reviewer),
            [
                "get_status",
                "read_result",
                "post_message",
                "propose_lesson",
                "ask_user",
                "task_done",
                "submit_review"
            ]
        );
        let dev = mk(Role::Dev, "dev");
        assert_eq!(
            listed(&f, &dev),
            ["post_message", "propose_lesson", "ask_user", "task_done"]
        );
        // Le testeur est le seul à avoir `submit_verdict`.
        let tester = mk(Role::Tester, "tes");
        assert!(listed(&f, &tester).contains(&"submit_verdict".to_string()));
        assert!(!listed(&f, &reviewer).contains(&"submit_verdict".to_string()));
        assert_eq!(listed(&f, &f.tok_a).len(), 20);
        // Hors recette : le verdict est posté dans le chat, attribué au testeur.
        let (e, _) = call(
            &f,
            &tester,
            "submit_verdict",
            json!({"pass": false, "summary": "x"}),
        );
        assert!(e, "un verdict négatif sans échecs est refusé");
        let (e, r) = call(
            &f,
            &tester,
            "submit_verdict",
            json!({"pass": false, "summary": "build cassé", "failures": ["cargo build : erreur E0432"]}),
        );
        assert!(!e, "{r}");
        assert_eq!(r["inRecipe"], false);
        let msgs = chat::list(&f.host.db.lock().unwrap(), f.a.project_id).unwrap();
        let last = msgs.last().unwrap();
        assert!(last.text.contains("build cassé") && last.text.contains("E0432"));
        assert!(last.agent_id.is_some());
        let v = raw_call(
            &f,
            &dev,
            "submit_verdict",
            json!({"pass": true, "summary": "ok"}),
        );
        assert_eq!(v["error"]["code"], -32601);
        // Appel hors liste : erreur JSON-RPC claire, rien d'exécuté.
        for (tok, tool) in [
            (&reviewer, "spawn_agent"),
            (&reviewer, "stop_agent"),
            (&reviewer, "send_input"),
            (&dev, "spawn_agent"),
            (&dev, "read_result"),
            (&dev, "submit_review"),
        ] {
            let v = raw_call(&f, tok, tool, json!({"agentId": 1}));
            assert_eq!(v["error"]["code"], -32601, "{tool}");
            assert!(
                v["error"]["message"].as_str().unwrap().contains("refusé"),
                "{tool}"
            );
        }
        assert_eq!(
            agents::list(&f.host.db.lock().unwrap(), f.a.project_id)
                .unwrap()
                .len(),
            4
        );
        // Un outil autorisé passe ; un outil inconnu reste « inconnu ».
        assert!(!call(&f, &reviewer, "post_message", json!({"text": "ok"})).0);
        assert_eq!(
            raw_call(&f, &reviewer, "nope", json!({}))["error"]["code"],
            -32602
        );
    }

    #[test]
    fn auth_refuse_sans_jeton_valide() {
        let f = fixture("auth", false);
        let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
        assert_eq!(post(&f, None, ping.clone()).status, 401);
        assert_eq!(post(&f, Some("Bearer faux"), ping.clone()).status, 401);
        assert_eq!(post(&f, Some(&f.tok_a), ping.clone()).status, 401);
        let ok = post(&f, Some(&format!("Bearer {}", f.tok_a)), ping);
        assert_eq!(ok.status, 200);
        // Notification : 202 sans corps ; GET : 405 ; autre chemin : 404 ; origine externe : 403.
        let auth = format!("Bearer {}", f.tok_a);
        let n = post(
            &f,
            Some(&auth),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        );
        assert_eq!((n.status, n.body), (202, None));
        let req = |method, path, origin| HttpReq {
            method,
            path,
            auth: Some(&auth),
            origin,
            body: "",
        };
        assert_eq!(
            route(&f.state, &f.host, &req("GET", "/mcp", None)).status,
            405
        );
        assert_eq!(
            route(&f.state, &f.host, &req("POST", "/x", None)).status,
            404
        );
        let evil = Some("https://evil.example");
        assert_eq!(
            route(&f.state, &f.host, &req("POST", "/mcp", evil)).status,
            403
        );
    }

    #[test]
    fn initialize_et_liste_des_outils() {
        let f = fixture("list", false);
        let auth = format!("Bearer {}", f.tok_a);
        let init = post(
            &f,
            Some(&auth),
            json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
                "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": {"name": "t", "version": "1"}}}),
        );
        let v: Value = serde_json::from_str(&init.body.unwrap()).unwrap();
        assert_eq!(v["result"]["protocolVersion"], "2025-06-18");
        assert!(v["result"]["capabilities"]["tools"].is_object());
        assert_eq!(v["result"]["serverInfo"]["name"], "psas");
        let r = post(
            &f,
            Some(&auth),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        );
        let v: Value = serde_json::from_str(&r.body.unwrap()).unwrap();
        let names: Vec<&str> = v["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "list_profiles",
                "spawn_agent",
                "list_agents",
                "get_status",
                "read_result",
                "send_input",
                "stop_agent",
                "post_message",
                "propose_lesson",
                "ask_user",
                "submit_plan",
                "submit_recipe",
                "list_recipes",
                "recipe_status",
                "task_done",
                "submit_review",
                "read_review",
                "send_review",
                "spec_template",
                "submit_spec"
            ]
        );
        assert!(
            v["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .all(|t| t["inputSchema"]["type"] == "object")
        );
        let bad = post(
            &f,
            Some(&auth),
            json!({"jsonrpc": "2.0", "id": 3, "method": "nope"}),
        );
        let v: Value = serde_json::from_str(&bad.body.unwrap()).unwrap();
        assert_eq!(v["error"]["code"], -32601);
    }

    #[test]
    fn un_jeton_ne_voit_que_son_projet() {
        let f = fixture("iso", false);
        let (err, spawned) = call(
            &f,
            &f.tok_a,
            "spawn_agent",
            json!({"profile": "Dev", "task": "x", "name": "enfant"}),
        );
        assert!(!err, "{spawned}");
        let child = spawned["agentId"].as_i64().unwrap();
        // Lien parent -> enfant en base.
        let a = agents::get(&f.host.db.lock().unwrap(), child).unwrap();
        assert_eq!(a.parent_agent_id, Some(f.a.agent_id));
        assert_eq!(a.project_id, f.a.project_id);
        // Le projet B ne voit rien de A, et ne peut rien piloter.
        let (_, listed) = call(&f, &f.tok_b, "list_agents", json!({}));
        let ids: Vec<i64> = listed
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["agentId"].as_i64().unwrap())
            .collect();
        assert_eq!(ids, [f.b.agent_id]);
        for tool in ["get_status", "read_result", "stop_agent"] {
            let (err, msg) = call(&f, &f.tok_b, tool, json!({"agentId": child}));
            assert!(err && msg == "Agent introuvable", "{tool}: {msg}");
        }
        let (err, _) = call(
            &f,
            &f.tok_b,
            "send_input",
            json!({"agentId": child, "text": "x"}),
        );
        assert!(err);
        // A voit son enfant, B n'a pas bougé.
        let (_, listed) = call(&f, &f.tok_a, "list_agents", json!({}));
        assert_eq!(listed.as_array().unwrap().len(), 2);
        let (err, _) = call(&f, &f.tok_a, "get_status", json!({"agentId": child}));
        assert!(!err);
    }

    #[test]
    fn final_reserve_a_l_orchestrateur() {
        let f = fixture("final", false);
        let root = f.host.root.clone();
        let dev_profile = profiles::list(&f.host.db.lock().unwrap())
            .unwrap()
            .into_iter()
            .find(|p| p.role == Role::Dev)
            .unwrap();
        let dev = agents::create(
            &f.host.db,
            &root,
            f.a.project_id,
            "dev",
            Some("claude"),
            Some(dev_profile.id),
        )
        .unwrap();
        let tok_dev = f.state.token_for_agent(f.a.project_id, dev.id);
        let (err, r) = call(
            &f,
            &tok_dev,
            "post_message",
            json!({"text": "fini", "final": true}),
        );
        assert!(!err, "{r}");
        assert!(r["note"].is_string());
        let (err, _) = call(
            &f,
            &f.tok_a,
            "post_message",
            json!({"text": "bilan", "final": true}),
        );
        assert!(!err);
        let list = chat::list(&f.host.db.lock().unwrap(), f.a.project_id).unwrap();
        assert_eq!(list.len(), 2);
        assert!(
            list[0]
                .meta
                .as_ref()
                .is_none_or(|m| m.get("final").is_none())
        );
        assert_eq!(
            list[1].meta.as_ref().and_then(|m| m.get("final")),
            Some(&json!(true))
        );
    }

    #[test]
    fn post_message_lie_au_projet_du_jeton() {
        let f = fixture("post", false);
        let (err, r) = call(
            &f,
            &f.tok_a,
            "post_message",
            json!({"text": "  Bonjour A "}),
        );
        assert!(!err, "{r}");
        let (err, _) = call(&f, &f.tok_b, "post_message", json!({"text": "Bonjour B"}));
        assert!(!err);
        let conn = f.host.db.lock().unwrap();
        let la = chat::list(&conn, f.a.project_id).unwrap();
        let lb = chat::list(&conn, f.b.project_id).unwrap();
        assert_eq!(la.len(), 1);
        assert_eq!(lb.len(), 1);
        assert_eq!(la[0].text, "Bonjour A");
        assert_eq!(la[0].role, chat::ROLE_ORCHESTRATOR);
        assert_eq!(la[0].agent_id, Some(f.a.agent_id));
        assert_eq!(la[0].kind, "");
        assert_eq!(lb[0].text, "Bonjour B");
        drop(conn);
        assert_eq!(
            *f.host.changed.lock().unwrap(),
            [f.a.project_id, f.b.project_id]
        );
        // Texte vide ou manquant : refusé, rien d'ajouté.
        let (e1, _) = call(&f, &f.tok_a, "post_message", json!({"text": "  "}));
        let (e2, _) = call(&f, &f.tok_a, "post_message", json!({}));
        assert!(e1 && e2);
        assert_eq!(
            chat::list(&f.host.db.lock().unwrap(), f.a.project_id)
                .unwrap()
                .len(),
            1
        );
        // Une simple réponse ne déclenche aucune alerte.
        assert!(f.host.asks.lock().unwrap().is_empty());
    }

    #[test]
    fn submit_spec_ecrit_commite_et_attend_la_validation() {
        let f = fixture("spec", false);
        let spec = "# Spec\n## Success Criteria\n- **SC-001**: Rapide\n";
        let (e, t) = call(&f, &f.tok_a, "spec_template", json!({"stage": "tasks"}));
        assert!(
            !e && t["template"].as_str().unwrap().contains("T001"),
            "{t}"
        );
        // Sans titre : refusé. Avec titre : écrit dans le worktree de l'orchestrateur.
        let (e, _) = call(
            &f,
            &f.tok_a,
            "submit_spec",
            json!({"stage": "spec", "content": spec}),
        );
        assert!(e);
        let (e, r) = call(
            &f,
            &f.tok_a,
            "submit_spec",
            json!({"stage": "spec", "title": "Export CSV", "content": spec}),
        );
        assert!(!e, "{r}");
        assert_eq!(r["path"], "specs/001-export-csv/spec.md");
        assert_eq!(r["committed"], true);
        let conn = f.host.db.lock().unwrap();
        let wt = agents::get(&conn, f.a.agent_id).unwrap().worktree_path;
        assert!(
            Path::new(&wt)
                .join("specs/001-export-csv/spec.md")
                .is_file()
        );
        // L'autre projet ne voit rien ; le chat du premier prévient l'utilisateur.
        assert!(
            crate::spec::latest(&conn, f.b.project_id)
                .unwrap()
                .is_none()
        );
        let flow = crate::spec::latest(&conn, f.a.project_id).unwrap().unwrap();
        assert_eq!(
            (flow.stage.as_str(), flow.state.as_str()),
            ("spec", "pending")
        );
        assert_eq!(chat::list(&conn, f.a.project_id).unwrap().len(), 1);
        drop(conn);
        // Plan refusé tant que la spec n'est pas validée.
        let (e, _) = call(
            &f,
            &f.tok_a,
            "submit_spec",
            json!({"stage": "plan", "content": "# Plan"}),
        );
        assert!(e);
        // Validation puis plan et tâches jusqu'au graphe.
        let conn = f.host.db.lock().unwrap();
        crate::spec::validate(&conn, flow.id).unwrap();
        drop(conn);
        let (e, r) = call(
            &f,
            &f.tok_a,
            "submit_spec",
            json!({"stage": "plan", "content": "# Plan"}),
        );
        assert!(!e, "{r}");
        let conn = f.host.db.lock().unwrap();
        crate::spec::validate(&conn, flow.id).unwrap();
        drop(conn);
        let tasks = "- [ ] T001 Une\n- [ ] T002 [P] Deux\n- [ ] T003 [P] Trois\n";
        let (e, r) = call(
            &f,
            &f.tok_a,
            "submit_spec",
            json!({"stage": "tasks", "content": tasks}),
        );
        assert!(!e, "{r}");
        let conn = f.host.db.lock().unwrap();
        let t = crate::spec::validate(&conn, flow.id).unwrap();
        assert!(t.launch);
        assert_eq!(
            crate::taskgraph::list(&conn, f.a.project_id).unwrap().len(),
            3
        );
    }

    #[test]
    fn ask_user_met_en_evidence_et_cree_une_alerte() {
        let f = fixture("ask", false);
        let (err, r) = call(
            &f,
            &f.tok_b,
            "ask_user",
            json!({"question": "Quelle branche ?"}),
        );
        assert!(!err, "{r}");
        let conn = f.host.db.lock().unwrap();
        assert!(chat::list(&conn, f.a.project_id).unwrap().is_empty());
        let lb = chat::list(&conn, f.b.project_id).unwrap();
        assert_eq!(lb.len(), 1);
        assert_eq!(lb[0].kind, chat::KIND_ASK);
        assert_eq!(lb[0].role, chat::ROLE_ORCHESTRATOR);
        drop(conn);
        assert_eq!(
            *f.host.asks.lock().unwrap(),
            [(f.b.agent_id, "Quelle branche ?".to_string())]
        );
        assert_eq!(*f.host.changed.lock().unwrap(), [f.b.project_id]);
        let (e, _) = call(&f, &f.tok_b, "ask_user", json!({"question": ""}));
        assert!(e);
        assert_eq!(f.host.asks.lock().unwrap().len(), 1);
    }

    #[test]
    fn spawn_agent_ajoute_un_evenement_au_chat() {
        let f = fixture("evt", false);
        let (err, s) = call(
            &f,
            &f.tok_a,
            "spawn_agent",
            json!({"profile": "Dev", "task": "x", "name": "enfant"}),
        );
        assert!(!err, "{s}");
        let conn = f.host.db.lock().unwrap();
        let l = chat::list(&conn, f.a.project_id).unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].role, chat::ROLE_EVENT);
        assert_eq!(l[0].kind, chat::KIND_STARTED);
        assert_eq!(l[0].agent_id, s["agentId"].as_i64());
        assert_eq!(l[0].meta.as_ref().unwrap()["profile"], "Dev");
        assert!(chat::list(&conn, f.b.project_id).unwrap().is_empty());
    }

    #[test]
    fn spawn_agent_accepte_le_role_chercheur() {
        let f = fixture("chercheur", false);
        let (e, r) = call(
            &f,
            &f.tok_a,
            "spawn_agent",
            json!({"profile": "Chercheur", "task": "Trouve la doc", "tier": "light"}),
        );
        assert!(!e, "{r}");
        assert_eq!(r["profile"], "Chercheur");
        assert_eq!(r["tier"], "light");
        let (_, l) = call(&f, &f.tok_a, "list_profiles", json!({}));
        let l = l.as_array().unwrap();
        let r = l.iter().find(|p| p["role"] == "researcher").unwrap();
        assert!(
            r["description"]
                .as_str()
                .unwrap()
                .starts_with("Tu es chercheur")
        );
    }

    #[test]
    fn spawn_agent_choisit_le_niveau_du_modele() {
        let f = fixture("tier", false);
        let spawn = |task: &str, tier: Option<&str>| {
            let mut a = json!({"profile": "Dev", "task": task});
            if let Some(t) = tier {
                a["tier"] = json!(t);
                if t == "heavy" {
                    a["reason"] = json!("conception de l'architecture");
                }
            }
            // Une place à chaque appel : on ne garde que le dernier agent créé.
            station::update(
                &f.host.db.lock().unwrap(),
                f.a.project_id,
                &station::SettingsPatch {
                    max_agents: Some(4),
                    ..Default::default()
                },
            )
            .unwrap();
            call(&f, &f.tok_a, "spawn_agent", a)
        };
        let (e, s) = spawn("Renomme parse_total en compute_total", None);
        assert!(!e, "{s}");
        assert_eq!(s["tier"], "light");
        // Le paramètre explicite l'emporte sur le classifieur.
        let (e, s) = spawn("Renomme parse_total en compute_total", Some("heavy"));
        assert!(!e, "{s}");
        assert_eq!(s["tier"], "heavy");
        let conn = f.host.db.lock().unwrap();
        let a = agents::get(&conn, s["agentId"].as_i64().unwrap()).unwrap();
        assert_eq!(a.tier.as_deref(), Some("heavy"));
        let p = profiles::get(&conn, a.profile_id.unwrap())
            .unwrap()
            .unwrap();
        let l = profiles::build_launch_routed(
            "claude",
            &p,
            routing::Tier::parse(a.tier.as_deref().unwrap()),
            &routing::Routing::default(),
        );
        assert_eq!(l.args[..2], ["--model", "opus"]);
        drop(conn);
        let (e, _) = spawn("x", Some("enorme"));
        assert!(e);
    }

    #[test]
    fn submit_review_depose_des_commentaires_sur_l_auteur() {
        let f = fixture("review", false);
        let root = f.host.root.clone();
        // Un auteur et un relecteur (autre CLI) dans le projet A.
        let (author, reviewer) = {
            let rp = profiles::list(&f.host.db.lock().unwrap())
                .unwrap()
                .into_iter()
                .find(|p| p.role == Role::Reviewer)
                .unwrap();
            let author = agents::create(
                &f.host.db,
                &root,
                f.a.project_id,
                "auteur",
                Some("claude"),
                None,
            )
            .unwrap();
            let mut r = agents::create(
                &f.host.db,
                &root,
                f.a.project_id,
                "relecteur",
                Some("codex"),
                Some(rp.id),
            )
            .unwrap();
            agents::set_review_of(&f.host.db.lock().unwrap(), &mut r, author.id).unwrap();
            (author, r)
        };
        let tok = f.state.token_for_agent(f.a.project_id, reviewer.id);
        let args = json!({"agentId": author.id, "comments": [
            {"file": "a.txt", "line": 1, "text": "Pourquoi ?", "severity": "important"},
            {"file": "b.txt", "line": 4, "text": "Typo"}
        ]});
        let (e, r) = call(&f, &tok, "submit_review", args);
        assert!(!e, "{r}");
        assert_eq!(r["submitted"], 2);
        {
            let conn = f.host.db.lock().unwrap();
            let l = crate::diff_comments::list(&conn, author.id).unwrap();
            assert_eq!(l.len(), 2);
            assert_eq!(
                (
                    l[0].source.as_str(),
                    l[0].severity.as_str(),
                    l[0].status.as_str()
                ),
                ("codex", "important", "open")
            );
            assert_eq!(l[1].severity, "minor");
            let ev = chat::list(&conn, f.a.project_id).unwrap();
            assert_eq!(ev[0].kind, "review");
        }
        // Données invalides : rien n'est écrit.
        let bad = |c: Value| {
            call(
                &f,
                &tok,
                "submit_review",
                json!({"agentId": author.id, "comments": c}),
            )
        };
        assert!(bad(json!([{"file": "a", "line": 0, "text": "x"}])).0);
        assert!(bad(json!([{"file": "a", "line": 1, "text": "x", "severity": "grave"}])).0);
        assert!(bad(json!([{"file": "a", "line": 2, "text": "ok"}, {"file": "", "line": 1, "text": "x"}])).0);
        // Pas le relecteur de cet agent (l'orchestrateur, ou l'auteur sur lui-même) : refusé.
        let own = f.state.token_for_agent(f.a.project_id, author.id);
        let ok = json!({"agentId": author.id, "comments": [{"file": "a", "line": 1, "text": "x"}]});
        assert!(call(&f, &f.tok_a, "submit_review", ok.clone()).0);
        assert!(raw_call(&f, &own, "submit_review", ok.clone())["error"].is_object());
        // Un agent d'un autre projet reste introuvable.
        assert!(call(&f, &f.tok_b, "submit_review", ok).0);
        assert_eq!(
            crate::diff_comments::list(&f.host.db.lock().unwrap(), author.id)
                .unwrap()
                .len(),
            2
        );
        // L'orchestrateur lit puis envoie les remarques à l'auteur ; le relecteur n'y a pas droit.
        let (e, r) = call(&f, &f.tok_a, "read_review", json!({"agentId": author.id}));
        assert!(!e, "{r}");
        assert_eq!(r["count"], 2);
        assert_eq!(r["comments"][0]["file"], "a.txt");
        assert!(
            raw_call(&f, &tok, "read_review", json!({"agentId": author.id}))["error"].is_object()
        );
        let first = r["comments"][0]["id"].as_i64().unwrap();
        let (e, r) = call(
            &f,
            &f.tok_a,
            "send_review",
            json!({"agentId": author.id, "ids": [first]}),
        );
        assert!(!e, "{r}");
        assert_eq!(
            (r["sent"].as_i64(), r["mode"].as_str()),
            (Some(1), Some("relaunched"))
        );
        let (_, r) = call(&f, &f.tok_a, "read_review", json!({"agentId": author.id}));
        assert_eq!(r["count"], 1);
        let (e, _) = call(&f, &f.tok_b, "send_review", json!({"agentId": author.id}));
        assert!(e);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn revue_sans_remarque_et_relecteur_sans_review_of() {
        let f = fixture("review0", false);
        let root = f.host.root.clone();
        let (author, reviewer) = {
            let rp = profiles::list(&f.host.db.lock().unwrap())
                .unwrap()
                .into_iter()
                .find(|p| p.role == Role::Reviewer)
                .unwrap();
            let pid = f.a.project_id;
            let author =
                agents::create(&f.host.db, &root, pid, "auteur", Some("claude"), None).unwrap();
            // Créé par spawn_agent : `review_of` n'est pas renseigné.
            let r =
                agents::create(&f.host.db, &root, pid, "rel", Some("codex"), Some(rp.id)).unwrap();
            (author, r)
        };
        assert_eq!(reviewer.review_of, None);
        let tok = f.state.token_for_agent(f.a.project_id, reviewer.id);
        let (e, r) = call(
            &f,
            &tok,
            "submit_review",
            json!({"agentId": author.id, "comments": []}),
        );
        assert!(!e, "{r}");
        assert_eq!(
            (r["submitted"].clone(), r["verdict"].clone()),
            (json!(0), json!("ready_to_merge"))
        );
        let conn = f.host.db.lock().unwrap();
        assert_eq!(
            agents::get(&conn, reviewer.id).unwrap().review_of,
            Some(author.id)
        );
        drop(conn);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn task_done_ferme_seulement_les_agents_lances_par_l_app() {
        let f = fixture("done", false);
        let root = f.host.root.clone();
        let pid = f.a.project_id;
        let dev = agents::create(&f.host.db, &root, pid, "dev", Some("claude"), None).unwrap();
        let tok = f.state.token_for_agent(pid, dev.id);
        let (e, r) = call(&f, &tok, "task_done", json!({}));
        assert!(!e, "{r}");
        // Lancé à la main : jamais fermé.
        assert_eq!(r["closing"], json!(false));
        f.host.terminals.mark_auto(dev.id);
        // Auto mais sans session en cours : rien à fermer.
        let (_, r) = call(&f, &tok, "task_done", json!({}));
        assert_eq!(r["closing"], json!(false));
        let _ = std::fs::remove_dir_all(&root);
    }

    fn plan_json() -> Value {
        json!({"tasks": [
            {"id": "T1", "title": "Recherche", "brief": "Cherche les refs", "role": "researcher", "tier": "light"},
            {"id": "T2", "title": "Page", "brief": "Écris la page", "deps": ["T1"]}
        ]})
    }

    #[test]
    fn submit_plan_valide_importe_et_lie_les_taches_aux_agents() {
        let f = fixture("plan", false);
        // Cycle : refusé, rien n'est importé.
        let (e, r) = call(
            &f,
            &f.tok_a,
            "submit_plan",
            json!({"tasks": [
                {"id": "A", "title": "a", "brief": "x", "deps": ["B"]},
                {"id": "B", "title": "b", "brief": "x", "deps": ["A"]}
            ]}),
        );
        assert!(e && r.as_str().unwrap_or_default().contains("Cycle"), "{r}");
        // Profil inconnu et dépendance inconnue.
        assert!(
            call(
                &f,
                &f.tok_a,
                "submit_plan",
                json!({"tasks": [{"id": "A", "title": "a", "brief": "x", "role": "ninja"}]})
            )
            .0
        );
        assert!(
            call(
                &f,
                &f.tok_a,
                "submit_plan",
                json!({"tasks": [{"id": "A", "title": "a", "brief": "x", "deps": ["Z"]}]})
            )
            .0
        );
        let (e, r) = call(&f, &f.tok_a, "submit_plan", plan_json());
        assert!(!e, "{r}");
        assert_eq!(r["ready"], json!(["T1"]));
        assert_eq!(r["auto"], json!(false));
        // Un plan existe déjà : refus sans `replace`.
        assert!(call(&f, &f.tok_a, "submit_plan", plan_json()).0);
        {
            let conn = f.host.db.lock().unwrap();
            let t = crate::taskgraph::list(&conn, f.a.project_id).unwrap();
            assert_eq!(t.len(), 2);
            assert!(
                crate::taskgraph::list(&conn, f.b.project_id)
                    .unwrap()
                    .is_empty()
            );
            let (profile, tier, owner) = crate::taskgraph::hints(&conn, t[0].id);
            assert_eq!(profile.as_deref(), Some("Chercheur"));
            assert_eq!(tier.as_deref(), Some("light"));
            assert_eq!(owner, Some(f.a.agent_id));
        }
        // T2 n'est pas prête ; T1 inconnue ailleurs.
        let (e, _) = call(
            &f,
            &f.tok_a,
            "spawn_agent",
            json!({"profile": "Dev", "task": "go", "taskId": "T2"}),
        );
        assert!(e);
        let (e, _) = call(
            &f,
            &f.tok_a,
            "spawn_agent",
            json!({"profile": "Dev", "task": "go", "taskId": "T9"}),
        );
        assert!(e);
        let (e, r) = call(
            &f,
            &f.tok_a,
            "spawn_agent",
            json!({"profile": "Chercheur", "task": "go", "taskId": "T1"}),
        );
        assert!(!e, "{r}");
        let aid = r["agentId"].as_i64().unwrap();
        let conn = f.host.db.lock().unwrap();
        let t = crate::taskgraph::list(&conn, f.a.project_id).unwrap();
        let t1 = t.iter().find(|x| x.ext_id == "T1").unwrap();
        assert_eq!((t1.status.as_str(), t1.agent_id), ("running", Some(aid)));
        // La fin de l'agent marque la tâche et libère la suivante.
        crate::taskgraph::finish_task(&conn, t1.id, true).unwrap();
        let t = crate::taskgraph::list(&conn, f.a.project_id).unwrap();
        assert_eq!(crate::taskgraph::ready_ids(&t).len(), 1);
        drop(conn);
        // Les autres rôles n'ont pas l'outil.
        assert!(!is_known_tool("nope") && role_allows(Role::Orchestrator, "submit_plan"));
        assert!(!role_allows(Role::Dev, "submit_plan"));
        let _ = std::fs::remove_dir_all(&f.host.root);
    }

    #[test]
    fn ask_user_avec_cle_repond_seul_apres_oui_toujours() {
        let f = fixture("askkey", false);
        let (e, _) = call(
            &f,
            &f.tok_a,
            "ask_user",
            json!({"question": "Je pousse ?", "options": ["Oui", "Non"], "key": "git.push"}),
        );
        assert!(!e);
        {
            let conn = f.host.db.lock().unwrap();
            let l = chat::list(&conn, f.a.project_id).unwrap();
            assert_eq!(l[0].meta.as_ref().unwrap()["key"], "git.push");
            assert_eq!(chat::ask_options(&l[0]), ["Oui", "Non"]);
            crate::vault::set_always(&conn, f.a.project_id, "git.push", true).unwrap();
        }
        assert_eq!(f.host.asks.lock().unwrap().len(), 1);
        // Règle « toujours » : réponse immédiate, pas de question, une ligne discrète.
        let (e, r) = call(
            &f,
            &f.tok_a,
            "ask_user",
            json!({"question": "Je pousse ?", "key": "git.push"}),
        );
        assert!(!e, "{r}");
        assert_eq!(r["answer"], "oui (règle du projet)");
        assert_eq!(f.host.asks.lock().unwrap().len(), 1);
        {
            let conn = f.host.db.lock().unwrap();
            let l = chat::list(&conn, f.a.project_id).unwrap();
            assert_eq!(l.len(), 2);
            assert_eq!(
                (l[1].kind.as_str(), l[1].role.as_str()),
                (chat::KIND_AUTO, chat::ROLE_EVENT)
            );
            // Une autre clé, ou une clé sans règle, pose la question.
        }
        let (_, r) = call(
            &f,
            &f.tok_a,
            "ask_user",
            json!({"question": "Je fusionne ?", "key": "merge"}),
        );
        assert_eq!(r["asked"], json!(true));
        // Règle d'un projet : pas valable pour l'autre.
        let (_, r) = call(
            &f,
            &f.tok_b,
            "ask_user",
            json!({"question": "Je pousse ?", "key": "git.push"}),
        );
        assert_eq!(r["asked"], json!(true));
        // Révoquée : la question revient.
        crate::vault::set_always(
            &f.host.db.lock().unwrap(),
            f.a.project_id,
            "git.push",
            false,
        )
        .unwrap();
        let (_, r) = call(
            &f,
            &f.tok_a,
            "ask_user",
            json!({"question": "Je pousse ?", "key": "git.push"}),
        );
        assert_eq!(r["asked"], json!(true));
        // Clé invalide ignorée.
        let (_, r) = call(
            &f,
            &f.tok_a,
            "ask_user",
            json!({"question": "?", "key": "Pas Valide"}),
        );
        assert_eq!(r["asked"], json!(true));
        let _ = std::fs::remove_dir_all(&f.host.root);
    }

    #[test]
    fn post_message_final_accepte_des_options() {
        let f = fixture("finalopts", false);
        // Un seul libellé : refusé.
        let (e, _) = call(
            &f,
            &f.tok_a,
            "post_message",
            json!({"text": "Fini. Je fusionne ?", "final": true, "options": ["Oui"]}),
        );
        assert!(e);
        let (e, r) = call(
            &f,
            &f.tok_a,
            "post_message",
            json!({"text": "Fini. Je fusionne ?", "final": true,
                   "options": ["Oui, fusionne", " Non ", "", "A", "B", "C"], "key": "merge"}),
        );
        assert!(!e, "{r}");
        {
            let conn = f.host.db.lock().unwrap();
            let l = chat::list(&conn, f.a.project_id).unwrap();
            let m = l.last().unwrap();
            let meta = m.meta.as_ref().unwrap();
            assert_eq!(meta["final"], json!(true));
            assert_eq!(meta["key"], "merge");
            assert_eq!(meta["options"], json!(["Oui, fusionne", "Non", "A", "B"]));
            crate::vault::set_always(&conn, f.a.project_id, "merge", true).unwrap();
        }
        // Règle « toujours » : pas de boutons, réponse automatique.
        let (e, r) = call(
            &f,
            &f.tok_a,
            "post_message",
            json!({"text": "Bilan 2", "final": true, "options": ["Oui", "Non"], "key": "merge"}),
        );
        assert!(!e, "{r}");
        assert_eq!(r["answer"], "oui (règle du projet)");
        let conn = f.host.db.lock().unwrap();
        let l = chat::list(&conn, f.a.project_id).unwrap();
        let meta = l.last().unwrap().meta.as_ref().unwrap();
        assert!(meta.get("options").is_none() && meta["final"] == json!(true));
        drop(conn);
        // Hors final : options ignorées, message posté sans boutons.
        let (e, r) = call(
            &f,
            &f.tok_a,
            "post_message",
            json!({"text": "Question ?", "options": ["Oui", "Non"]}),
        );
        assert!(!e, "{r}");
        let conn = f.host.db.lock().unwrap();
        let l = chat::list(&conn, f.a.project_id).unwrap();
        assert!(l.last().unwrap().meta.is_none());
        drop(conn);
        let _ = std::fs::remove_dir_all(&f.host.root);
    }

    #[test]
    fn post_message_open_valide_le_chemin_et_nomme_l_auteur() {
        let f = fixture("open", false);
        let (e, r) = call(
            &f,
            &f.tok_a,
            "spawn_agent",
            json!({"profile": "Dev", "task": "go", "name": "Dev-circuit"}),
        );
        assert!(!e, "{r}");
        let aid = r["agentId"].as_i64().unwrap();
        let wt = {
            let conn = f.host.db.lock().unwrap();
            PathBuf::from(agents::get(&conn, aid).unwrap().worktree_path)
        };
        std::fs::write(wt.join("programme.html"), "<p>x</p>").unwrap();
        std::fs::write(wt.join("run.exe"), "x").unwrap();
        let tok = f.state.token_for_agent(f.a.project_id, aid);
        // Chemin relatif au worktree de l'agent qui parle.
        let (e, r) = call(
            &f,
            &tok,
            "post_message",
            json!({"text": "Page prête", "open": "programme.html"}),
        );
        assert!(!e, "{r}");
        // Hors projet, exécutable, absent : refusés.
        let outside = std::env::temp_dir().join(format!("psas-out-{}.html", std::process::id()));
        std::fs::write(&outside, "x").unwrap();
        for bad in [
            outside.to_string_lossy().to_string(),
            "run.exe".into(),
            "absent.html".into(),
            "../../../../../x.html".into(),
        ] {
            let (e, _) = call(&f, &tok, "post_message", json!({"text": "x", "open": bad}));
            assert!(e, "{bad}");
        }
        let _ = std::fs::remove_file(&outside);
        // Un fichier du worktree d'un autre projet n'est pas permis.
        let (e, _) = call(
            &f,
            &f.tok_b,
            "post_message",
            json!({"text": "x", "open": wt.join("programme.html").to_string_lossy()}),
        );
        assert!(e);
        let conn = f.host.db.lock().unwrap();
        let l = chat::list(&conn, f.a.project_id).unwrap();
        let m = l.iter().find(|m| m.text == "Page prête").unwrap();
        let meta = m.meta.as_ref().unwrap();
        assert!(meta["open"].as_str().unwrap().ends_with("programme.html"));
        // L'agent enfant parle sous son nom, l'orchestrateur reste sans `from`.
        assert_eq!(meta["from"], "Dev-circuit");
        assert_eq!(meta["fromRole"], "dev");
        drop(conn);
        call(&f, &f.tok_a, "post_message", json!({"text": "Bonjour"}));
        let conn = f.host.db.lock().unwrap();
        let l = chat::list(&conn, f.a.project_id).unwrap();
        assert!(
            l.iter()
                .find(|m| m.text == "Bonjour")
                .unwrap()
                .meta
                .is_none()
        );
        // Ancien message sans `from` : l'auteur est retrouvé à la lecture.
        conn.execute(
            "INSERT INTO chat_messages (project_id, role, text, agent_id, created_at, kind) VALUES (?1, 'orchestrator', 'vieux', ?2, 0, '')",
            rusqlite::params![f.a.project_id, aid],
        )
        .unwrap();
        let l = chat::list(&conn, f.a.project_id).unwrap();
        assert_eq!(
            l.iter()
                .find(|m| m.text == "vieux")
                .unwrap()
                .meta
                .as_ref()
                .unwrap()["from"],
            "Dev-circuit"
        );
        drop(conn);
        let _ = std::fs::remove_dir_all(&f.host.root);
    }

    #[test]
    fn etat_reel_et_avis_de_fin_a_l_orchestrateur() {
        let f = fixture("fin", false);
        let (e, r) = call(
            &f,
            &f.tok_a,
            "spawn_agent",
            json!({"profile": "Dev", "task": "go"}),
        );
        assert!(!e, "{r}");
        let aid = r["agentId"].as_i64().unwrap();
        let noop: crate::terminal::OnChange = Arc::new(|| {});
        let orch = f
            .host
            .terminals
            .spawn_virtual(f.a.project_id, Some(f.a.agent_id), None, &noop)
            .unwrap();
        let child = f
            .host
            .terminals
            .spawn_virtual(f.a.project_id, Some(aid), None, &noop)
            .unwrap();
        let (_, st) = call(&f, &f.tok_a, "get_status", json!({"agentId": aid}));
        assert_eq!(
            (st["state"].as_str(), st["outcome"].as_str()),
            (Some("running"), Some("running"))
        );
        assert!(st["endedAt"].is_null() && st["startedAt"].as_i64().unwrap() > 0);
        // L'agent finit : état figé, heure de fin, issue ; durée = fin - début.
        f.host.terminals.virtual_exit(child.id, 0, &noop);
        for (name, args) in [
            ("get_status", json!({"agentId": aid})),
            ("list_agents", json!({})),
        ] {
            let (_, v) = call(&f, &f.tok_a, name, args);
            let st = if name == "get_status" {
                v
            } else {
                v.as_array()
                    .unwrap()
                    .iter()
                    .find(|a| a["agentId"] == json!(aid))
                    .unwrap()
                    .clone()
            };
            assert_eq!(st["outcome"], "done", "{st}");
            assert_eq!(st["state"], "exited");
            assert!(st["endedAt"].as_i64().unwrap() >= st["startedAt"].as_i64().unwrap());
            assert!(st["durationSecs"].is_u64() && st["elapsed"].is_string());
        }
        // Avis court dans la session de l'orchestrateur, une seule fois.
        let agent = agents::get(&f.host.db.lock().unwrap(), aid).unwrap();
        assert!(chat::notify_parent(
            &f.host.terminals,
            &agent,
            chat::KIND_DONE,
            Some(0),
            None
        ));
        let got =
            String::from_utf8(orch.input.recv_timeout(Duration::from_secs(2)).unwrap()).unwrap();
        assert!(
            got.contains("[station]")
                && got.contains(&format!("agentId={aid}"))
                && got.contains("read_result"),
            "{got}"
        );
        assert!(!chat::notify_parent(
            &f.host.terminals,
            &agent,
            chat::KIND_DONE,
            Some(0),
            None
        ));
        // Arrêt manuel : annoncé « arrêté ».
        assert!(
            chat::end_notice("Dev", 3, chat::KIND_STOPPED, Some(1), 125, None)
                .contains("arrêté après 2 min")
        );
        assert!(chat::end_notice("Dev", 3, chat::KIND_FAILED, Some(1), 5, None).contains("code 1"));
        // Relecteur : le message nomme read_review et send_review.
        let n = chat::end_notice("Rel", 4, chat::KIND_DONE, Some(0), 60, Some((3, 2)));
        assert!(n.contains("2 remarque") && n.contains("read_review") && n.contains("send_review"));
        assert!(
            chat::end_notice("Rel", 4, chat::KIND_DONE, Some(0), 60, Some((3, 0)))
                .contains("Aucune remarque")
        );
        let _ = std::fs::remove_dir_all(&f.host.root);
    }

    #[test]
    fn un_enfant_est_ferme_meme_sans_drapeau_en_memoire() {
        let f = fixture("persist", false);
        let (_, r) = call(
            &f,
            &f.tok_a,
            "spawn_agent",
            json!({"profile": "Dev", "task": "go"}),
        );
        let aid = r["agentId"].as_i64().unwrap();
        // Comme après un redémarrage : le drapeau en mémoire est neuf.
        let fresh = Terminals::default();
        assert!(!fresh.is_auto(aid));
        assert!(crate::terminal::is_app_launched(
            &f.host.db.lock().unwrap(),
            aid
        ));
        assert!(!crate::terminal::is_app_launched(
            &f.host.db.lock().unwrap(),
            f.a.agent_id
        ));
        let _ = std::fs::remove_dir_all(&f.host.root);
    }

    #[test]
    fn propose_lesson_liee_au_projet_puis_acceptee() {
        let f = fixture("lesson", false);
        let (e, r) = call(
            &f,
            &f.tok_a,
            "propose_lesson",
            json!({"text": "Lance pnpm lint avant de finir", "reason": "oublié"}),
        );
        assert!(!e, "{r}");
        assert_eq!(r["status"], "pending");
        let id = r["lessonId"].as_i64().unwrap();
        // Texte manquant ou vide : erreur.
        assert!(call(&f, &f.tok_a, "propose_lesson", json!({})).0);
        assert!(call(&f, &f.tok_a, "propose_lesson", json!({"text": "  "})).0);
        // La leçon est celle du projet A, proposée par son agent ; B n'en a aucune.
        let conn = f.host.db.lock().unwrap();
        let a = crate::lessons::list(&conn, f.a.project_id).unwrap();
        assert_eq!(a.len(), 1);
        assert_eq!((a[0].id, a[0].agent_id), (id, Some(f.a.agent_id)));
        assert!(
            crate::lessons::list(&conn, f.b.project_id)
                .unwrap()
                .is_empty()
        );
        // Événement dans le chat du seul projet A.
        assert_eq!(chat::list(&conn, f.a.project_id).unwrap()[0].kind, "lesson");
        assert!(chat::list(&conn, f.b.project_id).unwrap().is_empty());
        // Acceptation : la règle rejoint rules.md du projet A seulement.
        crate::lessons::accept(&conn, &f.host.root, id, None).unwrap();
        assert_eq!(
            crate::rules::read(&f.host.root, f.a.project_id),
            "- Lance pnpm lint avant de finir\n"
        );
        assert_eq!(crate::rules::read(&f.host.root, f.b.project_id), "");
        drop(conn);
        assert!(f.host.changed.lock().unwrap().contains(&f.a.project_id));
        let _ = std::fs::remove_dir_all(&f.host.root);
    }

    #[test]
    fn spawn_respecte_max_agents() {
        let f = fixture("max", false);
        // 1 orchestrateur déjà présent : max 2 laisse une place.
        station::update(
            &f.host.db.lock().unwrap(),
            f.a.project_id,
            &station::SettingsPatch {
                max_agents: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
        let (e1, _) = call(
            &f,
            &f.tok_a,
            "spawn_agent",
            json!({"profile": "Dev", "task": "un"}),
        );
        assert!(!e1);
        // Seules les sessions en cours comptent : les deux agents « tournent ».
        f.host
            .db
            .lock()
            .unwrap()
            .execute("UPDATE agents SET session_state = 'running'", [])
            .unwrap();
        let (e2, msg) = call(
            &f,
            &f.tok_a,
            "spawn_agent",
            json!({"profile": "Dev", "task": "deux"}),
        );
        assert!(
            e2 && msg.as_str().unwrap().contains("Limite atteinte"),
            "{msg}"
        );
        let n = agents::list(&f.host.db.lock().unwrap(), f.a.project_id)
            .unwrap()
            .len();
        assert_eq!(n, 2);
        // Profil inconnu, orchestrateur interdit, tâche vide.
        let (e, m) = call(
            &f,
            &f.tok_b,
            "spawn_agent",
            json!({"profile": "Zorg", "task": "x"}),
        );
        assert!(e && m.as_str().unwrap().contains("Disponibles"));
        let (e, _) = call(
            &f,
            &f.tok_b,
            "spawn_agent",
            json!({"profile": "Orchestrateur", "task": "x"}),
        );
        assert!(e);
        let (e, _) = call(
            &f,
            &f.tok_b,
            "spawn_agent",
            json!({"profile": "Dev", "task": "  "}),
        );
        assert!(e);
    }

    #[test]
    fn strip_ansi_nettoie_les_sequences() {
        let raw = "\u{1b}[2J\u{1b}[H\u{1b}]0;titre\u{7}\u{1b}[31mrouge\u{1b}[0m \u{1b}[?25lok\r\nligne2\r\u{1b}[Kfinal\r\n\r\n";
        assert_eq!(strip_ansi(raw), "rouge ok\r\nligne2\rfinal\r\n\r\n");
        assert_eq!(tail_lines(raw, 10), "rouge ok\nfinal");
        assert_eq!(tail_lines("a\nb\nc\n", 2), "b\nc");
        assert_eq!(
            tail_lines(&"x".repeat(MAX_CHARS + 50), 5).chars().count(),
            MAX_CHARS
        );
    }

    #[test]
    fn read_result_sans_ansi_sur_un_vrai_terminal() {
        let f = fixture("read", true);
        let (err, spawned) = call(
            &f,
            &f.tok_a,
            "spawn_agent",
            json!({"profile": "Dev", "task": "hello"}),
        );
        assert!(!err, "{spawned}");
        let id = spawned["agentId"].as_i64().unwrap();
        let session = spawned["sessionId"].as_u64().unwrap() as u32;
        let mut answered = false;
        let mut last = Value::Null;
        for _ in 0..750 {
            // ConPTY interroge la position du curseur ; xterm répond en vrai.
            let raw = f.host.terminals.buffer(session).unwrap_or_default();
            if !answered && raw.contains("\u{1b}[6n") {
                let _ = f.host.terminals.write(session, "\u{1b}[1;1R");
                answered = true;
            }
            let (_, r) = call(&f, &f.tok_a, "read_result", json!({"agentId": id}));
            if r["state"] == "exited" {
                last = r;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(last["exitCode"], 0, "{last}");
        let out = last["output"].as_str().unwrap();
        assert!(out.contains("hello"), "{out:?}");
        assert!(!out.contains('\u{1b}'), "{out:?}");
        // Le brut contenait bien des séquences d'échappement.
        assert!(f.host.terminals.buffer(session).unwrap().contains('\u{1b}'));
        assert!(last["diff"]["filesChanged"].is_number());
        let (_, st) = call(&f, &f.tok_a, "get_status", json!({"agentId": id}));
        assert_eq!(st["state"], "exited");
        assert!(st["durationSecs"].is_number());
        // stop_agent sur un agent déjà terminé.
        let (e, s) = call(&f, &f.tok_a, "stop_agent", json!({"agentId": id}));
        assert!(!e && s["stopped"] == false);
    }
}
