# Adaptateurs de CLI

Une CLI d'agent se décrit dans un fichier TOML. Les quatre CLI intégrées (`claude`, `codex`, `agy`, `grok`) sont des adaptateurs embarqués (`src-tauri/adapters/*.toml`) ; les vôtres vont dans `<dossier de données>/adapters/*.toml` (Paramètres > CLI d'agents > « Nouvel adaptateur… » crée un modèle commenté et ouvre le dossier). Cliquez sur « Recharger » après chaque modification : les erreurs s'affichent dans le même panneau (fichier, ligne, champ).

Règles :
- l'`id` ne peut pas être celui d'une CLI intégrée ni d'un autre adaptateur ;
- seul `permissions.full_auto` peut contenir un drapeau de contournement des permissions (`--dangerously…`, `bypass…`, `--yolo`, `never`, etc.). Partout ailleurs, un tel argument est refusé au chargement ;
- la détection de connexion teste l'existence de fichiers (relatifs au dossier home) et de variables d'environnement, jamais leur contenu ;
- les parseurs de journaux d'usage restent en Rust : `usage = "claude" | "codex" | "grok" | "none"` choisit celui à réutiliser (`none` par défaut).

## Champs

| Section | Champ | Rôle |
|---|---|---|
| racine | `id`, `name`, `command` | identifiant (minuscules, chiffres, `-`, `_`), nom affiché, exécutable cherché dans le PATH (sans chemin) |
| racine | `version_args`, `usage`, `blended_price` | arguments de version (`["--version"]`), parseur d'usage, prix moyen en $/M tokens pour l'estimation du banc |
| `[auth]` | `files`, `env` | fichiers (relatifs à home) ou variables non vides qui signifient « connecté » |
| `[model]` | `flag`, `light`, `standard`, `heavy`, `suggestions`, `effort_flag` | drapeau modèle, modèle par niveau de tâche (vide = défaut de la CLI), suggestions, drapeau d'effort réglé par niveau |
| `[permissions]` | `ask`, `auto_edit`, `full_auto` | arguments de chaque mode |
| `[instructions]` | `args` ou `file` | gabarit d'arguments (`{text}` brut, `{toml}` chaîne TOML) ou fichier posé dans le worktree (avec en-tête, jamais écrasé) |
| `[prompt]` | `position` (`first`, `last`, `flag`), `flag` | où passer le message initial interactif ; absent = aucun |
| `[resume]` | `args`, `position` (`before`, `after`) | reprise native ; absent = relance avec un brief |
| `[headless]` | `args` (avec `{prompt}`), `output` (`claude`, `codex`, `generic`), `max_turns_flag`, `project_file` | mode non interactif du banc et format de sortie déjà géré ; fichier propre qui importe `AGENTS.md` |
| `[mcp]` | `args`, `env`, `[mcp.file]` | gabarit d'injection (`{url}`, `{token}`, `{file}`) ; vide = aucune injection |

Ordre d'une ligne de commande interactive : modèle, permissions, arguments du profil, consignes, puis config MCP et message initial selon `prompt.position`.

## Exemple complet (CLI fictive)

```toml
# <dossier de données>/adapters/opencode.toml
id = "opencode"
name = "OpenCode"
command = "opencode"
version_args = ["--version"]
usage = "none"

[auth]
files = [".local/share/opencode/auth.json"]
env = ["OPENCODE_API_KEY"]

[model]
flag = "--model"
standard = "anthropic/claude-sonnet"
suggestions = ["anthropic/claude-sonnet", "openai/gpt-5"]

[permissions]
ask = ["--approval", "ask"]
auto_edit = ["--approval", "edits"]
full_auto = ["--approval", "all"]   # seul endroit où un contournement est permis

[instructions]
file = "AGENTS.md"                  # ou args = ["--system", "{text}"]

[prompt]
position = "flag"
flag = "--prompt"

[resume]
args = ["--continue"]
position = "after"

[headless]
args = ["run", "{prompt}", "--format", "json"]
output = "generic"

[mcp]
args = ["--mcp-url", "{url}"]
env = { OPENCODE_MCP_TOKEN = "{token}" }
```

Limites : un adaptateur ne sait pas lire de journaux d'usage (coût et tokens restent à 0 sans `usage` d'une CLI existante) ; les formats de sortie du banc sont ceux déjà parsés ; l'identifiant d'un adaptateur supprimé laisse ses anciens réglages inertes.
