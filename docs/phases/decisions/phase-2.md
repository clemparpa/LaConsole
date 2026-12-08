# Décisions — phase 2 (Tester)

Référence : [état des lieux 02](../etat-des-lieux/02-avant-phase-2.md),
[spec des phases](../README.md#phase-2--tester).

Statut : **toutes les décisions sont tranchées (2026-12-03)**.
L'implémentation de la phase 2 peut commencer.

| # | Sujet | Statut |
|---|---|---|
| D2.0 | Branche de travail | ✅ tranchée |
| D2.1 | Approbation du manifeste | ✅ tranchée |
| D2.2 | Format du manifeste v2 | ✅ tranchée |
| D2.3 | Conteneur aussi sur macOS | ✅ tranchée |
| D2.4 | Moteur de conteneur, absence de moteur | ✅ tranchée |
| D2.5 | Image du conteneur | ✅ tranchée |
| D2.6 | Installation des dépendances | ✅ tranchée |
| D2.7 | Volumes persistants | ✅ tranchée |
| D2.8 | Repo monté en lecture seule, masquage | ✅ tranchée |
| D2.9 | Cycle de vie du conteneur | ✅ tranchée |
| D2.10 | Durcissement et limites | ✅ tranchée |
| D2.11 | Environnement du conteneur | ✅ tranchée |
| D2.12 | Forme de la réponse | ✅ tranchée |
| D2.13 | Sort du code `trusted` v1 | ✅ tranchée |
| D2.14 | Tests, CI et démonstration | ✅ tranchée |

Vocabulaire : le **harness** est le programme qui lance la console pour
l'agent (Claude Code, etc.). Une **commande CLI** (`la-console approve`) est
lancée par l'humain dans un terminal, ou par le harness à sa demande ; elle
n'existe pas dans le protocole JSON, donc l'agent ne peut pas la lancer.

## D2.0 — Branche de travail

- **Décision (2026-12-03)** : pas de fusion maintenant. La phase 2 continue
  sur `refondation`.
- **Conséquence** : la nightly planifiée sur `main` reste rouge jusqu'à la
  fusion (décision du 2026-12-03, état des lieux 02).

## D2.1 — Approbation du manifeste

- **Contexte** : aujourd'hui, l'empreinte sha256 est passée en option de
  ligne de commande et le fichier est relu à chaque exécution : l'empreinte
  contrôlée n'est pas forcément celle du contenu chargé (état des lieux 01).
- **Options** : A. version commitée (`HEAD:trusted.toml`) ; B. approbation
  stockée hors du repo ; C. les deux.
- **Décision (2026-12-03)** : B. Une commande CLI `la-console approve`, que
  l'humain lance (directement ou via le harness), jamais l'agent : elle
  n'existe pas dans le protocole. Elle affiche le manifeste et enregistre son
  empreinte dans le dossier de configuration de l'utilisateur, comme les
  autres CLI (`~/.config/la-console/` sur Linux, l'équivalent de chaque
  système sur macOS et Windows). La console lit le manifeste une fois,
  calcule l'empreinte sur ces octets-là, refuse s'ils ne sont pas approuvés.
- **Motif** : indépendant de git ; l'agent n'a accès ni à la commande ni au
  stockage ; corrige le défaut de l'empreinte.

## D2.2 — Format du manifeste v2

- **Ce qu'est le manifeste** : le fichier `trusted.toml`, écrit par
  l'humain dans le repo, qui dit quelles commandes l'agent a le droit de
  lancer et comment. L'agent tape `trusted test` ; la console cherche dans
  le manifeste ce que `test` veut dire.
- **Décision (2026-12-03)** : une seule commande (`test`) en phase 2, sans
  argument venant de l'agent, **sans shell** (`program` + `args`, `program`
  cherché dans le `PATH` de l'image). Champs inconnus refusés. Le format
  garde une table par commande pour accueillir plusieurs commandes en
  phase 3 sans rupture.

  ```toml
  version = 2

  [commands.test]
  description = "Tests du projet"
  program = "cargo"
  args = ["test", "--workspace"]
  timeout_secs = 900
  env = { RUST_BACKTRACE = "1" }   # D2.11

  [container]
  image = "rust:1.83"                                  # D2.5
  install = { program = "cargo", args = ["fetch"] }   # D2.6
  volumes = ["target"]                                 # D2.7
  ```

- **Motif** : le shell est la source principale des défauts de l'état des
  lieux 01 ; une commande au besoin plus complexe passe par un script du
  projet (`package.json`, `Makefile`).

## D2.3 — Conteneur aussi sur macOS

- **Décision (2026-12-03)** : conteneur sur les 3 systèmes, pas de Seatbelt.
- **Motif** : un seul backend, moins de problèmes.
- **Conséquence** : la commande tourne sous Linux, même sur macOS ; les
  binaires produits (`target/`, modules natifs) vont dans des volumes
  séparés (D2.7).

## D2.4 — Moteur de conteneur, absence de moteur

- **Décision (2026-12-03)** : la CLI `docker`, en visant **Docker Desktop
  et Rancher Desktop en mode `dockerd (moby)`** ; les deux doivent marcher.
  Rancher en mode `containerd` (`nerdctl`) et Podman : plus tard. Sans
  moteur, ou moteur arrêté : `trusted` répond `denied` avec un message
  clair (indispensable), qui mentionne le mode `dockerd` de Rancher. La
  console ne démarre jamais le moteur.

## D2.5 — Image du conteneur

- **Pistes étudiées** : A. image officielle déclarée dans le manifeste ;
  B. Dockerfile dans le repo ; C. devcontainer ; D. images publiées par
  LaConsole.
- **Décision (2026-12-03)** : A + B, pas d'image maison. Le manifeste
  déclare une image de base (`image = "rust:1.83"`). Un Dockerfile du repo
  part de cette image (`FROM`), et l'humain y ajoute ce qu'il veut (pnpm,
  navigateur, `ENV`…). `la-console approve` construit l'image à partir de
  ce Dockerfile ; l'approbation couvre le manifeste **et** le Dockerfile.
- **Précisions confirmées (2026-12-03)** : le Dockerfile est créé (s'il n'existe
  pas) par `la-console approve`, à l'emplacement
  `.la-console/Dockerfile`, avec seulement `FROM <image>` ; la console
  lance toujours l'image construite, jamais l'image de base directement ;
  toute modification du Dockerfile exige une nouvelle approbation (et une
  reconstruction). En phase 4, le Dockerfile sera en zone protégée.
- **Garde-fous étudiés (2026-12-03)** : limiter le contexte de
  construction à `.la-console/` (sinon un `COPY` peut inscrire un fichier
  sensible dans l'image) ; lancer l'image par l'identifiant enregistré à
  l'approbation (une étiquette comme `rust:1.83` change en amont).
- **Décision** : non retenus. Le manifeste et le Dockerfile sont écrits par
  l'humain et l'agent ne peut pas les modifier : ces erreurs sont de la
  responsabilité de l'humain. La construction a le réseau (utile pour les
  `RUN`) et n'a lieu que dans `la-console approve`, lancée par l'humain.

## D2.6 — Installation des dépendances

- **Décision (2026-12-03)** : une commande CLI `la-console install`, lancée
  par l'humain (directement ou via le harness), jamais par l'agent. Elle
  exécute la commande `install` du manifeste dans un conteneur **avec**
  réseau, mêmes montages et même masquage que pour les tests ; les
  dépendances vont dans les volumes persistants (D2.7). Les tests tournent
  sans réseau.
- **Motif** : un volume rempli par l'agent poserait le problème du réseau ;
  l'humain sait quand du code tiers tourne avec le réseau. Automatisation
  sur changement de lockfile : phase 3.

## D2.7 — Volumes persistants

- **Décision (2026-12-03)** : liste déclarée dans le manifeste
  (`volumes = ["target"]`, chemins relatifs au repo), plus un volume pour le
  `HOME` du conteneur (caches). Volumes nommés du moteur, propres à chaque
  repo. Aucune liste propre à une chaîne d'outils dans la console.

## D2.8 — Repo monté en lecture seule

- **Précision** : le repo est monté dans le conteneur (le dossier de
  l'hôte, pas une copie) ; la question était le mode du montage.
- **Décision (2026-12-03)** : **lecture seule**. La commande n'écrit que
  dans les volumes déclarés (D2.7) et `/tmp`. L'humain qui veut un dossier
  inscriptible (snapshots…) le déclare dans `volumes`. Fichiers sensibles
  recouverts (fichier ou dossier vide, en lecture seule ; refus si le
  recouvrement échoue).
- **Motif** : en phase 2 l'agent n'écrit pas ; une commande de test ne doit
  pas pouvoir modifier le code. Lecture-écriture à reconsidérer en phase 4.
- **Volume ou dossier inscriptible** : un volume (D2.7) est un espace du moteur,
  **séparé** du dossier de l'hôte : déclaré sur `__snapshots__`, il
  **cache** les snapshots du repo dans le conteneur (le test part d'un
  dossier vide) et ce que le test y écrit ne revient pas dans le repo de
  l'hôte. Pour `target` ou `node_modules` c'est ce qu'on veut ; pour des
  snapshots, il faudrait plutôt un dossier du repo monté en écriture
  (`writable = ["__snapshots__"]`), ce qui rouvre une écriture dans le
  repo.
- **Décision (2026-12-03)** : volumes seulement en phase 2 ; les dossiers
  du repo inscriptibles sont reportés en phase 4, avec les zones protégées.

## D2.9 — Cycle de vie du conteneur

- **Mesure sur ce Mac (Docker Desktop, 2026-12-03)** : créer et détruire un
  conteneur ≈ 0,2 à 0,3 s ; `exec` dans un conteneur lancé ≈ 0,05 s.
- **Décision (2026-12-03)** : un conteneur par commande (`run --rm`,
  `--init`), détruit à la fin, au timeout ou à l'arrêt de la console ;
  conteneurs étiquetés, orphelins supprimés au démarrage de la console.
- **Motif** : plus sûr ; arrêt complet garanti, aucun état ni processus ne
  passe d'une commande à l'autre, aucun conteneur ne reste pour une session
  inactive.
- **Plus tard, peut-être** : conteneur par session, recréé après tout
  timeout.

## D2.10 — Durcissement et limites

- **Décision (2026-12-03)** : réseau coupé, capacités retirées,
  `no-new-privileges`, système de fichiers de l'image en lecture seule,
  utilisateur non root, socket du moteur jamais monté. Les valeurs des
  limites (mémoire, processus, CPU) sont écrites par `la-console init` dans
  `la-console.toml`, modifiables comme la liste des fichiers sensibles.
  `timeout_secs` reste par commande dans le manifeste.

## D2.11 — Environnement du conteneur

- **Précision** : `npm`, `cargo`, `node` sont ceux de l'image, trouvés par
  le `PATH` de l'image ; le problème du `PATH` fixe disparaît.
- **Décision (2026-12-03)** : variables configurables dans l'image (`ENV`
  du Dockerfile, D2.5) et dans le manifeste (`env`, valeurs fixes). Aucune
  variable de l'hôte n'est transmise. Les valeurs écrites dans le repo sont
  publiques : jamais de secret.

## D2.12 — Forme de la réponse

- **Décision (2026-12-03)** : stdout et stderr lus en parallèle et rendus
  séparés ; `code` = code de sortie de la commande ; `kind = "exit"` quand
  la commande a tourné et échoué ; timeout → `limit` ; troncature qui garde
  le début (20 %) et la fin (80 %) de chaque flux, avec le nombre d'octets
  coupés, mémoire bornée pendant la lecture ; masquage des secrets comme
  partout ; `trusted` refusé dans un pipe, une redirection, `;` ou `&&` en
  phase 2.

## D2.13 — Sort du code `trusted` v1

- **Contenu actuel** : `sh -c` sur l'hôte, `HOME` temporaire sur l'hôte,
  empreinte en option, lecture des sorties (`run_child`), format v1,
  `flags`, `no_path_check`, validation des noms.
- **Décision (2026-12-03)** : rien n'est supprimé en phase 2. `trusted.rs`
  reste tel quel et inaccessible ; la v2 s'écrit dans un nouveau module. Le
  tri (reprendre `flags`, contrôle des chemins, validation des noms ;
  supprimer le reste) se fait en phase 3.

## D2.14 — Tests, CI et démonstration

- **Décision (2026-12-03)** : tests réels du conteneur en CI sur Linux.
  Démonstration manuelle sur macOS, sur la machine de l'utilisateur
  (Docker Desktop allumé par l'utilisateur ; je peux l'utiliser pour les
  tests). Pas de démo Windows en phase 2 (pas de machine disponible) ; sur
  les runners macOS et Windows de la CI, seuls les tests sans moteur
  tournent (refus clair).
- **Conséquence** : le critère de sortie « démo sur Windows » de la
  phase 2 est reporté (plan des phases mis à jour).

## Limites connues à la fin de l'implémentation (2026-12-03)

Relevées pendant l'implémentation, **non tranchées** : à reprendre dans
l'état des lieux 03 (avant la phase 3), qui proposera pour chacune une
décision et une phase.

| Limite | Effet | Phase pressentie |
|---|---|---|
| Place disque des volumes non bornée | une commande de test peut remplir le disque du moteur (`target`, `HOME`) | 3 |
| `clean` ne supprime que les volumes (D2.7) | chaque nouvelle approbation laisse une image dans le moteur | 3 |
| `help` ne liste pas `trusted` ni les commandes du manifeste | l'agent doit apprendre `trusted test` par le harness | 3 (plusieurs commandes) |
| Console tuée net (`SIGKILL`) pendant une commande | le conteneur tourne jusqu'à la fin de sa commande ; supprimé au démarrage suivant | 3 |
| Point de montage d'un volume absent du repo | la console le crée (dossier vide) : seule écriture de la console dans le repo | 4 (zones protégées) |
| Préparation des volumes par `chown` | l'image doit contenir `chown` (toutes les images courantes l'ont) | à évaluer |
