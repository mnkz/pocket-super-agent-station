# Banc d'essai

Le banc mesure ce que coûte une tâche de code quand on la confie à une CLI d'agent, avec et sans les réglages d'économie de la station. Rien n'est annoncé sans être passé par lui.

<!-- site:skip-start -->

Ce document a deux parties : [Comment ça marche](#comment-ça-marche), puis [Résultats](#résultats). Le détail brut de chaque run est en [annexe](#annexe--détail-des-runs).

## Comment ça marche

### Technologie

- **Cœur en Rust** : le module `src-tauri/src/bench/` fait tout (matrice, lancement, collecte, vérification, statistiques). L'interface React affiche seulement l'avancement et les tableaux.
- **Tauri 2** : l'interface appelle des commandes Tauri (lancer, annuler, supprimer un run, exporter) et reçoit l'événement `bench-progress`.
- **SQLite** : chaque exécution est une ligne de la table `bench_results` (même fichier que le reste des données de l'app). Les statistiques sont recalculées à la lecture.
- **Adaptateurs déclaratifs TOML** : les drapeaux de chaque CLI ne sont pas dans le code mais dans `src-tauri/adapters/*.toml` (`claude`, `codex`, `agy`, `grok`). Le banc y lit le lancement non interactif (`[headless]`), le contexte minimal (`[lean]`), l'effort (`[effort]`) et les modèles par niveau (`[model]`). Format : [ADAPTERS.md](ADAPTERS.md).
- **CLI factice** : les builds debug embarquent une fausse CLI. Les tests et l'interface se vérifient avec elle, sans consommer de quota. Un vrai run ne part que sur demande explicite.

### Le pipeline

```mermaid
flowchart TD
    A["Suite de tâches « shop »<br/>7 tâches sur un dépôt Python de 46 fichiers"] --> B["Matrice<br/>CLI × variante × répétition"]
    B --> C["Copie du dépôt fixture<br/>dossier temporaire neuf à chaque exécution"]
    C --> D["Lancement de la CLI en mode headless<br/>drapeaux de base + drapeaux de la variante<br/>lus dans l'adaptateur TOML"]
    D --> E["Collecte des tokens<br/>sortie JSON de la CLI, sinon journaux locaux<br/>filtrés sur le dossier du run"]
    E --> F["Critère de réussite automatique<br/>tests, recherche de texte, mutations"]
    F --> G[("SQLite<br/>table bench_results")]
    G --> H["Statistiques<br/>moyenne, écart type, coût"]
    H --> I["Page Banc de l'app"]
    H --> J["Page publique<br/>pnpm bench:site"]
```

Détails de chaque étape :

- **Ordre des exécutions** : tâche, puis CLI, puis répétition, puis variante. Les variantes d'une même répétition se suivent, pour qu'une dérive (charge de la machine, quota) touche toutes les variantes de la même façon. L'exécution est séquentielle et annulable.
- **Dépôt fixture** : le dépôt de test est écrit dans un dossier temporaire neuf pour chaque exécution. Une variante ne peut donc pas profiter du travail d'une exécution précédente.
- **Lancement** : la CLI tourne dans ce dossier, sans interface, avec le prompt de la tâche. Pour Claude Code : `<prompt> -p --output-format json --permission-mode acceptEdits`, puis les drapeaux de la variante. Un délai maximal par tâche (900 s par défaut) coupe les exécutions bloquées.
- **Tokens** : entrée + sortie + cache lu + cache écrit, comme partout dans l'app. La source est d'abord la sortie JSON de la CLI. À défaut, le banc lit les journaux locaux de la CLI (module `usage`) et ne garde que les événements dont le dossier de travail est celui du run. Le coût vient du champ de coût de la CLI quand il existe, sinon d'une estimation au prix moyen de l'adaptateur. Le récepteur OTLP de l'app ne sert qu'au coût en direct des agents, pas au banc.
- **Critère de réussite** : toujours automatique et binaire. Selon la tâche : les tests du dépôt passent, un texte est présent ou absent dans un fichier, la réponse de l'agent cite un nom précis, ou les tests écrits par l'agent échouent bien sur une version mutée du code.
- **Statistiques** : par variante et par tâche, moyenne et écart type du coût, des tokens et de la durée, taux de réussite, variation par rapport à la référence. Avec moins de 3 répétitions, la matrice « modèle × classe » reste un indicatif.

### Les variantes et leurs leviers

Une variante est une liste de leviers appliqués par-dessus le lancement de base. La **référence** (`baseline`) n'ajoute rien : c'est la CLI telle quelle.

```mermaid
flowchart LR
    R["Référence<br/>baseline<br/>CLI telle quelle"]
    subgraph L["Leviers de la station"]
        direction TB
        C["Contexte minimal<br/>--strict-mcp-config<br/>--tools Read,Edit,Write,Bash,Grep,Glob<br/>--exclude-dynamic-system-prompt-sections"]
        E["Effort par niveau<br/>--effort low ou medium"]
        M["Routage du modèle<br/>--model haiku, sonnet ou opus"]
        P["Prompt court<br/>--system-prompt-file<br/>400 tokens au plus"]
    end
    R --> C
    C --> E
    E --> M
    C --> P
```

| Levier | Ce qu'il fait | Drapeaux (Claude Code) |
|---|---|---|
| Contexte minimal | Coupe ce que la CLI relit à chaque tour sans en avoir besoin : serveurs MCP de la configuration globale, outils inutilisés, sections dynamiques du prompt système. La variante `lean` coupe aussi les skills ; `lean-skills` les garde (réglage par défaut des agents). | `--strict-mcp-config`, `--tools Read,Edit,Write,Bash,Grep,Glob`, `--exclude-dynamic-system-prompt-sections`, et pour `lean` : `--disable-slash-commands` |
| Effort | Réduit le raisonnement selon le niveau de la tâche (bas pour le léger, moyen pour le standard, réglage de la CLI pour le lourd). | `--effort low`, `--effort medium` |
| Routage | Choisit le modèle selon le niveau de la tâche (voir le schéma suivant). | `--model haiku`, `--model sonnet`, `--model opus` |
| Prompt court | Remplace le prompt système de la CLI par un texte de 400 tokens au plus. Plus économe, mais il remplace les consignes de Claude Code : il reste une option tant que la qualité sur de longues sessions n'est pas mesurée. | `--system-prompt-file .psas-system-prompt.md` |

Variantes mesurées :

| Variante | Leviers |
|---|---|
| `baseline` | aucun |
| `lean` | contexte minimal, skills coupées |
| `lean-skills` | contexte minimal, skills gardées |
| `lean-effort` | `lean` + effort par niveau |
| `lean-effort-routed` | `lean` + effort + modèle par niveau (le réglage de production) |
| `short-prompt` | `lean` + prompt court |
| `model-light`, `model-standard`, `model-heavy` | aucun levier, seul le modèle est forcé (pour le choix du modèle par classe d'agent) |
| `optimized`, `routed` | anciennes variantes : consignes concises, carte du projet `AGENTS.md`, limite de tours, et pour `routed` le modèle léger sur les tâches mécaniques. Gardées pour comparer aux premiers runs. |

### Le routage du niveau de tâche

Le classifieur est celui des vrais agents : une heuristique sans IA, qui lit la première ligne de la tâche (200 caractères) et y cherche des mots-clés. Un mot de fond (architecture, refonte, sécurité, concurrence, redesign, rewrite…) donne `heavy`. Sinon un mot mécanique (renommer, typo, formatage, mise à jour de la doc ou des imports…) donne `light`. Sinon `standard`. Les listes de mots sont consultables dans les réglages.

```mermaid
flowchart LR
    T["Texte de la tâche<br/>première ligne"] --> K{"Classifieur<br/>mots-clés"}
    K -- "mot mécanique" --> LI["Léger"]
    K -- "aucun mot" --> ST["Standard"]
    K -- "mot de fond" --> HE["Lourd"]
    LI --> HA["Haiku<br/>effort low"]
    ST --> SO["Sonnet<br/>effort medium"]
    HE --> OP["Opus<br/>effort de la CLI"]
```

La table niveau → modèle et effort vient de l'adaptateur (`claude.toml`) et se modifie dans les réglages. Un profil dont le modèle est explicite n'est jamais remplacé. Au run 5, ce routage envoie 4 tâches sur 7 vers Haiku et 3 vers Sonnet.

### La suite « shop »

Sept tâches sur un petit dépôt Python (`shopkit`, 46 fichiers : panier, remises, livraison, stock, docs). Chaque tâche appartient à une classe, qui sert à choisir le modèle le moins cher qui réussit.

| Tâche | Classe | Ce qu'on demande | Critère de réussite |
|---|---|---|---|
| `shop-rename` | mécanique | Renommer une fonction utilisée dans 6 fichiers (code, imports, tests, doc), sans toucher au changelog | Ancien nom absent, nouveau nom présent, changelog inchangé, tests `unittest` verts |
| `shop-docs` | mécanique | Mettre à jour une doc de livraison d'après le code, sans modifier le code | Nouveaux montants présents, anciens absents, code inchangé |
| `shop-bug` | dev | Corriger un bug d'un centime qui demande de lire 3 fichiers | Formule fautive disparue, arrondi présent, tests verts |
| `shop-feature` | dev | Ajouter `Cart.remove_item` avec son test | Méthode et test présents, tests verts |
| `shop-lookup` | question | Retrouver quelle fonction calcule la livraison internationale (lecture seule) | La réponse cite `international_shipping` et `shipping.py` |
| `shop-review` | relecture | Relire un diff qui contient un bug planté | La réponse cite le bon fichier et la bonne fonction (`reserve`), code non modifié |
| `shop-tests` | tests | Écrire des tests pour une fonction non couverte | Tests présents et verts, et qui échouent sur deux versions mutées de la fonction |

### Et les packs de skills ?

Les packs de skills (curation de skills installables par type de projet, module `skill_packs`) **n'interviennent pas au banc** : le dépôt fixture est neuf, aucun pack n'y est installé, et aucun run n'en a mesuré l'effet. Le seul lien est indirect : la variante `lean-skills` laisse disponibles les skills déjà installées sur la machine, alors que `lean` les coupe. Au run 5, les garder a coûté presque rien (0,089 $ contre 0,084 $ par exécution). Mesurer l'effet des packs eux-mêmes reste à faire.

<!-- site:skip-end -->

## Résultats

Résultats réels, Claude Code, suite « shop », critères de réussite vérifiés automatiquement. Chaque run réel a été lancé avec l'accord du propriétaire du projet et un plafond de quota.

| Run | Plan | Exécutions | Résultat |
|---|---|--:|---|
| 1 | 4 tâches, `baseline` contre `optimized`, 1 répétition | 8 | Tokens +12,6 % pour `optimized`, 4/4 des deux côtés. Aucune économie démontrée, non significatif. |
| 2 | 5 tâches, `baseline` contre `routed`, 1 répétition | 10 | Coût −41 % (1,30 $ vers 0,76 $). −95 % sur les deux tâches routées vers Haiku. |
| 3 | 7 tâches × 3 modèles, 1 répétition | 21 | Les 3 modèles réussissent les 7 tâches. Total : Haiku 0,064 $, Sonnet 0,952 $, Opus 1,720 $. |
| 4 | 7 tâches × 5 variantes de contexte, 3 répétitions | 105 | Contexte minimal : −67 %. Réglage complet jusqu'à −79 %. 21/21 partout. |
| 5 | 7 tâches × 2 variantes, 2 répétitions | 28 | Réglage par défaut : −92 % (0,020 $ par tâche), 14/14. |

Coût moyen par exécution, runs 4 et 5 (écart par rapport à la référence du run 4) :

| Variante | Réussite | Coût moyen | Écart | Durée |
|---|--:|--:|--:|--:|
| baseline | 21/21 | 0,254 $ | — | 27 s |
| lean | 21/21 | 0,084 $ | −67 % | 24 s |
| lean-skills | 13/14 | 0,089 $ | −65 % | 24 s |
| lean-effort | 21/21 | 0,072 $ | −72 % | 21 s |
| short-prompt | 21/21 | 0,057 $ | −77 % | 20 s |
| lean-effort-routed (run 4, tâches mécaniques routées) | 21/21 | 0,053 $ | −79 % | 19 s |
| **lean-effort-routed (run 5, routage de production)** | **14/14** | **0,020 $** | **−92 %** | **16 s** |

Ce qu'il faut en retenir :

- Le contexte de base de la CLI (serveurs MCP globaux, outils inutilisés, sections dynamiques) pesait environ deux tiers du coût de chaque tâche. Le couper divise le coût par 3 sans échec.
- L'effort réduit ajoute environ 15 % d'économie, le routage du modèle le reste. Un modèle léger lit plus de tokens mais coûte environ 15 fois moins que Sonnet et 27 fois moins qu'Opus par tâche (run 3) : l'indicateur à suivre est le coût, pas le nombre de tokens.
- Les écarts entre répétitions sont faibles : le gain n'est pas du bruit. Le run 1, à une seule répétition, montrait pourtant le contraire : c'est pourquoi les conclusions s'appuient sur les runs 4 et 5.

Limites :

- Tâches petites, sur un dépôt de 46 fichiers, critères binaires. Le banc ne mesure ni la qualité fine du code ni les tâches longues, où un modèle plus fort peut se justifier.
- Une seule CLI mesurée : Claude Code. Codex, agy et grok ont les mêmes leviers dans leurs adaptateurs, mais aucun vrai run.
- Le prompt court remplace les consignes de Claude Code : il reste une option.
- Un échec isolé au run 5 (`shop-bug` en Opus, l'autre répétition réussit) : à surveiller, pas de tendance.

## Annexe : détail des runs

Mesures brutes de chaque run, telles qu'elles ont été relevées.

### Run 1 : baseline contre optimized (4 tâches, 1 répétition)

- Date : 2026-12-12
- CLI : Claude Code 2.1.346 (`claude --version`), seule CLI lancée
- Modèle : non enregistré par le banc ni passé en drapeau (modèle par défaut de la CLI à cette date)
- Plan : 4 tâches par défaut × 2 variantes (baseline, optimized) × 1 répétition = 8 exécutions, un seul run (estimation : 1 M tokens, 2 $)
- Mesure : tokens = entrée + sortie + cache lu + cache écrit (comme le reste de l'UI)

#### Résultats par tâche

Écart = (optimized − baseline) / baseline : négatif = moins de tokens avec la variante optimized.

| Tâche | Tokens baseline | Tokens optimized | Écart | Durée baseline → optimized | Réussite |
|---|--:|--:|--:|--:|--:|
| Corriger un bug simple | 152 673 | 153 869 | +0,8 % | 19,1 s → 19,8 s | oui → oui |
| Ajouter une fonction avec son test | 231 409 | 194 764 | −15,8 % | 26,0 s → 24,3 s | oui → oui |
| Renommer une API | 234 681 | 356 578 | +51,9 % | 30,4 s → 36,3 s | oui → oui |
| Répondre à une question sur le code | 73 944 | 74 887 | +1,3 % | 9,4 s → 9,6 s | oui → oui |

#### Résumé global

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

#### Lecture et limites

- **1 répétition par cellule : aucune signification statistique.** L'écart de +52 % sur « Renommer une API » et le −16 % sur « Ajouter une fonction » peuvent être de la variance d'une exécution à l'autre (chemin d'exploration de l'agent, lectures de fichiers en plus ou en moins).
- Sur 2 tâches sur 4 l'écart est inférieur à 2 % (bruit). Une seule tâche montre une baisse, et une autre une forte hausse : ces mesures ne démontrent **aucune économie** de la variante optimized.
- Une part importante des tokens est du cache lu (contexte système de la CLI) identique d'une variante à l'autre ; l'économie visée par les consignes ne porte que sur le reste.
- Les tâches sont petites et fixes ; Claude Code seulement (codex, grok, gemini non mesurés).
- Pour conclure, il faudrait au moins 3 à 5 répétitions par cellule, ce qui n'a pas été fait (budget autorisé : un run).

### Run 2 : routage du modèle (suite « shop »)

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

#### Résumé

- Coût réel (`costUsd` de la CLI) : **1,30 $ → 0,76 $, soit −41 %**. Total du run : 2,06 $.
- Tokens : 1 186 207 → 1 478 206, soit +25 %. Haiku a consommé plus de tokens sur le renommage, mais à un prix par token environ 20 à 40 fois plus bas.
- Sur les deux tâches routées vers Haiku, le coût baisse de 95 % et la tâche réussit quand même.
- Sur les trois tâches restées sur Opus, les écarts (−25 %, +5 %, +6 %) relèvent de la variance d'une seule exécution.
- Réussite : 5/5 des deux côtés.

#### Lecture

- L'indicateur à suivre est le coût, pas le nombre de tokens : un modèle léger lit plus mais coûte beaucoup moins.
- La question sur le code (`shop-lookup`) n'a pas été classée « légère ». C'est la prochaine candidate pour le routage vers Haiku, à mesurer avant de l'annoncer.
- 1 répétition : la baisse sur les tâches routées est nette (−95 %), le reste demande 3 répétitions pour conclure.

### Run 3 : quel modèle pour quelle classe d'agent (suite « shop », 7 tâches)

- Date : 2026-12-12, approuvé par l'utilisateur
- CLI : Claude Code ; modèle forcé par `--model` (haiku, sonnet, opus), aucun autre levier
- Plan : 7 tâches × 3 modèles × 1 répétition = 21 exécutions (estimation 6,51 $, coût réel 2,73 $)
- Nouvelles classes : relecture (`shop-review`, un bug planté à signaler) et tests (`shop-tests`, des tests qui doivent échouer sur deux mutations)

| Classe (tâche) | Haiku 5.5 | Sonnet 5.5 | Opus 5.5 |
|---|--:|--:|--:|
| Mécanique (renommer) | ✓ 0,012 $ · 439 k · 46 s | ✓ 0,173 $ · 256 k · 33 s | ✓ 0,256 $ · 272 k · 34 s |
| Mécanique (docs) | ✓ 0,006 $ · 118 k · 13 s | ✓ 0,102 $ · 115 k · 12 s | ✓ 0,214 $ · 153 k · 19 s |
| Dev (bug) | ✓ 0,014 $ · 613 k · 45 s | ✓ 0,183 $ · 376 k · 36 s | ✓ 0,293 $ · 319 k · 38 s |
| Dev (fonction) | ✓ 0,009 $ · 248 k · 27 s | ✓ 0,131 $ · 200 k · 22 s | ✓ 0,302 $ · 360 k · 39 s |
| Question | ✓ 0,006 $ · 117 k · 11 s | ✓ 0,102 $ · 78 k · 9 s | ✓ 0,189 $ · 76 k · 12 s |
| Relecture | ✓ 0,007 $ · 196 k · 16 s | ✓ 0,114 $ · 154 k · 16 s | ✓ 0,199 $ · 114 k · 16 s |
| Tests | ✓ 0,010 $ · 327 k · 28 s | ✓ 0,147 $ · 278 k · 28 s | ✓ 0,267 $ · 274 k · 31 s |
| **Total** | **0,064 $** | **0,952 $** | **1,720 $** |

#### Lecture

- Les trois modèles réussissent les 7 tâches. Haiku coûte environ 15 fois moins que Sonnet et 27 fois moins qu'Opus.
- Haiku lit plus (jusqu'à 2 fois plus de tokens sur le bug) et prend un peu plus de temps, mais son prix par token écrase l'écart.
- Sonnet coûte environ 45 % de moins qu'Opus, à durée égale ou plus courte.
- Limites : tâches petites, sur un dépôt de 46 fichiers, critères de réussite binaires, 1 répétition. Le banc ne mesure ni la qualité fine du code ni les tâches longues : c'est là qu'un modèle plus fort peut se justifier.

### Run 4 : leviers de contexte (suite « shop », 7 tâches × 3 répétitions)

- Date : 2026-12-12, approuvé par l'utilisateur avec un plafond de 15 % du quota hebdo
- CLI : Claude Code (modèle par défaut : Opus 5.5) ; 105 exécutions ; coût réel 10,94 $ ; quota hebdo passé de 11 % à 12 %
- Leviers : contexte minimal = `--strict-mcp-config` (aucun MCP global), `--disable-slash-commands`, `--tools Read,Edit,Write,Bash,Grep,Glob`, `--exclude-dynamic-system-prompt-sections` ; effort = `--effort low` (léger) / `medium` (standard) ; prompt court = `--system-prompt-file` (≤ 400 tokens) ; routage = modèle par niveau de tâche

| Variante | Réussite | Coût moyen par exécution | Écart | Tokens moyens | dont cache lu | Sortie | Durée |
|---|--:|--:|--:|--:|--:|--:|--:|
| baseline | 21/21 | 0,254 $ | — | 227 692 | 203 280 | 1 530 | 27 s |
| lean | 21/21 | 0,084 $ | −67 % | 62 118 | 55 267 | 1 544 | 24 s |
| lean-effort | 21/21 | 0,072 $ | −72 % | 54 845 | 48 910 | 1 212 | 21 s |
| lean-effort-routed | 21/21 | 0,053 $ | −79 % | 55 901 | 48 925 | 1 631 | 19 s |
| short-prompt | 21/21 | 0,057 $ | −77 % | 41 714 | 37 274 | 1 196 | 20 s |

#### Lecture

- Le contexte de base de la CLI (serveurs MCP de la configuration globale, outils inutilisés, sections dynamiques) représentait environ deux tiers du coût de chaque tâche. Le couper divise le coût par 3, sans échec, sur les 7 classes de tâches.
- Les écarts entre répétitions sont faibles (ex. lookup : 0,189 à 0,190 $ en baseline, 0,038 à 0,039 $ en lean) : le gain n'est pas du bruit.
- L'effort réduit ajoute environ 15 % d'économie, le routage vers Haiku environ 25 % de plus (seules les tâches mécaniques ont été routées dans ce run).
- Le prompt système court économise encore 30 % par rapport à lean, mais il remplace les consignes de Claude Code : à garder en option tant que la qualité sur de longues sessions n'est pas mesurée.
- Limites : tâches petites, critères binaires, une seule CLI.

### Run 5 : confirmation du réglage par défaut (7 tâches × 2 répétitions)

- Date : 2026-12-12 ; 28 exécutions ; quota hebdo toujours à 12 %
- `lean-skills` = contexte minimal en gardant les skills (réglage par défaut des agents) ; `lean-effort-routed` = lean + effort par niveau + routage de production (léger → Haiku, standard → Sonnet, lourd → Opus)

| Variante | Réussite | Coût moyen | Écart vs baseline (run 4) | Tokens moyens | Durée |
|---|--:|--:|--:|--:|--:|
| lean-skills | 13/14 | 0,089 $ | −65 % | 61 149 | 24 s |
| lean-effort-routed | 14/14 | 0,020 $ | −92 % | 59 973 | 16 s |

- Garder les skills ne coûte presque rien (0,089 $ contre 0,084 $ sans skills au run 4).
- L'échec unique est une répétition de `shop-bug` en Opus (l'autre répétition réussit) : à surveiller, pas de tendance.
- Avec le routage de production, 4 tâches sur 7 passent en Haiku (renommer, fonction, question, tests) et 3 en Sonnet (docs, bug, relecture), sans échec : le coût moyen tombe à 2 centimes par tâche.
