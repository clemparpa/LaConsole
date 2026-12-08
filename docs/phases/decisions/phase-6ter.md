# Décisions — phase 6 ter (livrer avec pi)

Référence : [état des lieux 06 ter](../etat-des-lieux/06ter-avant-phase-6ter.md),
[spec des phases](../README.md#phase-6-ter--livrer-avec-pi).

Statut : toutes tranchées par l'humain le 2026-12-07.

| # | Sujet | Statut |
|---|---|---|
| D6t.1 | Forme de l'extension | ✅ tranchée |
| D6t.2 | Arrivée du binaire | ✅ tranchée |
| D6t.3 | Nom du paquet npm | ✅ tranchée |
| D6t.4 | Plateformes de la première release | ✅ tranchée |
| D6t.5 | Critères de sortie | ✅ tranchée |
| D6t.6 | Enfermement de l'agent dans pi | ✅ tranchée |
| D6t.7 | Forme de l'outil et cycle de vie de la console | ✅ tranchée |
| D6t.8 | Dépôt sans `la-console.toml` | ✅ tranchée |
| D6t.9 | Publication (release GitHub, npm) | ✅ tranchée |
| D6t.10 | Versions de pi prises en charge | ✅ tranchée |

## D6t.1 — Forme de l'extension

- **Décision (2026-12-07)** : un paquet npm, source dans le dépôt sous
  `integrations/pi/`. Pas de `package.json` à la racine du dépôt Rust.

## D6t.2 — Arrivée du binaire

- **Décision (2026-12-07)** : l'extension utilise `la-console` du `PATH`
  s'il est présent, sinon télécharge le binaire de la release qui
  correspond à sa propre version et vérifie son empreinte SHA-256 avant
  de l'utiliser.
- Les empreintes sont écrites dans le paquet npm au moment de la release :
  elles ne viennent pas du même serveur que le binaire.

## D6t.3 — Nom du paquet npm

- **Décision (2026-12-07)** : `la-console` (même nom que le binaire et la
  crate). `laConsole` est impossible : npm refuse les majuscules.

## D6t.4 — Plateformes de la première release

- **Décision (2026-12-07)** : macOS (arm64 et x64) et Windows (x64).
  Linux plus tard.

## D6t.5 — Critères de sortie

- **Décision (2026-12-07)** : sur une machine sans Rust ni LaConsole,
  sur macOS et sur Windows, l'installation en quelques commandes
  (`pi install npm:la-console`, initialisation du dépôt, `pi`) suivie
  d'une session pi qui corrige un test rouge, sans aucun accès au dépôt
  hors de la console ; relecture du journal avec l'humain ; CI verte.

## D6t.6 — Enfermement de l'agent dans pi

- **Contexte** : voir les risques 1, 2 et 4 de l'état des lieux.
- **Options** : A. l'extension ne garde actif que son outil
  (`setActiveTools`) et bloque tout autre appel d'outil (`tool_call`),
  y compris MCP et appels imbriqués ; B. A, et l'extension refuse la
  confiance projet (`project_trust`), pour qu'un `.pi/` écrit par
  l'agent ne soit jamais chargé ; C. B, et `.pi/` ajouté aux zones
  toujours protégées de la console.
- **Recommandation** : C. A seul laisse le risque 2 ; B ne vaut que tant
  que l'extension est chargée ; C ferme le risque même hors de pi. Les
  autres extensions installées restent hors de la garantie : c'est
  documenté, et l'extension les signale au démarrage.
- **Décision (2026-12-07, recommandation retenue)** : C.
- **Mise en œuvre (validée par l'humain le 2026-12-07)** : si le projet
  est malgré tout de confiance pour pi (option `--approve` de l'humain, ou autre
  extension qui l'accorde) et contient des ressources `.pi`, l'extension
  bloque tous les outils, `console` comprise, plutôt que de tourner avec un
  `.pi` chargé (même principe que D6t.10).

## D6t.7 — Forme de l'outil et cycle de vie de la console

- **Options** : un seul outil `console` qui prend une ligne de commande
  (protocole actuel), ou plusieurs outils dès maintenant ; un processus
  `la-console` par session pi ou un par appel.
- **Recommandation** : un seul outil `console` (les outils dédiés Read,
  Edit, Write sont l'objet de la phase 7) ; un processus par session,
  relancé s'il s'arrête ; journal des requêtes et réponses conservé
  hors du dépôt pour la relecture.
- **Décision (2026-12-07, recommandation retenue)**.

## D6t.8 — Dépôt sans `la-console.toml`

- **Options** : l'outil refuse avec un message qui donne la commande
  `la-console init` à lancer par l'humain ; ou une commande pi
  (`/la-console-init`) que seul l'humain peut taper.
- **Recommandation** : les deux. L'agent ne peut jamais l'initialiser
  lui-même.
- **Décision (2026-12-07, recommandation retenue)** : les deux.

## D6t.9 — Publication

- **Options** : workflow GitHub déclenché par un tag, qui compile, publie
  la release, puis publie sur npm avec un jeton en secret du dépôt ; ou
  release automatique et publication npm faite à la main par l'humain.
- **Recommandation** : release GitHub automatique sur tag ; publication
  npm à la main par l'humain au début (aucun jeton npm dans le dépôt),
  automatisée plus tard si besoin.
- **Décision (2026-12-07)** : tout automatique. Un tag compile, publie la
  release GitHub puis le paquet npm. Moyen d'authentification auprès de
  npm (publication de confiance par OIDC, sans secret, ou jeton en secret
  du dépôt) à fixer à l'implémentation, avec l'humain : c'est lui qui
  configure le compte npm.
- **Authentification npm (2026-12-07)** : publication de confiance par
  OIDC, sans secret. npm exige que le paquet existe : la première
  publication est faite à la main par l'humain, qui déclare ensuite le
  workflow `release.yml` comme éditeur de confiance du paquet.

## D6t.10 — Versions de pi prises en charge

- **Recommandation** : version minimale déclarée en `peerDependencies`
  (celle qui a `setActiveTools`, `tool_call` et `project_trust`) ;
  l'extension refuse de démarrer si une de ces API manque, plutôt que de
  tourner sans enfermement.
- **Décision (2026-12-07, recommandation retenue)**.
