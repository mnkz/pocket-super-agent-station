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
