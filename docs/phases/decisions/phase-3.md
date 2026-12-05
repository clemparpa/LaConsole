# Décisions — phase 3 (Toutes les commandes du projet)

Référence : [état des lieux 03](../etat-des-lieux/03-avant-phase-3.md),
[spec des phases](../README.md#phase-3--toutes-les-commandes-du-projet).

Statut : **phase close le 2026-12-03** : décisions tranchées et
implémentées, démo de sortie faite (voir la fin du document), CI verte
(run `47153281723`). État suivant :
[état des lieux 04](../etat-des-lieux/04-avant-phase-4.md).

| # | Sujet | Statut |
|---|---|---|
| D3.0 | Branche de travail | ✅ tranchée |
| D3.1 | Plusieurs commandes | ✅ tranchée |
| D3.2 | Arguments venant de l'agent | ✅ tranchée (détails : D3.11) |
| D3.3 | `trusted` dans un pipe, `&&` et `;` | ✅ tranchée |
| D3.4 | Réinstallation des dépendances | ✅ tranchée |
| D3.4 bis | Détection d'un lockfile modifié | ✅ tranchée |
| D3.5 | Réseau `loopback`, API locale | ✅ tranchée |
| D3.6 | Une requête à la fois | ✅ tranchée |
| D3.7 | Limites connues de la phase 2 | ✅ tranchée |
| D3.8 | Tri du code v1 | ✅ tranchée |
| D3.9 | Démo sur une autre chaîne d'outils | ✅ tranchée |
| D3.10 | Décisions de la liste initiale déjà prises | ✅ tranchée |
| D3.11 | Détails des arguments | ✅ tranchée |

## D3.0 — Branche de travail

- **Décision (2026-12-03)** : la phase 3 continue sur `refondation`, sans
  fusion dans `main`.

## D3.1 — Plusieurs commandes

- **Décision (2026-12-03)** : noms libres déclarés par l'humain
  (`[a-z][a-z0-9-]*` : `build`, `lint`, `test`…). Chaque commande garde
  `program`, `args`, `timeout_secs`, `env` ; conteneur et volumes communs.
  `help` liste les commandes du manifeste, avec leur description et leur
  syntaxe.

## D3.2 — Arguments venant de l'agent

- **Options** : A. aucun argument ; B. arguments déclarés et typés ;
  C. arguments libres (dangereux : beaucoup d'outils acceptent des options qui
  changent leur configuration ou lancent autre chose).
- **Décision (2026-12-03)** : B, quatre types :
  - `path` : chemin relatif au repo, confiné, non sensible, ne commençant
    pas par `-` ;
  - `choice` : une valeur d'une liste déclarée ;
  - `int` : entier entre deux bornes déclarées ;
  - `flag` : présent ou absent ; présent, il ajoute des arguments fixes.

  Pas de texte libre en phase 3. Chaque argument est facultatif ou
  obligatoire et prend la place choisie par l'humain dans `args`.

## D3.3 — `trusted` dans un pipe, `&&` et `;`

- **Décision (2026-12-03)** :
  - `trusted` accepté en tête de pipe ; le pipe continue même si la commande
    échoue ; `code` et `kind = "exit"` sont ceux de la commande `trusted`
    (comme `pipefail`) ;
  - `2>&1` accepté ;
  - `&&` et `;` acceptés (`trusted build && trusted test`), chaque commande
    avec son propre délai ;
  - redirection vers un fichier toujours interdite (phase 4) ;
  - la sortie qui entre dans le pipe a une borne plus large que la réponse
    (ordre de grandeur : 16 Mio, début et fin gardés), pour que `grep` voie
    le milieu d'une longue sortie.

## D3.4 — Réinstallation des dépendances

- **Options** : A. l'humain seulement ; B. automatique avec réseau ;
  C. automatique avec réseau limité aux registres (proxy).
- **Décision (2026-12-03)** : A. Pas de réinstallation automatique pour le
  moment : quand les dépendances ne sont plus à jour, l'agent s'arrête et
  demande à l'humain de lancer `la-console install`.
- **Conséquence** : le critère de sortie « un changement de lockfile
  déclenche la réinstallation » est à reformuler (voir D3.4 bis).

## D3.4 bis — Détection d'un lockfile modifié

- **Question** : la console aide-t-elle l'agent à savoir qu'il faut demander
  `install` ?
- **Options** : A. rien : l'agent le déduit de l'échec des tests ;
  B. l'humain déclare `lockfiles = ["pnpm-lock.yaml"]` dans le manifeste ;
  `install` enregistre leur empreinte (dossier de configuration, hors du
  repo) ; si elle a changé, `trusted` répond `denied` : « pnpm-lock.yaml
  modifié depuis la dernière installation : demandez à l'humain de lancer
  `la-console install` ».
- **Décision (2026-12-03)** : B. L'humain déclare ses lockfiles ; l'agent
  sait ainsi quand demander à l'humain de relancer `install`. Aucune liste
  propre à une chaîne d'outils dans la console.
- **Critère de sortie reformulé** : « un changement de lockfile fait refuser
  `trusted` avec ce message ; après `install` par l'humain, les tests
  passent ».

## D3.5 — Réseau `loopback`, API locale

- **Décision (2026-12-03)** : A, rien de plus pour le moment. Le loopback
  interne au conteneur marche déjà (un test qui démarre son serveur sur
  `localhost`) ; c'est documenté. Pas d'accès à l'hôte, pas de services
  déclarés.

## D3.6 — Une requête à la fois

- **Décision (2026-12-03)** : A. La console traite une requête à la fois,
  même pendant une longue commande. Commandes en arrière-plan : plus tard si
  le besoin apparaît.

## D3.7 — Limites connues de la phase 2

- **Place disque des volumes** : **décision (2026-12-03)** : pas de gestion,
  pas besoin.
- **Images accumulées** : **décision (2026-12-03)** : `approve` supprime les
  anciennes images du repo après une construction réussie ; `clean --images`
  ajouté.
- **Point de montage créé par la console** : inchangé jusqu'à la phase 4.
- **`chown` requis dans l'image** : inchangé, documenté.
- **Console tuée net pendant une commande** : voir ci-dessous.

### Borne côté conteneur avec `timeout`

- **Contexte** : le délai est appliqué par la console. Si elle est tuée net,
  le conteneur tourne jusqu'à la fin de sa commande (il est supprimé au
  démarrage suivant de la console).
- **Options** :
  - A. rien de plus ;
  - B. lancer la commande par l'outil `timeout` de l'image
    (`--entrypoint=timeout`, `timeout -s KILL <délai + marge> <program>
    <args>`) : le conteneur s'arrête seul, même sans console ; présent dans
    les images courantes (GNU coreutils, busybox récent), absent des images
    minimales (distroless) ;
  - C. un processus de surveillance sur l'hôte qui survit à la console :
    plus lourd, et différent sur chaque système.
  - D. le harness surveille la console et supprime ses conteneurs quand
    elle meurt (étiquette `la-console.pid`) : facile pour un harness, mais
    rien ne nettoie si le harness lui-même est tué, et chaque harness doit le
    faire.
- **Décision (2026-12-03)** : B, sans dépendre de l'image de base : le
  Dockerfile généré par `la-console approve` copie un `timeout` statique,
  le binaire `busybox` de l'image officielle copié sous le nom `timeout`
  (busybox choisit son outil d'après le nom du fichier) :

  ```dockerfile
  FROM <image>
  COPY --from=busybox:1.37-musl /bin/busybox /usr/local/lib/la-console/timeout
  ```

  La commande est lancée par `--entrypoint=/usr/local/lib/la-console/timeout`
  avec `-s KILL <timeout_secs + 30> <program> <args>`. Le délai de la console
  reste la borne principale ; celui-ci ne sert que si la console a disparu.
  Le nettoyage au démarrage suivant reste en place.
- **Vérifié (2026-12-03, Docker Desktop)** : sur `rust:1.93`, les programmes
  de l'image restent les siens (`sh` = `dash`, `cargo` trouvé) ; `sleep 30`
  arrêté au bout de 2 s (code 137) ; code de sortie transmis (7) ;
  utilisateur non root, image en lecture seule, sans capacité : marche ; sur
  une image distroless (sans shell ni coreutils), le binaire s'exécute.
- **Dockerfile existant sans cette ligne** : `la-console approve` refuse,
  avec la ligne à ajouter dans le message. Le Dockerfile de ce dépôt sera
  complété puis réapprouvé.
- **Non retenu pour l'instant** : D (une commande `la-console cleanup` pour
  les harness reste possible plus tard).

## D3.8 — Tri du code v1

- **Décision (2026-12-03)** : suppression de `trusted.rs`, du
  `CommandSpec` `trusted` v1 et des options `trusted_file` /
  `trusted_sha256`. La validation des noms et le contrôle des chemins sont
  réécrits dans la v2 pour les types de D3.2.

## D3.9 — Démo sur une autre chaîne d'outils

- **Décision (2026-12-03)** : Node avec **pnpm** (plus proche de la
  réalité), `node_modules` en volume, `install` = `pnpm install`. Petit
  projet d'exemple dans le dépôt (`examples/pnpm-demo`), utilisé aussi par
  le job CI conteneur.

## D3.10 — Décisions de la liste initiale déjà prises

- **Décision (2026-12-03)** : confirmées : limites par défaut (D2.10),
  image par repo (D2.5), réseau pendant l'installation (D2.6, l'installation
  restant lancée par l'humain, D3.4).

## D3.11 — Détails des arguments

Décision (2026-12-03) : les trois recommandations ci-dessous.

- **Syntaxe côté agent** : `trusted test --file src/a.rs`
  (arguments nommés, `--nom valeur`, `--nom` seul pour un `flag`).
- **Place dans `args`** : un élément entier `"{file}"` est
  remplacé par la valeur, ou retiré si l'argument facultatif est absent ;
  pas de substitution au milieu d'une chaîne (`"--file={file}"` refusé).
- **`path`** : il doit exister (fichier ou dossier), dans
  le repo, hors des volumes.

## Implémentation (2026-12-03)

Commits sur `refondation`, chacun testé (fmt, clippy, tests du workspace,
tests réels du conteneur sur Docker Desktop) :

| Décision | Commit | Contenu |
|---|---|---|
| D3.8 | `50257ec` | `trusted.rs` v1 retiré, avec les primitives de shell hôte de `platform` |
| D3.1 | `06f4bc7` | noms libres, section `trusted` de `help` |
| D3.2, D3.11 | `f53b6d7` | arguments `path`, `choice`, `int`, `flag` (module `container/arguments.rs`) |
| D3.7 | `ccc4b5e` | `timeout` busybox copié dans l'image, refus sans la ligne |
| D3.7 | `0026146` | `approve` supprime les anciennes images, `clean --images` |
| D3.4 bis | `2e4e824` | `lockfiles`, refus de `trusted` jusqu'à `install` |
| D3.3 | `63e2ff8` | `trusted` en tête de pipe, `2>&1`, `&&`, `;` |
| D3.9 | `199558a` | `examples/pnpm-demo` et son test de bout en bout (job CI `container`) |

D3.5 (loopback) : vérifié par un test (serveur sur `localhost` joint, extérieur
coupé). Documentation : `docs/README.md`.

### Constats de l'implémentation

- **Option facultative `--opt valeur`** : ne s'écrit pas avec D3.11
  (`"--opt={x}"` refusé, `["--opt", "{x}"]` laisse `--opt` seul si `x` est
  absent). Contournement : une commande à part avec un argument obligatoire
  (`test-suite` de ce dépôt). À rouvrir si le besoin revient (par exemple une
  place qui regroupe plusieurs éléments).
- **pnpm et le repo en lecture seule** : sans `--store-dir` dans le `HOME`
  du conteneur, pnpm sonde la racine du projet pour y mettre son store et
  échoue. D'autres installeurs peuvent écrire à la racine : à documenter au
  cas par cas.
- **`;` se comporte comme `&&`** (défaut de la phase 1, inchangé) : arrêt au
  premier échec, seule la sortie de la dernière commande lancée revient.
- **Glob dans un argument** : refusé même entre quotes (le parseur marque tout
  mot qui contient `*?[{`) ; un nom de fichier qui contient ces caractères ne
  peut pas être passé en `path`.
- **Approbations d'avant la phase 3** : un Dockerfile sans la ligne `timeout`
  rend `trusted` indisponible jusqu'à sa mise à jour et une nouvelle
  approbation ; c'est le cas de ce dépôt sur la machine de l'utilisateur.

### Démo de sortie

- **Ce dépôt (2026-12-03, macOS, Docker Desktop)**, après `approve` et
  `install` par l'humain (avant `install` : `denied`, « dépendances jamais
  installées : demandez à l'humain de lancer `la-console install` ») :
  `trusted build`, `trusted lint`, `trusted fmt`, `trusted test`,
  `trusted test-suite --suite phase1_demo` et
  `trusted fmt && trusted lint && trusted build && trusted test` : ok ;
  `trusted test 2>&1 | grep -c 'test result: ok'` : 18 ; valeur hors liste :
  `denied`. Premier essai : `lint` et `fmt` en `kind: exit`, clippy et
  rustfmt absents de `rust:1.93` ; ajoutés au Dockerfile par l'humain
  (`rustup component add clippy rustfmt`) puis réapprouvé.
- **`examples/pnpm-demo`** : construire et tester, changement de
  `pnpm-lock.yaml` → refus → `install` → les tests passent ; couvert par le
  test `pnpm_demo_end_to_end` (vert sur Docker Desktop, et dans le job CI
  `container`).
