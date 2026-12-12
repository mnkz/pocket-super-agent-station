# Mesure réelle du banc (Claude Code)

- Date : 2026-12-12
- CLI : Claude Code 2.1.346 (`claude --version`), seule CLI lancée
- Modèle : non enregistré par le banc ni passé en drapeau (modèle par défaut de la CLI à cette date)
- Plan : 4 tâches par défaut × 2 variantes (baseline, optimized) × 1 répétition = 8 exécutions, un seul run (estimation : 1 M tokens, 2 $)
- Mesure : tokens = entrée + sortie + cache lu + cache écrit (comme le reste de l'UI)

## Résultats par tâche

Écart = (optimized − baseline) / baseline : négatif = moins de tokens avec la variante optimized.

| Tâche | Tokens baseline | Tokens optimized | Écart | Durée baseline → optimized | Réussite |
|---|--:|--:|--:|--:|--:|
| Corriger un bug simple | 152 673 | 153 869 | +0,8 % | 19,1 s → 19,8 s | oui → oui |
| Ajouter une fonction avec son test | 231 409 | 194 764 | −15,8 % | 26,0 s → 24,3 s | oui → oui |
| Renommer une API | 234 681 | 356 578 | +51,9 % | 30,4 s → 36,3 s | oui → oui |
| Répondre à une question sur le code | 73 944 | 74 887 | +1,3 % | 9,4 s → 9,6 s | oui → oui |

## Résumé global

- Tokens : 692 707 (baseline) → 780 098 (optimized), soit **+12,6 %** : la variante optimized a consommé plus, pas moins, sur ce run.
- Durée cumulée : 84,8 s → 89,9 s.
- Réussite : 4/4 des deux côtés.
- Coût réel (champ `costUsd` de la CLI) : 1,82 $ au total (baseline 0,90 $, optimized 0,92 $).
- Le total de tokens du run est de 1,47 M (et non 1 M estimé), à cause du cache lu (130 k à 330 k par exécution), mais le coût reste proche de l'estimation.

| Tâche | Coût baseline | Coût optimized |
|---|--:|--:|
| Corriger un bug simple | 0,214 $ | 0,215 $ |
| Ajouter une fonction avec son test | 0,244 $ | 0,236 $ |
| Renommer une API | 0,264 $ | 0,295 $ |
| Répondre à une question sur le code | 0,174 $ | 0,178 $ |

## Lecture et limites

- **1 répétition par cellule : aucune signification statistique.** L'écart de +52 % sur « Renommer une API » et le −16 % sur « Ajouter une fonction » peuvent être de la variance d'une exécution à l'autre (chemin d'exploration de l'agent, lectures de fichiers en plus ou en moins).
- Sur 2 tâches sur 4 l'écart est inférieur à 2 % (bruit). Une seule tâche montre une baisse, et une autre une forte hausse : ces mesures ne démontrent **aucune économie** de la variante optimized.
- Une part importante des tokens est du cache lu (contexte système de la CLI) identique d'une variante à l'autre ; l'économie visée par les consignes ne porte que sur le reste.
- Les tâches sont petites et fixes ; Claude Code seulement (codex, grok, gemini non mesurés).
- Pour conclure, il faudrait au moins 3 à 5 répétitions par cellule, ce qui n'a pas été fait (budget autorisé : un run).

# Run 2 : routage du modèle (suite « shop »)

- Date : 2026-12-12, approuvé par l'utilisateur
- CLI : Claude Code, seule CLI lancée ; modèle enregistré par exécution
- Plan : 5 tâches de la suite « shop » (dépôt Python de 46 fichiers) × 2 variantes (baseline, routed) × 1 répétition = 10 exécutions (estimation : 2,73 $)
- La variante routed envoie vers `haiku` les tâches classées « mécaniques ». Les autres gardent le modèle par défaut de la CLI (Opus 5.5 à cette date).

| Tâche | Modèle routed | Tokens baseline → routed | Coût baseline → routed | Durée | Réussite |
|---|---|--:|--:|--:|--:|
| Renommer (shop-rename) | Haiku 5.5 | 312 959 → 595 224 | 0,271 $ → 0,015 $ | 33 s → 47 s | oui → oui |
| Documenter (shop-docs) | Haiku 5.5 | 154 772 → 204 466 | 0,220 $ → 0,007 $ | 18 s → 17 s | oui → oui |
| Corriger un bug (shop-bug) | Opus 5.5 | 405 715 → 276 981 | 0,347 $ → 0,259 $ | 45 s → 28 s | oui → oui |
| Ajouter une fonction (shop-feature) | Opus 5.5 | 236 908 → 285 434 | 0,268 $ → 0,282 $ | 29 s → 31 s | oui → oui |
| Question sur le code (shop-lookup) | Opus 5.5 | 75 853 → 116 101 | 0,190 $ → 0,201 $ | 13 s → 14 s | oui → oui |

## Résumé

- Coût réel (`costUsd` de la CLI) : **1,30 $ → 0,76 $, soit −41 %**. Total du run : 2,06 $.
- Tokens : 1 186 207 → 1 478 206, soit +25 %. Haiku a consommé plus de tokens sur le renommage, mais à un prix par token environ 20 à 40 fois plus bas.
- Sur les deux tâches routées vers Haiku, le coût baisse de 95 % et la tâche réussit quand même.
- Sur les trois tâches restées sur Opus, les écarts (−25 %, +5 %, +6 %) relèvent de la variance d'une seule exécution.
- Réussite : 5/5 des deux côtés.

## Lecture

- L'indicateur à suivre est le coût, pas le nombre de tokens : un modèle léger lit plus mais coûte beaucoup moins.
- La question sur le code (`shop-lookup`) n'a pas été classée « légère ». C'est la prochaine candidate pour le routage vers Haiku, à mesurer avant de l'annoncer.
- 1 répétition : la baisse sur les tâches routées est nette (−95 %), le reste demande 3 répétitions pour conclure.
