# Spec : stations et presets (v2)

Statut : proposition v2, 2026-12-16, à valider. L'étape 1 (presets dans le menu du chat) est livrée. La v1 voyait une station comme « une demande » ; la v2 en fait un **environnement persistant**. Inspiration UI : `orca-recherche.md` (on s'inspire, pas de fork).

**Règle.** Ne rien complexifier : réutiliser l'existant, étendre plutôt qu'ajouter un système. Tout gain de coût annoncé passe d'abord au banc (`docs/BENCH.md`).

## 1. Vocabulaire

| Mot | Sens | Code |
|---|---|---|
| **Station** | Environnement nommé et persistant d'un projet : un orchestrateur, un preset, des skills, une méthode, un budget. Reçoit plusieurs demandes. Sert à comparer skills et méthodes côte à côte sur un même projet. | `src-tauri/src/stations/mod.rs` |
| **Station « Par défaut »** | Créée avec chaque projet (et par migration). Reçoit tout agent lancé hors station. Non supprimable. | colonne `is_default` |
| **Preset** | Fichier TOML de réglages existants (leviers du banc, routage, cache, autonomie). Livré à l'étape 1. | `stations/preset.rs`, `src-tauri/presets/*.toml` |
| **Méthode** | La recette par défaut de la station (`recipes.rs`). Pas de nouveau concept. | `recipes.rs` |
| **Isolation** | L'ex-« station » de `station.rs` : caches, ports, temp, plafonds du projet. | renommage, étape 9 |
| **Espace agent** | La zone centrale qui montre l'agent sélectionné (orchestrateur, dev, relecteur…) en onglets. | `AgentSpace.tsx` |

Branches : toutes les stations d'un projet partagent la branche principale du projet. Seuls les worktrees des agents sont isolés (rien ne change dans `worktree.rs`/`git.rs`).

## 2. Modèle de données

```sql
CREATE TABLE IF NOT EXISTS stations (
  id INTEGER PRIMARY KEY,
  project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  is_default INTEGER NOT NULL DEFAULT 0,
  preset_id TEXT NOT NULL,           -- id du catalogue ; inconnu au chargement = preset par défaut + alerte
  skills TEXT NOT NULL DEFAULT '[]', -- JSON : ids de skills/packs ajoutés aux worktrees de la station
  orch_cli TEXT, orch_model TEXT,    -- NULL = profil orchestrateur du projet
  recipe_id TEXT,                    -- méthode ; NULL = recette par défaut du projet
  budget_usd REAL,                   -- NULL = budget du projet seul
  created_at INTEGER NOT NULL,
  archived_at INTEGER,               -- archivée = hors sidebar, agents gardés dans l'historique
  UNIQUE(project_id, name)
);
CREATE UNIQUE INDEX IF NOT EXISTS stations_one_default ON stations(project_id) WHERE is_default = 1;
ALTER TABLE agents ADD COLUMN station_id INTEGER;  -- motif des migrations de agents.rs
```

- **Calculé, pas stocké** : coût = somme `usage_events` des agents de la station ; état = agrégat `mission::state_of` ; nombre d'agents actifs.
- **Rattachement** (une seule fonction `stations::resolve(conn, project_id, explicit, parent)`) : station explicite si donnée ; sinon celle du `parent_agent_id` (agents créés par MCP `spawn_agent`, relecteurs, best-of) ; sinon la station « Par défaut » du projet. Appelée dans `agents::create`, donc tous les chemins sont couverts.
- **Orchestrateur** : un par station. `send_chat` reçoit `stationId` ; `chat::start_orchestrator` lit CLI, modèle, preset, skills et recette de la station. Le fil de chat reste celui de l'orchestrateur (déjà séparé par orchestrateur).
- **Budget** : `budget.rs` refuse un lancement si le coût de la station dépasse `budget_usd` (même message que le budget jour du projet, qui reste appliqué).
- **Migration** (`stations::init`, idempotente, en transaction) : pour chaque projet sans station par défaut, créer « Par défaut » avec `preset_id` = `project_settings.preset` (le choix actuel du menu) ou le défaut du catalogue ; puis `UPDATE agents SET station_id = <défaut> WHERE station_id IS NULL AND project_id = …`. Deux passages = même résultat (test). `project_settings.preset` n'est plus lu ensuite.

## 3. Commandes Tauri et événements

| Commande | Rôle |
|---|---|
| `stations_list(projectId)` | stations non archivées + coût, état, nb d'agents (calculés en Rust) |
| `station_create(projectId, draft)` | nom unique, preset sélectionnable, skills connues ; renvoie la station |
| `station_update(id, patch)` | nom, preset, skills, CLI/modèle, recette, budget ; vaut pour les prochains lancements |
| `station_archive(id)` | refusée pour « Par défaut » et si un agent tourne |
| `preset_set` / `preset_get` | conservées, mais portent sur la station (`stationId`) au lieu du projet |
| `project_create(name, parent)` | dossier + `git init` + commit initial (fonction existante de `git.rs`) + station par défaut |
| `project_clone(url, parent, folder)` | `git clone` en tâche de fond, progression par événement, puis `add_project` |
| `git_available()` | vérifie git avant création/clonage |

Événements : `stations-changed` (création, mise à jour, archivage, coût), `project-clone-progress {url, phase, done}`, `open-agent {agentId, tab?}` (émis par les notifications Windows et les alertes Rust). `add_project` crée aussi la station par défaut.

## 4. État de sélection partagé

Une seule source de vérité : le reducer existant `hooks/nav.ts`, exposé par un **`NavContext`** (état + `dispatch`) au lieu de callbacks passés de props en props.

- `NavState` gagne `stationId: number | null` ; `agentId` devient l'agent de l'espace (plus « tiroir ») ; `drawerTab` devient `agentTab` ; `sessionId` disparaît (la session se déduit de l'agent).
- Une action `{ type: "open-agent", agentId, tab? }` : retrouve projet et station de l'agent (dans les données déjà chargées), passe en zone Projet, sélectionne. Un hook `useOpenAgent()` l'expose.
- Tous les points d'entrée l'utilisent : sidebar, nœud du graphe, cloche d'alertes, palette (`emitIntent({kind:"diff"})` → `open-agent` onglet diff), mission control, carte de clôture, événement Tauri `open-agent`.
- `select-station` choisit la station et ouvre son orchestrateur. Dernière sélection par projet mémorisée en `localStorage` (comme la catégorie des réglages).

## 5. Interface

**Sidebar** (`Projects.tsx`) : Projet ▸ Stations ▸ agents, rien d'autre.
```
▾ mon-projet                          [+]     ← + = Nouvelle station
   ▾ Par défaut           ● 2   0,12 $
       ◆ orchestrateur                         ← clic = espace agent
       · dev · t1-ecrire-le-test   ●
   ▸ Ponytail             ○     0,03 $         ← repliée (mémorisé)
▸ autre-projet                        [+]
[+ Nouveau projet]
```
Ligne station = nom, pastille d'état (couleurs de `mission`), agents actifs, coût. Les lignes d'agent restent celles d'aujourd'hui. Clic droit station : Modifier (même modale pré-remplie), Archiver.

**Modale « Nouveau projet »** (reprend Orca : écran d'actions, flèches + Entrée, focus sur la 1re action).
```
Ajouter un projet
 ▸ Ouvrir un dossier            dépôt git ou dossier à initialiser     [Entrée]
   Cloner depuis une URL
   Créer un projet vide
─ Cloner ───────────────────────────────────────────
 URL git        [https://github.com/user/repo.git ]  (autofocus)
 Dossier parent [~/PSAS/projets        ] [Choisir]   (pré-rempli si vide)
 Nom du dossier [repo                  ]             (déduit de l'URL, modifiable)
                                  [Retour] [Cloner ⏎]
```
« Créer » : nom + dossier parent. Git vérifié avant (`git_available`, message clair sinon). Dossier non git : confirmation « initialiser un dépôt ? ». Clonage en arrière-plan : la modale se ferme, une ligne « clonage… » avec progression dans la sidebar. Une ligne rappelle : « Une station Par défaut sera créée. »

**Modale « Nouvelle station »** (le « + » du projet).
```
Nouvelle station · mon-projet
 Nom            [ ponytail-test          ]
 Preset         (•) Économe — contexte minimal, petit modèle pour les petites tâches (défaut)
                ( ) Ponytail — réponses et code les plus courts possible
                ( ) Contexte complet — tout le contexte du projet, plus cher
 Méthode        [ Recette du projet ▾ ]
 Skills         [x] ponytail  [ ] rtk  [ ] … (skills du projet et packs)
 Orchestrateur  CLI [ claude ▾ ]   Modèle [ auto ▾ ]
 Budget         [      ] $   (vide = budget du projet)
                                   [Annuler] [Créer ⏎]
```
Presets = `presets_list` (sélectionnables seulement), une ligne de description i18n chacun. CLI/modèle via `ModelSelect`. Créer sélectionne la station et ouvre son orchestrateur.

**Espace agent** : la zone actuelle du chat de l'orchestrateur (`activity-layout`) montre l'agent sélectionné. Le graphe de la station reste à droite.
```
┌ sidebar ┬─ ◆ dev · t1-ecrire-le-test · Ponytail ● ───── ⟳ ┬─ graphe ─┐
│         │ Chat │ Terminal │ Diff │ Aperçu │ Infos         │ (station │
│         │                                                  │  choisie)│
│         │  contenu de l'onglet                             │          │
└─────────┴──────────────────────────────────────────────────┴──────────┘
```
- **Chat** : orchestrateur = `ChatPanel` actuel (menu preset → preset de la station) ; autre agent = messages de cet agent (`post_message`/`ask_user`) filtrés, même composant.
- **Terminal** : le xterm de la session de l'agent (logique de `TerminalPanel`, via l'emplacement `termDock` déjà utilisé par l'onglet Terminal du tiroir). Sans session : bouton « Ouvrir le terminal » (logique `openAgent` de `Projects.tsx`). Un shell libre devient une ligne « terminal » sous sa station, seul onglet Terminal.
- **Diff** (avec revue, comme aujourd'hui `DiffView`), **Aperçu** (`PreviewPanel`), **Infos** (`BackstagePanel`). Reprise (`resume`) dans l'en-tête.
- Supprimés : le panneau de droite (`<aside className="drawer">` et son splitter) et la barre de terminaux du bas.

## 6. Réutilisé / supprimé

**Réutilisé** : `nav.ts` (reducer), `stations/preset.rs` + `presets_list`, `ChatPanel`, `DiffView`, `PreviewPanel`, `BackstagePanel`, le montage xterm de `TerminalPanel`, `ModelSelect`, `Projects.tsx`, `GraphCanvas`, `recipes.rs`, `project_skills.rs`/`skill_packs.rs` (copie de skills par agent, comme `trySkill`), `budget.rs`, `usage_events`, `mission::state_of`, `git.rs` (init + commit initial), `add_project`, `Splitter`, `intents.ts`.

**Supprimé** : `AgentDrawer.tsx` (onglets déplacés), la barre `TerminalPanel` du bas (sa liste d'onglets ; le montage xterm reste), `sessionId` de `NavState`, `project_settings.preset` (migré), les props `onDrawer`/`onActivate`/`onOpenTerminal` remplacées par le contexte.

**Pas ajouté** : pas de branche par station, pas de mémoire partagée entre stations, pas d'éditeur de preset, pas de SSH ni d'import imbriqué (plus tard), pas de `orca.yaml`.

## 7. Étapes

Chaque étape laisse l'app utilisable. Tests E2E : instance `PSAS_INSTANCE=stationsv2`. Parallélisme : **2, 3 et 7 démarrent ensemble** ; après 2 et 3, **4, 5 et 6 en parallèle** (fichiers disjoints ; clés i18n dans un bloc par étape pour des conflits triviaux).

**Étape 1 — Presets dans le menu du chat.** Livrée (`967481a`, `86f6c12`).

**Étape 2 — Table `stations`, migration, rattachement (Rust seul).**
Fichiers : `stations/mod.rs`, `agents.rs` (colonne + `resolve` dans `create`), `mcp/tools.rs` (`spawn_agent` hérite), `chat.rs` (`send_chat`/`start_orchestrator` par station), `budget.rs`, `station.rs` (`preset_*` par station), `projects.rs` (station par défaut à l'ajout), `lib.rs`.
Fin : commandes du §3 (hors projet) ; migration testée sur base avec orchestrateur + enfants + best-of, idempotente ; sous-agent MCP hérite ; budget de station bloque.
Vérif : `cd src-tauri && cargo test -q stations && cargo test -q agents && cargo test -q mcp && cargo clippy -q -- -D warnings`.

**Étape 3 — `NavContext` et `open-agent` (sans changement visuel).**
Fichiers : `hooks/nav.ts`, `App.tsx`, `AlertsBell.tsx`, `CommandPalette.tsx`, `GraphCanvas.tsx`, `MissionControl.tsx`, `Projects.tsx` (appels seulement). `stationId` reste `null` tant que l'étape 2 n'est pas fusionnée.
Fin : chaque point d'entrée ouvre l'agent via `open-agent` ; plus de `onDrawer` passé en props ; contrôle manuel en instance de test.
Vérif : `pnpm -s tsc --noEmit && pnpm -s lint`.

**Étape 4 — Espace agent (après 3).**
Fichiers : `AgentSpace.tsx` (nouveau, en-tête + onglets), `ActivityGraph.tsx` (monte `AgentSpace` à la place de `ChatPanel`/`AgentDrawer`), `ChatPanel.tsx` (prop `agentId`), `TerminalPanel.tsx` (réduit au montage xterm), `App.tsx` (retire la barre du bas), suppression de `AgentDrawer.tsx`, i18n.
Fin : cliquer un agent n'importe où l'ouvre au centre ; plus de panneau droit ni de barre basse ; le terminal d'un agent garde sa sortie en changeant d'onglet ; E2E à jour (`drawer-*` → `agent-tab-*`).
Vérif : `pnpm -s tsc --noEmit && pnpm -s lint`.

**Étape 5 — Sidebar Projet ▸ Stations ▸ agents (après 2 et 3).**
Fichiers : `Projects.tsx`, `hooks/stations.ts` (ressource `stations_list` + `stations-changed`), i18n.
Fin : maquette du §5, repli mémorisé, « + » émet l'intention `newStation`, Archiver/Modifier au clic droit.
Vérif : `pnpm -s tsc --noEmit && pnpm -s lint`.

**Étape 6 — Modale « Nouvelle station » (après 2).**
Fichiers : `NewStationDialog.tsx` (nouveau, consomme l'intention `newStation`, mode édition), `hooks/intents.ts`, i18n.
Fin : création et édition fonctionnent ; preset sélectionnable seul ; nom en double refusé avec message lisible.
Vérif : `pnpm -s tsc --noEmit && cd src-tauri && cargo test -q stations`.

**Étape 7 — Modale « Nouveau projet » (indépendante).**
Fichiers : `projects.rs` (`project_create`, `project_clone`, `git_available`), `NewProjectDialog.tsx`, `Projects.tsx`/`Onboarding.tsx`/`Dashboard.tsx` (bouton → modale), i18n.
Fin : 3 parcours au clavier ; clone en arrière-plan avec progression ; erreurs git lisibles ; station par défaut créée.
Vérif : `cd src-tauri && cargo test -q projects && cd .. && pnpm -s tsc --noEmit`.

**Étape 8 — Envoyer à plusieurs stations (plus tard).** Même demande à 2–4 stations, coût estimé × N, comparaison dans `BestOfPanel` étendu. Spec dédiée si besoin.

**Étape 9 — Vocabulaire : Isolation.** `station.rs` → `isolation.rs`, `presets.rs` → `profile_presets.rs`, i18n « Isolation ». Mécanique, à faire seule (touche 21 fichiers Rust). Vérif : `cd src-tauri && cargo build -q && cargo test -q`.

## 8. Risques

- **Terminal déplacé** : xterm détaché/rattaché perd la sortie ou le focus. Parade : garder le mécanisme `termDock` actuel (un seul montage), test E2E qui change d'onglet pendant une sortie.
- **Régressions E2E** : nombreux `data-testid` du tiroir et de la barre basse. Parade : renommage listé à l'étape 4.
- **Deux stations qui fusionnent sur la même branche** : conflits plus fréquents. Parade : `conflicts.rs` existant, rien de neuf ; à observer.
- **Migration** sur vieilles bases (agents orphelins) : tout agent sans station va dans « Par défaut ».
- **Budget de station + budget du projet** : double refus possible. Parade : le message dit lequel a bloqué.
- **Parallélisme** : étapes 4 et 5 touchent toutes deux l'i18n et `App.tsx` (3 seulement). Parade : fusion dans l'ordre 4 puis 5.

## 9. Questions ouvertes

1. Revue : dans l'onglet Diff comme aujourd'hui, ou onglet « Revue » séparé ?
2. Changer le preset d'une station qui a déjà des agents : autorisé (vaut pour les prochains) ou figé à la création ?
3. Dossier parent par défaut des nouveaux projets : `~/PSAS/projets` ?
4. Une station archivée peut-elle être restaurée, ou l'archive est-elle définitive ?
5. Les shells libres : ligne sous la station, ou sous le projet directement ?
