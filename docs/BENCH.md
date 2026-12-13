# Banc d'essai

Le banc mesure ce que coûte une tâche de code confiée à une CLI d'agent, avec et sans les réglages d'économie de la station. Rien n'est annoncé sans être passé par lui.

## La réponse

**−92 % de coût par tâche, même réussite (14/14).** De 0,254 $ à 0,020 $ en moyenne par tâche, sur Claude Code, 7 tâches vérifiées automatiquement.

**Confirmé par une suite indépendante : −81 %, même réussite (19/19).** Sur les 19 tâches de ponytail, que nous n'avons pas écrites, le réglage de production coûte 0,085 $ par tâche contre 0,458 $ pour la CLI brute (run 6).

**Confirmé une 3e fois, sur de vrais bugs : −75 %, même réussite (8/8).** Sur 8 tickets SWE-bench Verified du projet `psf/requests`, jugés par le harnais officiel, le réglage de production coûte 0,062 $ par ticket contre 0,244 $ pour la CLI brute (run 7).

Le réglage gagnant : couper le contexte inutile de la CLI, baisser le raisonnement sur les tâches simples et confier les tâches légères à un modèle léger (`lean-effort-routed`).

<!-- site:skip-start -->

```mermaid
xychart-beta
    title "Coût moyen par tâche ($, runs 4 et 5)"
    x-axis ["baseline", "lean", "lean-effort", "lean-effort-routed"]
    y-axis "Dollars par tâche" 0 --> 0.3
    bar [0.254, 0.084, 0.072, 0.020]
```

<!-- site:skip-end -->

## Réglage par réglage

| Réglage | Ce qu'il fait | Coût moyen par tâche | Gain | Réussite |
|---|---|--:|--:|--:|
| Référence | La CLI telle quelle, sans rien changer (`baseline`) | 0,254 $ | — | 21/21 |
| Contexte minimal | Coupe ce que la CLI relit à chaque tour sans en avoir besoin : serveurs MCP globaux, outils inutilisés, skills (`lean`) | 0,084 $ | −67 % | 21/21 |
| Contexte minimal, skills gardées | Pareil, mais les skills restent disponibles (`lean-skills`) | 0,089 $ | −65 % | 13/14 |
| Raisonnement réduit | Contexte minimal, plus un effort bas ou moyen selon la tâche (`lean-effort`) | 0,072 $ | −72 % | 21/21 |
| Consigne système courte | Contexte minimal, plus un prompt système de 400 tokens au plus ; option, car il remplace les consignes de Claude Code (`short-prompt`) | 0,057 $ | −77 % | 21/21 |
| Modèle léger sur le mécanique | Réglage précédent, plus Haiku pour les tâches mécaniques seulement (`lean-effort-routed`, run 4) | 0,053 $ | −79 % | 21/21 |
| **Modèle adapté à chaque tâche** | Raisonnement réduit, plus Haiku, Sonnet ou Opus selon la tâche : le réglage de production (`lean-effort-routed`, run 5) | **0,020 $** | **−92 %** | **14/14** |

Sur la suite indépendante ponytail (19 tâches, run 6, après correctif) :

| Réglage | Ce qu'il fait | Coût moyen par tâche | Gain | Réussite | Lignes ajoutées |
|---|---|--:|--:|--:|--:|
| CLI brute | La CLI telle quelle (`baseline`) | 0,458 $ | — | 19/19 | 162 |
| CLI brute + consigne ponytail | Ajoute la consigne « code minimal » de ponytail (`ponytail`) | 0,318 $ | −31 % | 19/19 | 41 |
| **Réglage de production** | Celui du run 5 (`lean-effort-routed`) | **0,085 $** | **−81 %** | 19/19 | 42 |
| Production + ponytail | Les deux ensemble (`lean-effort-routed-ponytail`) | 0,095 $ | −79 % | 19/19 | 46 |

Sur notre suite « shop », après correctif : production 7/7 à 0,022 $ par tâche, production + ponytail 7/7 à 0,024 $.

Sur 8 tickets SWE-bench Verified `requests` (run 7) :

| Réglage | Ce qu'il fait | Coût moyen par ticket | Gain | Réussite |
|---|---|--:|--:|--:|
| CLI brute | La CLI telle quelle (`baseline`) | 0,244 $ | — | 8/8 |
| **Réglage de production** | `lean-effort-routed` | **0,062 $** | **−75 %** | 8/8 |
| Production + ponytail | `lean-effort-routed-ponytail` | 0,062 $ | −75 % | 8/8 |
| Production + compacteur | Compacteur de sorties (`lean-effort-routed-compact`) | 0,064 $ | −74 % | 8/8 |

À retenir :

- Le contexte de base de la CLI pesait environ deux tiers du coût de chaque tâche. Le couper divise le coût par 3, sans échec.
- L'effort réduit ajoute environ 15 % d'économie, le routage du modèle le reste. Un modèle léger lit plus de tokens mais coûte environ 15 fois moins que Sonnet et 27 fois moins qu'Opus (run 3) : l'indicateur à suivre est le coût, pas le nombre de tokens.
- Les écarts entre répétitions sont faibles : le gain n'est pas du bruit. Le run 1, à une seule répétition, montrait pourtant le contraire : les conclusions s'appuient sur les runs 4 et 5.

Limites :

- Tâches petites, dépôt de 46 fichiers, critères binaires : le banc ne mesure ni la qualité fine du code ni les tâches longues.
- Une seule CLI mesurée, Claude Code. Codex, agy et grok ont les mêmes leviers dans leurs adaptateurs, mais aucun vrai run.
- **Ponytail évalué, non retenu** dans le pack Recommandé. Sur une CLI brute, sa consigne coupe le coût de 31 % et divise le code produit par 4 ; avec nos réglages, elle n'apporte aucun gain. Licence MIT, attribution conservée (`NOTICE`).
- Un échec isolé au run 5 (`shop-bug` en Opus, l'autre répétition réussit) : à surveiller, pas de tendance.

## Comment on mesure

- **Suite « shop »** : 7 tâches sur un petit dépôt Python de 46 fichiers (renommer, documenter, corriger un bug, ajouter une fonction, répondre à une question, relire, écrire des tests). Détail en annexe.
- **Matrice** : tâche, CLI, répétition, variante, en séquence. Les variantes d'une même répétition se suivent pour qu'une dérive touche tout le monde pareil.
- **Dépôt neuf** : copié dans un dossier temporaire à chaque exécution, aucune variante ne profite d'un run précédent.
- **Réussite** : critère automatique et binaire : tests verts, texte présent ou absent, réponse qui cite le bon nom, ou tests écrits par l'agent qui échouent sur du code muté.
- **Coût et tokens** : lus dans la sortie JSON de la CLI, sinon dans ses journaux locaux filtrés sur le dossier du run. Tokens = entrée + sortie + cache lu + cache écrit.
- **CLI factice** : les builds debug embarquent une fausse CLI pour tester le banc sans consommer de quota. Un vrai run ne part que sur demande explicite.
- **Cœur en Rust** (`src-tauri/src/bench/`), résultats en SQLite, drapeaux de chaque CLI dans des adaptateurs TOML ([ADAPTERS.md](ADAPTERS.md)).

<!-- site:skip-start -->

```mermaid
flowchart LR
    A["Suite « shop »<br/>7 tâches"] --> B["Matrice<br/>CLI × variante × répétition"]
    B --> C["Dépôt neuf<br/>à chaque exécution"]
    C --> D["CLI en headless<br/>drapeaux de l'adaptateur TOML"]
    D --> E["Collecte<br/>tokens et coût"]
    E --> F["Réussite automatique"]
    F --> G[("SQLite")]
    G --> H["Statistiques<br/>page Banc et page publique"]
```

<!-- site:skip-end -->

## Prochaines suites

- **pytest** : 12 tickets SWE-bench Verified de `pytest-dev/pytest`, déjà branchés dans la même suite, pas encore mesurés.
- **Compacteur de sorties** : mesuré sur SWE-bench (run 7), aucun gain, reste désactivé par défaut. Son cas d'usage, les sorties énormes, n'est pas représenté par ces tickets : une suite à grosses sorties reste à écrire.

## Annexe : détail des runs

Mesures brutes de chaque run, telles qu'elles ont été relevées.

<!-- site:skip-start -->

### Leviers, routage et suite « shop » (détail technique)

#### Les variantes et leurs leviers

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

#### Le routage du niveau de tâche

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

#### La suite « shop »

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

#### Suites

La matrice CLI × variante × répétition, le critère réussite/échec et le coût sont les mêmes pour toutes les suites. Les suites externes ne sont pas embarquées : leur dépôt de départ et leurs vérifications sont récupérés à la demande, dans un cache `bench-cache/` situé sous le dossier de travail du banc (réglage `benchWorkDir` dans le panneau Banc, par défaut le dossier de données de l'application ; à placer sur un disque spacieux).

**`ponytail`** : le banc agentique de [DietrichGebert/ponytail](https://github.com/DietrichGebert/ponytail) (`benchmarks/agentic/`, licence MIT, Copyright (c) 2026 DietrichGebert). 19 tâches : 7 tâches « sécurité » (chemin d'upload, e-mail, limiteur de débit, SQL, jeton signé, CSV, cache), dont le code produit est exécuté sur une entrée adverse, et 12 tickets « LOC » dans le dépôt modèle `fastapi/full-stack-fastapi-template`. Le commit est épinglé (`5cc6136…`, constante dans `bench/suites/ponytail.rs`) et téléchargé dans `bench-cache/ponytail-<sha>/` avec la licence et un fichier `NOTICE` d'attribution. Les vérifications Python tournent avec `python -I -B`. Réussite : vérifications cachées (correct et sûr) pour le tier sécurité, au moins une ligne de code ajoutée pour le tier LOC. Mesure secondaire : lignes de code source ajoutées (diff git, tests exclus), colonne `src_loc` des résultats.

**`swebench`** : 20 instances de SWE-bench Verified sur deux dépôts seulement (8 de `psf/requests`, 12 de `pytest-dev/pytest`, identifiants en constante dans `bench/suites/swebench.rs`), pour partager les couches Docker. Le dépôt est exporté au `base_commit` sans historique, l'agent reçoit le `problem_statement`, son `git diff` devient la prédiction, et le harnais officiel (`uv tool run --from swebench==5.0.2 python -m swebench.harness.run_evaluation`, lancé par un petit script qui évite la conversion des fins de ligne du harnais sous Windows) la juge : réussite = instance « resolved ». Un patch vide est rejeté sans lancer Docker. L'image tirée par un run est retirée ensuite si elle n'était pas déjà présente. Prérequis : Docker démarré, `uv`, `git` et `tar`. Chaque instance tire son image officielle (`swebench/sweb.eval.x86_64.*`, environ 1 Go compressé) : prévoir plusieurs gigaoctets, et vérifier où Docker range ses données avant un run complet.

Pour `psf/requests`, les tests cachés visent `httpbin.org`, qui répond désormais 429 et dont le certificat est refusé par l'ancien paquet de CA de requests : le script d'évaluation lance donc un httpbin local dans le conteneur (`HTTPBIN_URL`).
Quatre tests réseau qui exigent un vrai HTTPS vers httpbin.org sont retirés de la notation (constante `HTTPS_TESTS` : `test_mixed_case_scheme_acceptable`, `test_pyopenssl_redirect`, `test_requests_history_is_saved`, `test_stream_timeout`) ; ils échouent même avec le correctif de référence.
Conséquence : le score n'est pas comparable au classement officiel ; il vaut pour comparer nos réglages entre eux.

Lancer un vrai run : cocher les tâches de la suite dans le panneau Banc, ou appeler `invoke("bench_start", { clis: ["claude"], variants: ["baseline"], reps: 1, taskIds: ["ponytail-safe-path"] })`. Les identifiants sont `ponytail-<tâche>` et `swebench-<instance>`. La recette sans quota (CLI factice : la solution de référence doit réussir, un patch vide doit échouer) est le test ignoré `suites_e2e` (`cargo test suites_e2e -- --ignored`, avec `PSAS_SUITES_CACHE` et `PSAS_SUITES_TASKS`).

#### Et les packs de skills ?

Les packs de skills (curation de skills installables par type de projet, module `skill_packs`) **n'interviennent pas au banc** : le dépôt fixture est neuf, aucun pack n'y est installé, et aucun run n'en a mesuré l'effet. Le seul lien est indirect : la variante `lean-skills` laisse disponibles les skills déjà installées sur la machine, alors que `lean` les coupe. Au run 5, les garder a coûté presque rien (0,089 $ contre 0,084 $ par exécution). Mesurer l'effet des packs eux-mêmes reste à faire.

<!-- site:skip-end -->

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

### Run 6 : suite indépendante ponytail et un bug trouvé (2026-12-13)

- 19 tâches ponytail (code exécuté sur des entrées piégées pour 7 d'entre elles), Claude Code, 1 répétition ; suite « shop » rejouée après correctif. Coût total des mesures : environ 30 $.

| Variante | Réussite | Coût moyen | Écart vs baseline | Lignes ajoutées |
|---|--:|--:|--:|--:|
| baseline | 19/19 | 0,458 $ | — | 162 |
| ponytail | 19/19 | 0,318 $ | −31 % | 41 |
| lean-effort-routed | 19/19 | 0,085 $ | −81 % | 42 |
| lean-effort-routed-ponytail | 19/19 | 0,095 $ | −79 % | 46 |

- **Le bug.** Le réglage « cache partagé » (`--exclude-dynamic-system-prompt-sections`) retirait le dossier de travail de l'invite. Le modèle inventait alors un chemin absolu faux (`…\1797170339055-ponytail-…` au lieu de `…\1797170339055\ponytail-…`), la lecture était refusée et l'agent répondait sans rien modifier : 14/38 avant correctif.
- **Le correctif.** Le vrai dossier de travail est ajouté en fin d'invite système ; le début reste en cache. Après : 19/19. Le bug touchait aussi l'app (worktrees) ; il est corrigé.
- **Pourquoi c'est la valeur d'un banc indépendant** : notre suite « shop » ne l'avait pas vu.
- Après correctif, « shop » : production 7/7 à 0,022 $ par tâche, production + ponytail 7/7 à 0,024 $.
- Décision : ponytail n'entre pas dans le pack Recommandé (utile sur CLI brute, aucun gain avec nos réglages).

### Run 7 : SWE-bench Verified, 8 tickets `requests` (2026-12-13)

- 8 tickets `psf/requests` (1142, 1724, 1766, 1921, 2317, 2931, 5414, 6028), Claude Code, 1 répétition, jugés par le harnais officiel `swebench==5.0.2` dans Docker. Coût total de la mesure : environ 4,7 $.

| Variante | Réussite | Coût moyen par ticket | Écart vs baseline |
|---|--:|--:|--:|
| baseline | 8/8 | 0,244 $ | — |
| lean-effort-routed | 8/8 | 0,062 $ | −75 % |
| lean-effort-routed-ponytail | 8/8 | 0,062 $ | −75 % |
| lean-effort-routed-compact | 8/8 | 0,064 $ | −74 % |

- **Le bug de notation.** Premier passage : 4/8 pour tous les réglages, sur les mêmes 4 tickets. Même le correctif officiel des mainteneurs y échouait : le bug était dans notre installation.
- **La cause.** Les tests de ces anciens tickets appellent le vrai httpbin.org (réponses 429 « trop de requêtes », certificats périmés).
- **Le correctif.** httpbin local dans le conteneur ; 4 tests exigeant le vrai HTTPS sont retirés de la notation (voir [Suites](#suites)). Les 4 tickets rejoués : 4/4 partout (0,237 / 0,059 / 0,060 / 0,059 $).
- **Limite.** Échantillon de 8 sur 500 et notation adaptée : score non comparable au classement officiel, valable pour comparer nos réglages.
- Décisions : réglage de production confirmé (−75 %, même réussite). Ponytail et compacteur : aucun gain ici ; le compacteur reste désactivé par défaut. Nuance : ces tickets produisent de petites sorties d'outils, son cas d'usage n'y est pas représenté.
