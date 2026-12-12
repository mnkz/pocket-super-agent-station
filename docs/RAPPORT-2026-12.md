# Rapport : banc et recette réelle (décembre 2026)

[English version](REPORT-2026-12.md)

12 décembre 2026. Tests avec les vraies CLI (Claude Code, Codex, agy, grok) sur un projet Python de test, plafond de consommation : 15 % du quota hebdo Claude.

## Chiffres clés

- **−92 %** de coût par tâche avec le réglage par défaut (0,254 $ → 0,020 $), sans échec (14/14).
- **2 points** de quota hebdo consommés (11 % → 13 %).
- **133** exécutions de banc réelles, 132 réussies.
- **12** groupes de défauts trouvés en recette, corrigés.

## Ce qu'il faut retenir

- Le coût d'un agent venait surtout du contexte de base de la CLI (serveurs MCP de la configuration globale, outils inutilisés, sections dynamiques du prompt), relu à chaque tour. Le couper divise le coût par 3, sans perte de réussite.
- Le réglage par défaut des agents Claude Code est maintenant : contexte minimal (skills gardées), effort selon le niveau de la tâche, routage du modèle (léger → Haiku, standard → Sonnet, lourd → Opus).
- La recette réelle a trouvé de vrais défauts, invisibles avec des CLI factices : messages du chat non validés, tâches automatiques qui ne se terminaient jamais, modèle Claude envoyé à Codex. Tout est corrigé.
- Nouvelles vues : graphe d'activité refait, historique de tous les agents d'une demande, colonne des terminaux ouverts.

## Comment marche l'économie

- **Contexte minimal** : `--strict-mcp-config` (seul le MCP de la station reste), `--tools Read,Edit,Write,Bash,Grep,Glob`, `--exclude-dynamic-system-prompt-sections`, skills gardées. Environ −65 %.
- **Niveau de la tâche** : léger → Haiku + `--effort low` ; standard → Sonnet + `--effort medium` ; lourd → Opus, effort normal. Avec le contexte minimal : −92 %.
- **Fin de tâche** : les agents lancés automatiquement appellent `task_done` et leur session se ferme. Plus de session qui reste ouverte, donc plus de tokens relus pour rien.
- **Vérifier** : « Aperçu des drapeaux » (les drapeaux exacts passés à la CLI), cartes du graphe, coût en % du quota.
- **Limites** :
  - les profils personnalisés ne sont pas migrés (réglages Contexte et Effort dans l'éditeur de profil) ;
  - pas d'équivalent pour Codex, agy et grok ;
  - Claude Code lancé hors de l'app n'est pas concerné ;
  - le prompt court est en option (environ −30 % de plus), mais il remplace les consignes de Claude Code.

## Banc de consommation

Suite « shop » : 7 tâches représentatives (renommer, documenter, corriger un bug, ajouter une fonction, répondre à une question, relire, écrire des tests), chacune avec un critère de réussite vérifié automatiquement. Détail : [BENCH.md](BENCH.md).

### Run 4 : leviers de contexte (7 tâches × 3 répétitions, 105 exécutions, 10,94 $)

| Variante | Réussite | Coût moyen | Écart | Tokens moyens | Durée |
|---|--:|--:|--:|--:|--:|
| Référence (CLI telle quelle) | 21/21 | 0,254 $ | — | 227 692 | 27 s |
| Contexte minimal | 21/21 | 0,084 $ | −67 % | 62 118 | 24 s |
| + effort par niveau | 21/21 | 0,072 $ | −72 % | 54 845 | 21 s |
| + routage (tâches mécaniques seulement) | 21/21 | 0,053 $ | −79 % | 55 901 | 19 s |
| Prompt système court | 21/21 | 0,057 $ | −77 % | 41 714 | 20 s |

Les répétitions sont très stables (ex. question : 0,189 à 0,190 $ en référence, 0,038 à 0,039 $ en contexte minimal) : l'écart n'est pas du bruit.

### Run 5 : confirmation du réglage par défaut (7 tâches × 2 répétitions, 28 exécutions)

| Variante | Réussite | Coût moyen | Écart vs référence | Durée |
|---|--:|--:|--:|--:|
| Contexte minimal, skills gardées | 13/14 | 0,089 $ | −65 % | 24 s |
| **Réglage par défaut** : + effort + routage de production | 14/14 | 0,020 $ | −92 % | 16 s |

- Garder les skills ne coûte presque rien (0,089 $ contre 0,084 $ sans).
- Avec le routage de production, 4 tâches sur 7 passent en Haiku et 3 en Sonnet, sans échec.
- L'unique échec est une répétition de correction de bug en Opus (l'autre a réussi) : pas de tendance.

### Ce qui est activé, ce qui reste en option

| Levier | État | Raison |
|---|---|---|
| Contexte minimal (skills gardées) | Activé | −65 %, aucune perte mesurée ; seul le MCP de la station reste |
| Effort selon le niveau | Activé | Économie supplémentaire, aucune perte mesurée |
| Routage du modèle | Activé | Déjà par défaut ; classifieur du banc aligné sur la production |
| Prompt système court | Option | −30 % de plus, mais remplace les consignes de Claude Code : qualité sur longues sessions non mesurée |
| Mode `bare` | Option | Exige une clé API, incompatible avec un abonnement |

Limites : tâches petites et critères binaires, une seule CLI mesurée au banc (Claude Code).

## Recette réelle de la plateforme

Projet de test `biblio` (bibliothèque Python avec tests, et un bug glissé exprès), utilisé comme un vrai projet, de bout en bout.

| Étape | Résultat | Détail |
|---|---|---|
| Type de projet « lib Python » + combo de skills | OK | Consignes écrites dans AGENTS.md et CLAUDE.md ; combo « Spec versionnée » (8 skills) installé sur le projet seulement ; l'audit a signalé une skill à risque élevé, refusée |
| Graphe de 3 tâches avec dépendances | OK | Bug corrigé + 2 fonctions ajoutées, tests verts dans chaque copie de travail ; écran de confiance de Claude géré |
| Best-of-N | OK | Claude (Sonnet, 107 s, 0,04 $) et Codex ont réussi ; agy n'avait plus de quota Gemini ; grok exclu (déconnecté) ; meilleur candidat fusionné, tests verts |
| Orchestrateur qui délègue puis fait relire | Partiel | Délégation à un dev Haiku, lecture du résultat, relecteur lancé ; enregistrement de la revue refusé (corrigé) |
| Relecture croisée par Codex | Échec | Modèle « sonnet » envoyé à Codex ; revue sans remarque refusée (corrigé) |
| Secrets | OK | Valeur masquée dans le terminal, secret supprimé ensuite |
| Crash et reprise | OK | 4 agents interrompus détectés, 3 repris avec leur contexte |
| Mission control et coûts en % | Partiel | Coûts cohérents ; une demande de permission en attente n'était pas comptée (corrigé) |

Un défaut a aussi été trouvé pendant la recette : un premier message de chat pouvait lancer un orchestrateur sans confirmation. C'est corrigé (confirmation obligatoire).

## Bugs corrigés

| Bug | Correction |
|---|---|
| Messages du chat jamais envoyés (pris pour un collage) | Texte puis Entrée envoyés séparément, délai réglable par CLI |
| Premier message du chat qui lance un orchestrateur sans demander | Confirmation obligatoire |
| Tâches automatiques jamais terminées (graphe, revues, best-of) | Signal `task_done` envoyé par l'agent, puis fermeture propre de la session ; les agents lancés à la main ne sont jamais fermés |
| Modèle Claude envoyé à Codex | Seuls les modèles compatibles avec la CLI sont transmis |
| Revue refusée pour un relecteur créé par l'orchestrateur ; revue sans remarque impossible | Relecteur rattaché à l'agent relu ; verdict « prêt à fusionner » sans remarque accepté |
| Écran de confiance de Codex non détecté, absent pour agy | Fenêtre de détection allongée et réglable ; détection ajoutée pour agy |
| Écran de confiance qui fermait les sessions et avalait la tâche | Détection déclarative, acceptation selon un réglage par projet, saisies retenues tant que la CLI n'est pas prête |
| Demandes de permission des CLI non signalées | Alerte et compteur dans Mission control (Claude Code) |
| Best-of : bouton « Lancer » désactivé à tort, candidat sans changement gardable | Règle alignée sur le backend ; « Aucun changement » affiché et refusé |
| Packs : skills hors pack, bandeau figé, mauvais projet cible | Pack restreint, bandeau rafraîchi, projet courant par défaut |
| CLI déconnectée proposée comme relecteur ; outil inexistant cité dans le brief | Filtrée ; brief corrigé |
| Graphe : cartes qui se chevauchent, coût affiché deux fois, état vide superposé, zoom en double, onglets redondants | Vue refaite (hauteurs réelles, groupes alignés, % d'abord puis $) |

## Nouveautés

- **Historique** : sélecteur En cours / Historique dans la vue graphe. Tous les agents d'un projet, même supprimés, regroupés par demande, frise de durée, filtre de période, résultat et coût au clic.
- **Terminaux** : colonne à côté du projet avec les terminaux ouverts qui ne sont pas des agents : état, port local détecté, dernière ligne (secrets masqués), clic pour ouvrir.
- **Quota Claude réel** : les sessions lancées par l'app remontent le % du quota 5 h et hebdo (relais statusLine), ce qui permet d'afficher les coûts en % plutôt qu'en $.

## Consommation de la session

| Poste | Quota hebdo Claude | Coût estimé |
|---|--:|--:|
| Banc run 4 (105 exécutions) | 11 % → 12 % | 10,94 $ |
| Banc run 5 (28 exécutions) | 12 % → 12 % | ≈ 1,53 $ |
| Recette (9 sessions Claude) | 12 % → 13 % | ≈ 0,75 $ |
| **Total** | **+2 points** | ≈ 13,2 $ |

Codex : environ 370 000 tokens, coût non estimé par l'app. agy et grok : rien.

## Points ouverts

- **Pack « Spec Kit »** : le dépôt ne contient que des skills internes ; ses vraies skills viennent de la commande `specify init`. À décider : retirer le pack, ou le transformer en pack « à initialiser ».
- **Agents automatiques après un redémarrage de l'app** : la liste qui les marque comme automatiques est gardée en mémoire. Après un redémarrage, ils sont traités comme lancés à la main et ne se ferment plus seuls.
- **Écran de confiance d'agy** : le texte a été relevé dans le binaire, mais l'ordre des options n'a pas été vérifié en réel.
- **Demandes de permission** : détectées seulement pour Claude Code. Codex demande aussi une approbation pour commiter dans une copie de travail, à cause de son sandbox.
- **Coût de Codex** : pas encore estimé.
- **Dettes connues** : avertissements de `clippy --all-targets` dans deux tests ; soumission winget en attente.

Vérifications au dernier commit : 432 tests Rust verts, clippy sans avertissement, lint et build de l'interface OK.
