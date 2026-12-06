# la-console pour pi

Extension [pi](https://pi.dev) : l'agent de pi n'accède au dépôt que par
[LaConsole](https://github.com/clemparpa/LaConsole), une console confinée.

## Installation

```sh
pi install npm:la-console
```

L'extension utilise le binaire `la-console` du `PATH` s'il y en a un. Sinon,
elle télécharge celui de la release GitHub de même version que le paquet
(macOS arm64 et x64, Windows x64) et vérifie son empreinte SHA-256 avant de
le lancer. Les empreintes sont écrites dans le paquet npm au moment de la
release : elles ne viennent pas du serveur qui sert le binaire. Le binaire
est gardé dans `~/.pi/agent/la-console/bin/<version>/` et revérifié à chaque
session.

Sur une autre plateforme, installez le binaire vous-même :
`cargo install --git https://github.com/clemparpa/LaConsole la-console`.

Dans un dépôt qui n'a pas encore de `la-console.toml`, lancez `pi` puis tapez
`/la-console-init`. Vous pouvez aussi lancer `la-console init --root .`.
Relisez le fichier produit, surtout la liste des fichiers sensibles.

## Ce que fait l'extension

- Elle déclare un seul outil au modèle, `console`, qui exécute une ligne de
  commande dans LaConsole. Les outils de pi (`read`, `bash`, `edit`,
  `write`…) et ceux des serveurs MCP sont retirés, et tout autre appel
  d'outil est bloqué, appels imbriqués compris.
- Elle refuse la confiance projet : un dossier `.pi/` du dépôt (extensions,
  réglages, serveurs MCP) n'est jamais chargé. La console interdit
  d'ailleurs à l'agent d'écrire dans un dossier `.pi`.
- Si le projet est malgré tout de confiance (option `--approve`, ou une
  autre extension qui l'accorde), l'extension bloque tous les outils, y
  compris `console`.
- Elle refuse de démarrer, et bloque tous les outils, si la version de pi
  est antérieure à 1.1.0.
- Elle tient un journal de chaque session (requêtes, réponses, appels
  bloqués) hors du dépôt, dans `~/.pi/agent/la-console/journal/`.

## Limites

- Les autres extensions installées tournent dans le même processus que pi,
  avec vos droits : elles sont hors de la garantie de la console.
  L'extension les signale au démarrage si elles déclarent des outils ou
  des commandes.
- `AGENTS.md` et `CLAUDE.md` sont lus par pi quelle que soit la confiance :
  l'agent peut les modifier pour influencer les sessions suivantes.
- `pi --no-extensions` désactive l'extension, et avec elle l'enfermement.
- Les commandes que vous tapez avec `!` restent les vôtres : elles ne
  passent pas par la console.

## Développement

```sh
cargo build                 # à la racine du dépôt : binaire de test
cd integrations/pi
npm ci --ignore-scripts
npm run check               # types (tsc)
npm test                    # tests, dont deux dans le vrai pi, avec un modèle factice
```
