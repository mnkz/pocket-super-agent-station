# Publier une release

État au 2026-12-12 : étapes 1 à 3 faites par Claude à la demande de l'utilisateur.

- Clé privée : `~/.tauri/pocket-super-agent-station.key` (hors dépôt, à sauvegarder hors ligne). Clé publique dans `tauri.conf.json`.
- Mot de passe de la clé : Gestionnaire d'identifiants Windows, cible `pocket-super-agent-station-updater-key`.
- Secrets GitHub `TAURI_SIGNING_PRIVATE_KEY` et `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` : définis.

Les étapes ci-dessous restent la procédure de référence (les noms de fichier `psas.key` valent pour `pocket-super-agent-station.key`).

## 1. Générer la paire de clés de signature

```sh
pnpm tauri signer generate -w "$HOME/.tauri/psas.key"
```

- Choisis un mot de passe. La commande écrit la clé privée (`psas.key`) et la clé publique (`psas.key.pub`).
- Garde la clé privée **hors du dépôt** (gestionnaire de mots de passe + une sauvegarde hors ligne). Ne la commite jamais. Si tu la perds, les installations existantes ne pourront plus se mettre à jour : il faudra réinstaller à la main avec une nouvelle clé.

## 2. Coller la clé publique

Dans `src-tauri/tauri.conf.json`, remplace la valeur `PLACEHOLDER_COLLER_ICI_LA_CLE_PUBLIQUE_...` de `plugins.updater.pubkey` par le **contenu** de `psas.key.pub` (une ligne). Tant que la valeur commence par `PLACEHOLDER_`, l'app désactive la recherche de mise à jour et n'envoie aucune requête. Commite ce changement.

Build local : `createUpdaterArtifacts` est activé, donc `pnpm tauri build` exige `TAURI_SIGNING_PRIVATE_KEY` (et `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`). Sans clé : `pnpm tauri build --config "{\"bundle\":{\"createUpdaterArtifacts\":false}}"`.

## 3. Ajouter les 2 secrets GitHub

Dépôt > Settings > Secrets and variables > Actions > New repository secret :

- `TAURI_SIGNING_PRIVATE_KEY` : le contenu de `psas.key`.
- `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` : le mot de passe choisi.

## 4. Passer le dépôt en public

Settings > General > Danger Zone > Change visibility > Public (`mnkz/pocket-super-agent-station`). L'installation en une ligne, l'API de releases et l'endpoint `latest.json` en ont besoin. Relis d'abord l'historique (pas de secret, pas de chemin personnel).

## 5. Activer GitHub Pages

Settings > Pages > Source : « GitHub Actions ». Puis Actions > Pages > Run workflow : le workflow génère `site/index.html` depuis `docs/BENCH.md` et le publie. Aperçu local : `pnpm bench:site` puis ouvre `site/index.html`.

## 6. Pousser le tag

La version est dans `package.json`, `src-tauri/Cargo.toml` et `src-tauri/tauri.conf.json` : garde les trois identiques au tag.

```sh
git tag v0.1.0
git push origin v0.1.0
```

Le workflow `release.yml` (Windows) construit et signe l'installateur NSIS, crée une release **en brouillon** avec `latest.json` et `SHA256SUMS`. Surveille-le dans l'onglet Actions (le workflow n'est jamais lancé ailleurs).

## 7. Publier le brouillon

Releases > le brouillon `v0.1.0` : vérifie les fichiers (`*-setup.exe`, `*-setup.exe.sig`, `latest.json`, `SHA256SUMS`), relis les notes, puis Publish release. Tant qu'il est en brouillon, ni `releases/latest` ni la mise à jour auto ne le voient. Teste ensuite `scripts/install.ps1` sur une machine propre.

## 8. Soumettre winget (et Scoop, en option)

- winget : copie `packaging/winget/` vers un dossier `manifests/m/mnkz/PocketSuperAgentStation/0.1.0/` d'un fork de `microsoft/winget-pkgs`, remplace `InstallerUrl` et `InstallerSha256` (ligne de `SHA256SUMS`, en majuscules), valide avec `winget validate`, teste avec `winget install --manifest`, puis ouvre une pull request.
- Scoop : copie `packaging/scoop/pocket-super-agent-station.json` dans un bucket à toi (ou le bucket `extras`), remplace `hash`, et vérifie le nom de l'exe extrait (`shortcuts`) en installant. `checkver` et `autoupdate` suivent ensuite les releases GitHub.

## SmartScreen

Aucun certificat Authenticode n'est acheté : l'installateur n'est pas signé au sens Windows. À la première installation (téléchargement navigateur ou `install.ps1`), SmartScreen peut afficher « Windows a protégé votre ordinateur » : « Informations complémentaires », puis « Exécuter quand même ». La réputation se construit avec les téléchargements. La signature Tauri (étape 1) protège les mises à jour, pas cet avertissement. Les README le disent aux utilisateurs.

## Publier une nouvelle version (cas courant)

1. Monte la version aux trois endroits, identique partout : `package.json`, `src-tauri/Cargo.toml` (`version`), `src-tauri/tauri.conf.json` (`version`). Commite.
2. Pose le tag `vX.Y.Z` sur ce commit et pousse-le (`git tag vX.Y.Z && git push origin vX.Y.Z`).
3. Le workflow `release.yml` construit, signe (secrets `TAURI_SIGNING_PRIVATE_KEY` et `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`) et crée une release en brouillon avec l'installateur, sa signature `.sig` et `latest.json`. Le champ `notes` de `latest.json` vient du corps de la release : c'est ce que l'app affiche comme « Nouveautés ».
4. Publie le brouillon : tant qu'il n'est pas publié, personne ne le reçoit.

## Comment l'app reçoit la mise à jour

- Réglage Paramètres > À propos > Mises à jour : « Ne pas vérifier », « Vérifier et me prévenir » (défaut) ou « Installer automatiquement ». L'ancien interrupteur est migré (activé : prévenir, désactivé : ne pas vérifier).
- Hors « Ne pas vérifier », le cœur Rust (`src-tauri/src/update.rs`) interroge `releases/latest/download/latest.json` au démarrage puis toutes les 6 h. Seul github.com est contacté, sans donnée envoyée. Un changement de réglage s'applique en une minute.
- L'état (à jour, disponible, téléchargement n %, prêt, erreur) est diffusé par l'événement `update-state`. La barre d'état affiche « Mise à jour X disponible » ; le clic ouvre un panneau (version, notes, « Installer et redémarrer » ou « Plus tard »). À jour : rien.
- « Prévenir » : rien n'est téléchargé ni installé sans clic. « Automatique » : téléchargement en arrière-plan ; la version prête s'installe à la fermeture de l'app, ou tout de suite avec « Redémarrer maintenant ».
- Avant d'installer, l'app prévient si des agents tournent (ils sont arrêtés) et demande confirmation.
- L'updater vérifie la signature avec la clé publique de `tauri.conf.json` : une archive non signée par la clé du projet est refusée.
- Tests : `cargo test update` (machine à états, planification, faux client sans réseau). En build debug, la commande `update_debug_inject` impose un état pour vérifier l'interface sans serveur.
