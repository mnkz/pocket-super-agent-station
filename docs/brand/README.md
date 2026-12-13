# Charte et logo

Le logo est le mot **psas** suivi d'un point aussi haut que les lettres. Une traînée de cercles part du rond du « p » et s'allume jusqu'au point : plusieurs agents, une seule station.

## Couleurs

| Rôle | Valeur |
|---|---|
| Fond | `#0A0A0D` |
| Surface | `#121217`, `#1E1E25` |
| Texte | `#F5F6FA` |
| Texte atténué | `#8E93A4` |
| Fond clair | `#F4F2EE`, texte `#121217` |
| Dégradé du point | `#FF2A00` → `#FF7A00` → `#FFE45C` (bas gauche vers haut droite) |

Police : Plus Jakarta Sans 800, interlettrage −4 % ([fichier et licence OFL](logo/fonts/)). Dans les fichiers du logo, les lettres sont des tracés : aucune police n'est nécessaire pour les afficher.

## Deux versions

- **Héros** (`logo-*`, `mark.svg`) : flou dégressif sur la traînée, léger grain et légère lueur sur le point. Pour l'écran de démarrage, le site, les visuels.
- **Plat** (`logo-flat-*`, `mark-flat.svg`, `favicon.svg`) : sans effet. Pour les petites tailles (moins de 48 px), l'en-tête de l'app et l'impression.

Les cercles de la traînée sont des couleurs pleines calculées pour un fond donné : prendre `*-dark` sur fond sombre et `*-light` sur fond clair.

## Fichiers

- [export/](export/) : logos (sombre, clair, avec ou sans nom complet), icône, favicon, icône d'app 1024 px (source de `pnpm tauri icon`).
- [social/](social/) : avatar, bannières X, LinkedIn, YouTube, Discord, aperçu GitHub, image Open Graph.
- [logo/](logo/) : planches d'essais 01 à 07 et scripts.

## Régénérer

```sh
cd docs/brand/logo
./export.sh                     # tous les SVG et PNG (export/, social/, docs/media/)
pnpm tauri icon docs/brand/export/app-icon-1024.png   # depuis la racine, puis retirer android/ et ios/
./render.sh planche07           # une planche d'essais
```

Il faut Python avec `fontTools` et `Pillow`, et Chrome (rendu PNG en mode headless). Les réglages du logo sont dans `logo/psaslogo.py` (`HERO`, `FLAT`).
