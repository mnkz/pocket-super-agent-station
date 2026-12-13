<p align="center">
  <img src="docs/media/banner.png" alt="Pocket Super Agent Station" width="100%">
</p>

<p align="center">
  <img src="docs/media/logo.svg" alt="" width="72" height="72">
</p>

<h1 align="center">Pocket Super Agent Station</h1>

<p align="center"><strong>Orchestre Claude Code, Codex, Antigravity et Grok depuis une seule app desktop : chaque agent isolé, chaque token mesuré, 92 % de coût en moins par tâche sur notre banc.</strong></p>

<p align="center"><a href="README.md">English version</a></p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-MIT-7b2ff7?style=flat-square&labelColor=0a0612" alt="Licence : MIT"></a>
  <a href="https://github.com/mnkz/pocket-super-agent-station/releases"><img src="https://img.shields.io/github/v/release/mnkz/pocket-super-agent-station?include_prereleases&style=flat-square&labelColor=0a0612&color=ff2e88" alt="Release"></a>
  <img src="https://img.shields.io/badge/platform-Windows-ffb000?style=flat-square&labelColor=0a0612" alt="Platform: Windows">
</p>

<p align="center">
  <img src="docs/media/demo.gif" alt="Démo : création d agents, graphe, historique, coût en %" width="880">
</p>

Une app desktop légère (Tauri 2, cœur en Rust, interface React), native sous Windows. Elle pilote Claude Code, Codex, Antigravity (`agy`) et Grok CLI. Chaque agent travaille dans son propre worktree git, à l'intérieur d'une « station » de projet qui a ses caches, son dossier temporaire et ses ports. Architecture : [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) (en anglais). Toute la documentation : [docs/README.md](docs/README.md).

## Captures (données de démonstration)

<table>
<tr>
<td width="50%"><img src="docs/media/shot-graph.png" alt="Graphe d'activité : qui travaille sur quoi, coût en % du quota"><br><sub>Graphe d'activité : qui travaille sur quoi, coût en % du quota</sub></td>
<td width="50%"><img src="docs/media/shot-mission.png" alt="Mission control : tous les agents, une question en attente"><br><sub>Mission control : tous les agents, une question en attente</sub></td>
</tr>
<tr>
<td width="50%"><img src="docs/media/shot-history.png" alt="Historique : chaque agent d'un projet, même supprimé"><br><sub>Historique : chaque agent d'un projet, même supprimé</sub></td>
<td width="50%"><img src="docs/media/shot-terminals.png" alt="Terminaux intégrés, un par agent"><br><sub>Terminaux intégrés, un par agent</sub></td>
</tr>
</table>

## Sous le capot

<img src="docs/media/under-the-hood.png" alt="Sous le capot : vous, la fenêtre de l'app, le cœur Rust, le serveur MCP local, les stations par projet et les worktrees par agent, les vraies CLI" width="100%">

- Vous parlez à la fenêtre de l'app ; un cœur Rust lance les vraies CLI dans des pseudo-terminaux, chaque agent dans son propre worktree git sur une branche `psas/`.
- Chaque projet a une station : caches de paquets et de modèles (isolés, partagés ou désactivés), dossier temporaire et ports. Les agents d'un projet partagent le dépôt, la base et le quota ; worktree, branche, ports et session restent privés.
- Un serveur local sur `127.0.0.1` reçoit les appels MCP des agents, le coût en direct et le quota. Les secrets restent dans le coffre du système. Détails dans [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) (en anglais).

## Pourquoi c'est différent

- **Économie de tokens mesurée, appliquée par défaut.** Les agents démarrent avec un contexte minimal, et avec un effort et un modèle choisis selon le niveau de la tâche. Sur notre banc (7 tâches, 133 exécutions réelles sur Claude Code), le coût par tâche baisse de 92 %, tous les critères de réussite restant respectés. Voir [Banc de mesure](#banc-de-mesure).
- **Un orchestrateur, plusieurs CLI.** Un agent orchestrateur délègue le travail à Claude Code, Codex, Antigravity et Grok par un serveur MCP local. En plus : relecture croisée entre CLI, best-of-N sur plusieurs CLI, graphe de tâches importé d'un PRD, et mode nuit qui démarre au prochain reset du quota.
- **Chaque agent isolé.** Son propre worktree git et sa propre station : caches, dossier temporaire, dépendances et ports bien rangés, pour que des agents en parallèle ne se marchent pas dessus et ne remplissent pas le disque.
- **Coût en part de ton vrai quota, pas en dollars.** Les sessions lancées par l'app remontent la vraie consommation de ton quota sur 5 h et sur la semaine. Le pourcentage passe en premier, l'estimation en $ à côté.
- **On voit tout.** Graphe d'activité en direct, historique de chaque demande et de chaque agent (même supprimé), terminaux intégrés, mission control.
- **Sécurisé et local.** Secrets masqués dans les terminaux et gardés dans le coffre d'identifiants du système, skills et serveurs MCP audités avant installation, préréglages d'autonomie pour borner ce qu'un agent peut faire, et aucune donnée ne quitte ta machine.

## Ce qui marche aujourd'hui

Tout ce qui suit est implémenté et testé de bout en bout sous Windows. Les manques connus sont listés dans la [feuille de route](docs/ROADMAP.md).

| Brique | Ce qu'elle fait |
|---|---|
| Projets | Ajouter un dossier ou un repo. Réglages par projet, dont le nombre maximal d'agents (1 à 4). Données dans un fichier SQLite local. |
| Détection des CLI | Trouve `claude`, `codex`, `agy` (Antigravity) et `grok` dans le PATH, avec la version et l'état de connexion. Barre de statut en bas de la fenêtre. |
| Agents et worktrees | Chaque agent reçoit un worktree git et une branche `psas/<nom>-<id>`. Son terminal s'ouvre dans ce worktree. |
| Terminaux | Plusieurs terminaux intégrés (PTY + xterm.js). La sortie est gardée en tampon et rejouée quand on change d'onglet. |
| Graphe d'activité et diffs | Vue en direct de qui travaille sur quoi. Diff de chaque worktree par rapport à sa merge-base, fichiers non suivis compris. |
| Tokens, coût et quotas | Lit les journaux locaux de Claude Code et de Codex : tokens et coût par tâche, agent et projet, plus des jauges de quota. Les journaux d'Antigravity et de Grok CLI ne sont pas encore lus. |
| Notifications | Notification système quand un agent finit, semble attendre une réponse ou consomme anormalement. |
| Stations isolées | Chaque terminal reçoit son `TEMP`, ses caches npm/pnpm/yarn, pip/uv, Hugging Face, Torch et XDG (isolés ou partagés, par famille) et un bloc de ports (`PORT`, `PSAS_PORTS`). |
| Disque et nettoyage | Espace disque par projet. Plan de nettoyage avec confirmation, limité aux dossiers de l'app, worktrees et stations orphelins compris. |
| Profils par rôle | Profils intégrés orchestrateur, dev, relecteur et testeur. Un profil fixe la CLI, le modèle, le mode de permission et les consignes, par les drapeaux natifs de chaque CLI. Les skills installées sont listées (lecture seule). |
| Orchestrateur MCP | Un serveur MCP local (HTTP sur 127.0.0.1, un jeton par orchestrateur, limité à son projet). Outils : `spawn_agent`, `list_agents`, `get_status`, `read_result`, `send_input`, `stop_agent` et d'autres. Injecté automatiquement pour Claude Code et Codex. |
| Chat | On parle à l'orchestrateur. Il répond par MCP (`post_message`, `ask_user`). Le lancement, la fin et l'échec des agents apparaissent dans le fil. |
| Tableau de bord | Tokens par CLI sur 7 ou 30 jours, commits, projets les plus actifs, quotas et disque. |
| Banc de mesure | Des tâches fixes lancées avec la CLI brute et avec chaque levier de la station (contexte minimal, effort, routage du modèle, prompt court). Compare coût, tokens, durée et taux de réussite. Export Markdown. |
| Écrans de confiance | L'écran « faire confiance à ce dossier » de chaque CLI est détecté et géré par projet. Les saisies sont retenues tant que la CLI n'est pas prête. |
| Fin de tâche | Les agents lancés automatiquement appellent `task_done`, puis leur session se ferme. Les agents lancés à la main ne sont jamais fermés. |
| Historique | Tous les agents d'un projet, même supprimés, regroupés par demande, avec durée, résultat et coût. |
| Colonne Terminaux | Les terminaux ouverts qui ne sont pas des agents : état, port local détecté, dernière ligne (secrets masqués). |
| Coûts en % du quota | Les sessions Claude Code lancées par l'app remontent le vrai % du quota 5 h et hebdo : les coûts s'affichent en % du quota et en $. |
| Effort et contexte par profil | Un profil règle l'effort de raisonnement et un contexte minimal (`--strict-mcp-config`, outils intégrés seulement), par défaut selon le niveau de la tâche. |
| Langues | Interface en français et en anglais. |

## Banc de mesure

Toute promesse d'économie de tokens doit d'abord passer le banc intégré. Il copie un dépôt de test fixe pour chaque exécution, lance la CLI en mode headless avec les drapeaux de chaque variante (lus dans des adaptateurs TOML déclaratifs), collecte tokens et coût, puis vérifie la réussite automatiquement. Cœur Rust, Tauri 2, SQLite.

```mermaid
flowchart TD
    A["Suite de tâches<br/>7 tâches, dépôt fixture"] --> B["Matrice<br/>CLI × variante × répétition"]
    B --> C["Copie neuve du dépôt<br/>à chaque exécution"]
    C --> D["CLI lancée en mode headless<br/>drapeaux de la variante lus dans l'adaptateur TOML"]
    D --> E["Tokens collectés<br/>sortie JSON de la CLI, sinon journaux locaux"]
    E --> F["Critère de réussite automatique<br/>tests, recherche de texte, mutations"]
    F --> G[("SQLite")]
    G --> H["Statistiques<br/>moyenne, écart, coût"]
    H --> I["Vue Banc dans l'app"]
    H --> J["Page publique"]
```

Derniers vrais runs (Claude Code, 7 tâches, 133 exécutions réelles au total) :

- Référence (CLI telle quelle) : 0,254 $ par tâche.
- Contexte minimal seul : **−65 % à −67 %**, sans échec.
- Réglage par défaut (contexte minimal, effort et modèle selon le niveau de la tâche) : **0,020 $ par tâche, −92 %, 14/14**.
- Suite indépendante (ponytail, 19 tâches) : **−81 %**, 19/19, même réussite. Ponytail évalué, non retenu : utile sur une CLI brute (−31 %), sans gain avec nos réglages.
- Vrais tickets (SWE-bench Verified, 8 tickets `requests`) : **−75 %**, 8/8, même réussite (voir plus bas).
- Limites : tâches petites, critères binaires, une seule CLI mesurée (Claude Code). Un premier run à une répétition ne montrait aucune économie ; il reste dans le fichier du banc.

<p align="center"><img src="docs/media/shot-bench.png" alt="Page du banc : coût par tâche, référence contre réglage par défaut (données de démonstration)" width="100%"><br><sub>Page du banc : coût par tâche, référence contre réglage par défaut (données de démonstration)</sub></p>

**Qu'est-ce que SWE-bench ?** C'est le benchmark de référence des agents de code. Sa version Verified réunit 500 vrais tickets GitHub de projets open source connus, relus à la main pour écarter les ambigus. L'agent reçoit la description du bug et le code de l'époque. Le harnais officiel applique ensuite son correctif dans Docker et lance les tests écrits par les mainteneurs : un ticket est résolu seulement si les tests qui échouaient passent et que rien d'autre ne casse. Cela compte parce que c'est indépendant : nous ne l'avons pas écrit.

Résultat : sur 8 tickets `requests`, le réglage par défaut coûte 0,062 $ par ticket contre 0,244 $ pour la CLI brute (**−75 %**), 8/8 résolus dans les deux cas. Nuance : 8 tickets sur 500, et la notation a été adaptée (un httpbin local remplace le vrai, 4 tests exigeant le vrai HTTPS retirés). À lire pour comparer nos réglages entre eux, pas comme un score de classement.

Réponse en un graphique, tableau des réglages, méthode (pipeline, les 7 tâches), chiffres complets et limites : [docs/BENCH.md](docs/BENCH.md). Rapport : [docs/reports/2026-12-fr.md](docs/reports/2026-12-fr.md).

## Comment il économise des tokens

- **Contexte minimal.** Le contexte de base de la CLI (serveurs MCP globaux, outils inutilisés, sections dynamiques du prompt) est relu à chaque tour. Les agents démarrent sans lui, skills gardées. Environ −65 %.
- **Niveau de la tâche.** Les tâches légères vont sur Haiku avec un effort bas, les standard sur Sonnet avec un effort moyen, les lourdes sur Opus. Avec le contexte minimal : −92 %.
- **Fin de tâche.** Les agents lancés automatiquement appellent `task_done` et leur session se ferme.

Aujourd'hui cela vaut pour les agents Claude Code ; Codex, agy et grok n'ont pas encore d'équivalent. Détails et limites : [docs/reports/2026-12-fr.md](docs/reports/2026-12-fr.md).

## Comparatif

Les faits viennent de notre veille du 2026-12-11. « À vérifier » veut dire que notre veille ne couvre pas le point. Les corrections sont bienvenues.

| Outil | Forme | Windows | CLI d'agents | Coût en $ | Isolation de l'environnement | Où il est en avance sur nous |
|---|---|---|---|---|---|---|
| **Ce projet** | Desktop (Tauri) | Oui (seule plateforme testée) | Claude Code, Codex, Antigravity (agy), Grok CLI | Claude Code et Codex, depuis les journaux locaux | Caches, temp, ports, variables par station. Pas de sandbox de processus. | — |
| **Orca** | Desktop + mobile, Electron, MIT | Oui (aussi macOS, Linux) | 10+ | Non (suit les quotas et l'heure de reset) | Non | Plus de CLI, SSH, navigateur intégré, app mobile, bots Slack/Linear/GitHub |
| **Conductor** | Desktop, code fermé | Non (macOS seul) | À vérifier | Non | Ports seulement (`CONDUCTOR_PORT`) | Script de setup par workspace, commentaires sur le diff |
| **Claude Squad** | Interface terminal, AGPL | Exige tmux | Claude, Codex, Gemini, Aider, Amp | Non | À vérifier | Très léger, prise en charge d'Aider et d'Amp |
| **opcode** | Desktop (Tauri), AGPL | À vérifier | Claude Code seul | Oui, coût API en temps réel par modèle, projet et période | À vérifier | Détail du coût plus fin pour Claude Code |
| **Emdash Classic** | Desktop, Apache-2.0 | Oui (aussi macOS, Linux) | 9 détectées | Annoncé pour sa version cloud seulement | À vérifier | SSH/SFTP avec trousseau, plus de CLI. Désormais en maintenance. |

## Installation

### Installateur Windows (par utilisateur, sans droits administrateur)

Télécharge l'installateur (`*-setup.exe`) depuis la [dernière release](https://github.com/mnkz/pocket-super-agent-station/releases/latest), ou lance une ligne dans PowerShell :

```powershell
irm https://raw.githubusercontent.com/mnkz/pocket-super-agent-station/main/scripts/install.ps1 | iex
```

Le script ([scripts/install.ps1](scripts/install.ps1)) télécharge le dernier installateur NSIS de la release GitHub, vérifie son SHA-256 d'après le fichier `SHA256SUMS` publié dans la release, puis l'installe pour l'utilisateur courant. Lis-le avant de le passer à `iex`. L'installateur n'a pas de certificat Authenticode : Windows SmartScreen peut avertir à la première installation (« Informations complémentaires », puis « Exécuter quand même »).

Il te faut aussi au moins une CLI d'agent installée et connectée (Claude Code, Codex, Antigravity ou Grok CLI) et Git dans le PATH.

### Depuis les sources (Windows)

Prérequis :
- les [prérequis de Tauri 2](https://v2.tauri.app/start/prerequisites/) pour Windows (Microsoft C++ Build Tools, WebView2) ;
- Rust stable, 1.85 ou plus récent (le crate utilise l'édition 2024) ;
- Node.js et pnpm 9 (`corepack enable` prend la version épinglée) ;
- Git dans le PATH (les worktrees passent par la CLI git) ;
- au moins une CLI d'agent installée et connectée : Claude Code, Codex, Antigravity (agy) ou Grok CLI.

```sh
git clone https://github.com/mnkz/pocket-super-agent-station.git
cd pocket-super-agent-station
pnpm install
pnpm tauri dev
```

Les builds debug contiennent une CLI factice : on peut essayer le banc sans consommer de quota.

### Gestionnaires de paquets

- winget et Scoop : les gabarits de manifestes sont dans [packaging/](packaging/) ; pas encore publiés.

### Mises à jour

Paramètres > À propos > « Rechercher une mise à jour ». Les mises à jour sont signées et vérifiées avant l'installation. Désactivé par défaut : aucune vérification au démarrage sauf si tu actives « Vérifier les mises à jour au démarrage ».

## Page du banc

Le banc mesuré ([docs/BENCH.md](docs/BENCH.md)) peut être publié en page statique : `pnpm bench:site` écrit `site/index.html` (autonome, chiffres agrégés seulement). Le workflow manuel `pages.yml` la publie sur GitHub Pages. Étapes de release pour le mainteneur : [docs/RELEASE.md](docs/RELEASE.md).

## Feuille de route

Les jalons M0 à M14 sont faits (voir [docs/ROADMAP.md](docs/ROADMAP.md)). Ensuite : des runs du banc sur Codex, agy et Grok, les mêmes économies pour ces CLI, des paquets winget et Scoop, des builds macOS et Linux.

## Guides de migration

Certains outils de la catégorie ont fermé ou sont arrêtés. Si tu en utilisais un, ces guides d'une page font la correspondance des concepts et listent ce qui manque encore ici. Ils sont en anglais.

- [Depuis Vibe Kanban](docs/guides/from-vibe-kanban.md)
- [Depuis Crystal](docs/guides/from-crystal.md)
- [Depuis Terragon](docs/guides/from-terragon.md)
- [Depuis Jules](docs/guides/from-jules.md)

## Vie privée

- Tout tourne sur ta machine. L'app n'a aucune télémétrie. Ses seules fonctions réseau sont la bibliothèque de skills et la recherche de mise à jour, toutes deux optionnelles (bibliothèque désactivée par défaut ; la recherche ne part qu'au clic sur « Rechercher une mise à jour » ou si tu actives la vérification au démarrage, désactivée par défaut) : elles n'envoient de requêtes qu'à GitHub (api.github.com, raw.githubusercontent.com, releases de github.com), sans compte ni donnée personnelle. L'app n'écoute que sur son serveur MCP local, en 127.0.0.1. Seules les CLI d'agents parlent à leurs fournisseurs, comme elles le font sans nous.
- Les journaux de Claude Code et de Codex ne sont lus que pour compter les tokens et calculer le coût. Ils ne sont jamais modifiés ni envoyés.
- Le serveur MCP n'écoute que sur 127.0.0.1, exige un jeton et refuse les origines non locales.
- Les données (projets, agents, consommation, chat, résultats du banc) sont dans un fichier SQLite du dossier de données de l'app.

## Contribuer

Le projet est jeune. Les issues, rapports de bug et corrections du comparatif sont bienvenus.

- La logique métier est en Rust (`src-tauri/`). L'interface React (`src/`) ne fait qu'afficher.
- Les textes d'interface vont dans les fichiers i18n (français et anglais), jamais en dur.
- TypeScript en mode strict, sans `any`.
- Avant une pull request : `pnpm lint`, `pnpm build`, puis dans `src-tauri/` : `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`. Le workflow de CI est manuel pour l'instant : lance ces commandes en local.

## Licence

Licence : [MIT](LICENSE).
