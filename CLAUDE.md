# Pocket Super Agent Station

App desktop Tauri 2 : cœur Rust (`src-tauri/`), interface React + TS + Vite (`src/`). Plan et jalons : `docs/internal/PRD.md`. État courant : `docs/internal/STATE.md`.

## Rôles
- **Orchestrateur (Opus)** : découpe, brief, vérifie, commite. Ne code pas lui-même, sauf pour une retouche de moins de 10 lignes.
- **`dev` (Sonnet)** : implémente une tâche fermée et rend un rapport court.

## Règles d'économie de tokens
- Grep/Glob avant Read ; Read avec offset/limit sur les gros fichiers ; ne jamais relire un fichier qu'on vient d'éditer.
- Ne jamais lire `target/`, `node_modules/`, `dist/`, ni les lockfiles.
- Sorties courtes : `cargo build -q`, `cargo test -q`, `pnpm -s` ; sortie longue → `| tail -30`.
- La vérification se fait par commande (build, test, lint), pas par relecture.
- Un brief = un objectif, les fichiers concernés, le critère de fin et la commande de vérification.
- Rapport de `dev` en 15 lignes max : fichiers touchés, commande de vérif et résultat, blocages.
- Petits commits, un par tâche. Mettre `docs/internal/STATE.md` à jour à la fin de chaque tâche.
- Charger une skill seulement quand la tâche en a besoin, une fois.

## Tests et lancements de l'app
- Toujours une instance séparée : build debug (`pnpm tauri build --debug --no-bundle` ou `pnpm tauri dev`) avec `PSAS_INSTANCE=<nom>`. `PSAS_INSTANCE` n'existe qu'en debug : un build release lancé pour un test écrit dans la base principale de l'utilisateur, à ne jamais faire.
- La version installée de l'utilisateur utilise la base principale : ne jamais la lancer ni l'arrêter pour un test.

## Conventions
- Rust : `cargo fmt` + `cargo clippy -q -- -D warnings` avant commit. Logique métier en Rust, l'UI ne fait qu'afficher.
- TS : strict, pas de `any`. Textes d'interface dans les fichiers i18n (fr, en), jamais en dur.
- Commits en français, au présent.
