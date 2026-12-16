# Spec : stations et presets

Statut : proposition, 2026-12-15. Aucun code n'est écrit avant validation.

**Problème.** « Station » désigne aujourd'hui trois choses : l'app, l'environnement isolé d'un projet (`station.rs` : caches, ports, temp, réglages du projet) et le serveur MCP. On ne voit jamais une station à l'écran. Les réglages qui font baisser le coût (variantes du banc) ne sont choisissables qu'au banc.

**Règle de la spec.** Ne rien complexifier : réutiliser l'existant, étendre plutôt qu'ajouter un système. Un preset ne contient que des réglages qui existent déjà. Tout gain annoncé passe d'abord au banc (`docs/BENCH.md`).

## 1. Vocabulaire

| Mot | Sens | Où dans le code |
|---|---|---|
| **Station** | Une exécution visible : un preset appliqué à une demande, dans un projet, avec son orchestrateur et ses agents. Elle naît à l'envoi de la demande, se termine quand ses agents sont clôturés, puis passe dans l'historique. | Nouveau : `src-tauri/src/stations/` |
| **Preset** | Fichier TOML versionné qui regroupe des réglages existants. Une variante du banc = un preset. | Nouveau : `src-tauri/presets/*.toml`, `stations/preset.rs` |
| **Isolation** | L'ex-« station » du projet : caches, ports, temp, plafond d'agents, budgets, autonomie. | `station.rs` renommé `isolation.rs` (voir ci-dessous) |
| **Stations sœurs** | N stations lancées sur la même demande avec des presets différents, pour comparer. | Extension de `bestof.rs` |
| L'app, le serveur MCP | Gardent leur nom (« Pocket Super Agent Station », serveur MCP de l'app). L'interface dit « l'app », plus « la station », pour ces deux sens. | i18n seulement |

**Renommage Rust.** `station.rs` → `isolation.rs` est mécanique (65 références `station::` dans 21 fichiers, un `sed` + `cargo build`) : on le fait, sinon le nouveau module `stations/` et l'ancien `station.rs` se confondent. On **garde** : la table SQLite `project_settings`, le type `StationSettings` (renommé en alias `IsolationSettings` seulement si le diff reste mécanique), le dossier disque `<app_data>/stations/<id>/` et les variables d'environnement déjà injectées. Les renommer casserait les worktrees, caches et terminaux existants pour aucun gain visible.

**Collision « preset ».** `presets.rs` existe déjà (catalogue de profils d'agent, UI « Presets d'agent »). Son libellé devient « Profils prêts à l'emploi » (i18n), le fichier devient `profile_presets.rs`. Le mot « preset » est réservé aux presets de station.

## 2. Format du preset

TOML (crate `toml` déjà en dépendance). Un fichier par preset. Chaque champ correspond à un réglage existant ; un champ absent = le réglage du projet s'applique (rien ne change).

| Champ | Réglage existant réutilisé |
|---|---|
| `cli`, `model` | `profiles` (CLI et modèle de l'orchestrateur et des devs) ; `model = "auto"` = routage |
| `[routing]` | `routing::Routing` (modèle et effort par niveau, `tier_routing`) |
| `levers` | `bench/variants.rs` `LEVERS` : `lean`, `leanSkills`, `bare`, `effort`, `shortPrompt`, `ponytail`, `compact`, `sharedCache`, … |
| `skills` | skills et packs du projet (`project_skills.rs`, `skill_packs.rs`), ex. `ponytail`, `rtk` |
| `[cache]` | `station::Modes` (node, python, models, xdg, tmp : `isolated` / `shared` / `off`) |
| `recipe` | recette par défaut (`recipes.rs`) |
| `autonomy` | `profiles::Autonomy` (`cautious` / `balanced` / `autonomous`), plafonnée par l'isolation du projet |
| `hidden` | Preset de banc seulement (ex. `baseline`, `model-light`) : absent du menu |
| `default` | Un seul preset l'a : le meilleur mesuré au banc |

Exemple, `src-tauri/presets/lean-effort-routed.toml` (le défaut actuel de production) :

```toml
id = "lean-effort-routed"
name = "Économe"                       # libellé du menu (clé i18n si commence par "preset.")
description = "Contexte minimal, effort par niveau, modèle léger pour les petites tâches"
default = true
measured = "BENCH.md run 5 : -92 % de coût, 14/14"

cli = "claude"
model = "auto"                          # le routage choisit
levers = ["lean", "effort", "sharedCache", "tierRouting"]
skills = []
autonomy = "balanced"

[routing]
tier_routing = true

[cache]
node = "shared"
python = "shared"
```

Où vivent les presets :
- **Intégrés** : `src-tauri/presets/*.toml`, embarqués par `include_str!`. Ce sont les variantes du banc. `bench::variants::variants()` les lit au lieu de sa liste en dur : une seule source.
- **Du projet** (étape 6, optionnel) : `<dépôt>/.psas/presets/*.toml`, versionnés avec le code. Même format, validés au chargement (leviers et skills inconnus = erreur lisible).

Le preset ne s'écrit jamais dans `project_settings` : il s'applique au lancement des agents de sa station, par-dessus les réglages du projet. L'isolation garde le dernier mot (plafond d'autonomie, budgets durs, plafond d'agents).

## 3. Modèle de données (SQLite)

Une table, une colonne. Rien d'autre.

```sql
CREATE TABLE IF NOT EXISTS stations (
  id INTEGER PRIMARY KEY,
  project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  preset_id TEXT NOT NULL,          -- id du fichier TOML
  preset_toml TEXT NOT NULL,        -- copie figée au lancement (le fichier peut changer ensuite)
  request TEXT NOT NULL,            -- la demande envoyée
  bestof_group INTEGER REFERENCES bestof_groups(id), -- stations sœurs, NULL si seule
  created_at INTEGER NOT NULL,
  ended_at INTEGER                  -- NULL = en cours ; renseigné = historique
);
ALTER TABLE agents ADD COLUMN station_id INTEGER;  -- même motif que les migrations de agents.rs
```

- **Coût, durée, état** : calculés, pas stockés. Coût = somme de `usage_events` des agents de la station (déjà fait par agent) ; état = agrégat de `mission::state_of` des agents ; durée = `ended_at - created_at`.
- **Rattachement** : l'orchestrateur créé à l'envoi d'une demande reçoit le `station_id` ; un agent créé par MCP (`spawn_agent`) hérite du `station_id` de son `parent_agent_id`. Un agent lancé à la main hors demande crée sa propre station avec le preset par défaut.
- **Fin** : quand le dernier agent de la station est clôturé (`history::record_end`), `ended_at` est posé. `history` garde ses lignes par agent ; la vue Historique les groupe par `station_id`.
- **Migration** (dans `stations::init`, idempotente) : pour chaque agent sans `station_id` et sans parent, créer une station `preset_id = "legacy"`, `request` = brief de l'agent (ou nom), `created_at` = celui de l'agent, `ended_at` = date de fin si l'agent est clôturé ; puis propager le `station_id` aux descendants par `parent_agent_id`. Les candidats d'un `bestof_group` existant deviennent chacun une station, liées par `bestof_group`. `legacy` est un preset caché vide (= réglages du projet), donc rien ne change pour eux.

## 4. Interface

**Menu preset.** Dans le champ d'envoi de la demande (chat de l'orchestrateur), un petit menu à côté du bouton Envoyer : nom du preset par défaut, puis la liste (nom, description, ligne `measured`). Fermé, il montre seulement le nom du défaut. Qui ne l'ouvre pas ne voit aucun changement de comportement. Une option « Comparer sur… » permet de cocher 2 à 4 presets ; le bouton devient « Lancer 3 stations » et affiche le coût estimé × N avant le lancement (estimation existante du coût par tâche, sinon moyenne du banc du preset).

**Sidebar** (`Projects.tsx`) :
```
Projet
  ▾ Économe  ● en cours   0,04 $
      orchestrateur
      dev · t1-ecrire-le-test
      relecteur
  ▸ Ponytail ● fini       0,02 $   ← repliée
```
Station = nom du preset, pastille d'état (couleurs de `mission`), coût total, repliable. Les agents dessous restent les lignes actuelles (clic = tiroir de l'agent). Les stations finies quittent la sidebar et vont dans l'Historique, groupées par station.

**Comparaison.** Des stations sœurs sont regroupées sous une ligne « Comparaison · 3 stations ». Bouton « Comparer » : tableau côte à côte, une colonne par station (preset, coût, durée, contrôles = tests de `bestof_tests` et vérifs de recette, diff). « Garder celle-ci » appelle `bestof::pick` (fusion de la branche choisie, clôture des autres). C'est `BestOfPanel` étendu à des stations au lieu d'agents.

**Isolation.** Dans les réglages du projet, la section « Station » devient « Isolation » (clés i18n fr/en `settings.station*`). Aucun changement de comportement.

## 5. Réutilisé / supprimé

**Réutilisé** : `bench/variants.rs` (leviers et leur application), `routing.rs`, `lean.rs`, `profiles::Autonomy`, `station::Modes`, `recipes.rs`, `project_skills.rs` / `skill_packs.rs`, `bestof.rs` (groupes, tests, `best_candidate`, `pick`), `usage_events` pour le coût, `mission::state_of` pour l'état, `history.rs`, `BestOfPanel.tsx`, `Projects.tsx`, la mémoire par worktree (une station = ses worktrees, donc mémoire isolée) et les règles du projet (`rules.rs`, `lessons.rs`), seules partagées entre stations.

**Supprimé** : la liste en dur des variantes dans `bench/variants.rs::variants()` (remplacée par la lecture des TOML) ; le mot « station » pour l'isolation et pour l'app dans l'i18n ; à terme, le panneau Best-of séparé s'il est entièrement couvert par la comparaison de stations (étape 5).

**Pas ajouté** : pas de moteur de presets, pas d'héritage entre presets, pas d'éditeur de preset dans l'UI (on édite le TOML), pas de mémoire partagée entre stations.

## 6. Étapes

Chaque étape est livrable seule et laisse l'app utilisable.

**Étape 1 — Les variantes du banc deviennent des presets choisissables.**
Fichiers : `src-tauri/presets/*.toml` (une par variante, `hidden` pour baseline et `model-*`), `src-tauri/src/stations/preset.rs` (parse, catalogue, `default`), `bench/variants.rs` (lit le catalogue), commande `presets_list`, menu dans `ChatPanel.tsx`, i18n fr/en. Le preset choisi s'applique à l'orchestrateur lancé et à ses agents (passé dans le brief de lancement, pas encore de table).
Fin : le menu liste les presets, le défaut est `lean-effort-routed`, le banc produit les mêmes plans qu'avant pour chaque variante (test d'égalité), un preset choisi change bien les arguments de lancement.
Vérif : `cd src-tauri && cargo test -q bench && cargo test -q preset && cargo clippy -q -- -D warnings && cd .. && pnpm -s tsc --noEmit`.

**Étape 2 — Vocabulaire : Isolation.**
Fichiers : `station.rs` → `isolation.rs` (+ 21 fichiers `use`), `presets.rs` → `profile_presets.rs`, i18n fr/en (« Isolation », « Profils prêts à l'emploi », « l'app »), `docs/ARCHITECTURE.md`.
Fin : plus aucune occurrence de « station » au sens isolation dans l'i18n ; base et dossiers disque inchangés.
Vérif : `cd src-tauri && cargo build -q && cargo test -q && cd .. && pnpm -s tsc --noEmit && grep -ci station src/i18n/fr.json`.

**Étape 3 — Table `stations` et rattachement des agents.**
Fichiers : `stations/mod.rs` (table, migration, création à l'envoi, héritage par parent, fin), `agents.rs` (colonne), `mcp/` (`spawn_agent` hérite), `history.rs` (pose `ended_at`).
Fin : toute demande crée une station ; un sous-agent MCP hérite de sa station ; migration testée sur une base avec orchestrateur + enfants + groupe best-of, idempotente.
Vérif : `cd src-tauri && cargo test -q stations && cargo test -q agents`.

**Étape 4 — Sidebar Projet > Station > agents, historique groupé.**
Fichiers : `Projects.tsx`, `HistoryView.tsx`, commande `stations_list` (coût et état calculés en Rust), i18n.
Fin : sidebar conforme au §4, repli mémorisé, stations finies dans l'Historique ; test E2E en instance `PSAS_INSTANCE=stations` sur le projet démo.
Vérif : `pnpm -s tsc --noEmit && cd src-tauri && cargo test -q stations`.

**Étape 5 — Stations sœurs et comparaison.**
Fichiers : `bestof.rs` (`create_group` accepte des presets en plus des CLI), `stations/mod.rs`, `BestOfPanel.tsx` → tableau de stations, menu « Comparer sur… » avec coût × N.
Fin : une demande lancée sur 3 presets crée 3 stations sœurs ; le tableau montre coût, durée, contrôles, diff ; « Garder celle-ci » fusionne et clôture les autres.
Vérif : `cd src-tauri && cargo test -q bestof && cargo test -q stations && cd .. && pnpm -s tsc --noEmit`.

**Étape 6 (optionnelle) — Presets du projet** dans `.psas/presets/`, validés au chargement, mesurables au banc comme les intégrés.
Vérif : `cd src-tauri && cargo test -q preset`.

## 7. Risques et questions ouvertes

**Risques**
- **Défaut qui dérive.** Si le preset par défaut ne reproduit pas exactement le comportement actuel, « rien ne change » est faux. Parade : test d'égalité des arguments de lancement avant/après à l'étape 1.
- **Double source de vérité** entre preset, réglages du projet et profils. Parade : ordre fixe et documenté (isolation > preset > projet > profil), le preset ne s'écrit jamais en base hors copie figée.
- **Coût × N** : la comparaison peut coûter cher sans qu'on s'en rende compte. Parade : estimation affichée et budget jour du projet appliqué à la somme.
- **Migration** sur de vieilles bases (agents orphelins, parents supprimés) : tout agent sans parent valide devient sa propre station.
- **Gain non prouvé** : la comparaison de stations et les presets ne s'annoncent qu'après un run du banc qui les mesure.

**Questions ouvertes**
1. Les variantes à seul usage de banc (`baseline`, `model-*`, `bare`) : cachées du menu, ou visibles dans une section « Banc » ?
2. Le preset choisi est-il retenu pour la demande suivante du même projet, ou revient-on toujours au défaut ?
3. Presets du projet (étape 6) : dans le dépôt (`.psas/presets/`, partagés avec l'équipe) ou dans les données de l'app ?
4. Le preset peut-il fixer un `cli` autre que celui de l'orchestrateur choisi (ex. orchestrateur Claude, devs Codex), ou un seul `cli` par preset au début ?
5. Le panneau Best-of par CLI reste-t-il à côté de la comparaison de stations, ou un « preset par CLI » le remplace-t-il entièrement ?
