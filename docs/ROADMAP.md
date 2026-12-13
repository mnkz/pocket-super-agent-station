# Feuille de route

Une règle tient pour toute la feuille de route : chaque levier d'économie passe d'abord au banc ([BENCH.md](BENCH.md)) avant d'être annoncé. Priorité n°1 : consommer moins de tokens, dans tous les cas.

## Fait

| Jalon | Contenu |
|---|---|
| M0 à M4 | Squelette Tauri 2, projets, détection des CLI, agents et worktrees, terminaux intégrés, graphe d'activité et diffs, stations isolées, disque et nettoyage |
| M5 | Profils par rôle, serveur MCP d'orchestration, chat avec l'orchestrateur, banc de mesure |
| M6 Économie de tokens | Routage du modèle par niveau de tâche, coût en direct (OTLP), rythme de consommation et budgets durs, journaux Grok et coût normalisé, détecteur de gaspillage, règles uniques, leçons apprises |
| M7 Revue et fusion | Revue croisée entre CLI, commentaires sur le diff, détection précoce des conflits, aperçu live par worktree, droits MCP par rôle |
| M8 Orchestration | Best-of-N multi-CLI, graphe de tâches importé d'un PRD, reprise après crash |
| M9 UX | Palette Ctrl+K, mission control, notifications à boutons, prise en main guidée, mode démo |
| M10 Sécurité | Coffre de secrets (Gestionnaire d'identifiants du système), détecteur de secrets, préréglages d'autonomie, audit des skills et des serveurs MCP |
| M11 Écosystème | Adaptateurs de CLI déclaratifs ([ADAPTERS.md](ADAPTERS.md)), bibliothèque de skills (opt-in), configurateur par type de projet |
| M12 Croissance | Licence MIT, release v0.1.0 (installateur Windows, mises à jour signées), installation en une ligne, README avec démo, page publique du banc, guides de migration |
| M13 | Déduplication des caches lourds, mode nuit au reset du quota |
| M14 | Packs et combos de skills |
| Banc | Cinq runs réels sur Claude Code : −92 % de coût par tâche avec le réglage par défaut ([rapport](reports/2026-12-fr.md)) |

## Ce qui vient

Rien ci-dessous n'est promis pour une date. L'ordre suit l'impact attendu.

- **Mesurer plus large.** Runs réels du banc sur Codex, agy et Grok (leurs leviers sont dans leurs adaptateurs, sans mesure). Tâches plus longues, dépôts plus gros. Effet des packs de skills. Qualité du code sur de longues sessions, notamment avec le prompt court.
- **Étendre les économies aux autres CLI.** Contexte minimal et effort par niveau pour Codex, agy et Grok, une fois leurs drapeaux validés au banc.
- **Distribution.** Publication des manifestes winget et Scoop (gabarits dans `packaging/`). Certificat de signature Windows. Builds macOS et Linux.
- **Orchestration.** Bascule automatique vers une autre CLI quand un quota est épuisé, file d'attente avec priorité, pipelines de rôles versionnés dans le dépôt, zones de fichiers attribuées à chaque agent, garde de périmètre.
- **Revue et fusion.** Fusion assistée des conflits par un agent, portes de qualité (build, tests, lint) avant le statut « fini », comparateur côte à côte, replay d'une tâche, checkpoints.
- **Coût.** Estimation avant lancement, ticket de caisse par tâche, taux de cache hit avec conseils, export CSV et rapport hebdomadaire.
- **Sécurité.** Sandbox de processus native (Job Objects sous Windows), pare-feu réseau par station, mode conteneur optionnel.
- **Écosystème.** Support d'ACP, CLI `station` et API locale pour les scripts et la CI, hooks de station avant et après une tâche, installateur MCP par station.
- **Plus loin.** Compagnon mobile, exécution distante en SSH, agent local pour les tâches triviales.

Le catalogue complet des idées, avec ce que font les autres outils, est dans les [notes de conception](internal/IDEES-TOP1.md).
