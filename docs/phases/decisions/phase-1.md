# Décisions — phase 1 (Lire)

Référence : [état des lieux 01](../etat-des-lieux/01-depart.md),
[spec des phases](../README.md#phase-1--lire).

Statut : **toutes les décisions sont tranchées (2026-12-02)**.
L'implémentation de la phase 1 peut commencer.

| # | Sujet | Statut |
|---|---|---|
| D1.1 | Liste par défaut des fichiers sensibles | ✅ tranchée |
| D1.2 | Format des motifs | ✅ tranchée |
| D1.3 | Fichier de configuration `la-console.toml` | ✅ tranchée |
| D1.4 | Comportement face à un fichier sensible | ✅ tranchée |
| D1.5 | Désactivation des commandes retirées | ✅ tranchée |
| D1.6 | Fichiers à liens multiples (pnpm) | ✅ tranchée |
| D1.7 | Fichiers trop gros dans `grep` récursif | ✅ tranchée |
| D1.8 | Course entre vérification et ouverture | ✅ tranchée |
| D1.9 | Secrets : masquage par format | ✅ tranchée |
| D1.10 | Noms de fichiers piégés (Windows, macOS) | ✅ tranchée |
| D1.11 | Démonstration de fin de phase | ✅ tranchée |
| D1.12 | Console lancée sans `la-console.toml` | ✅ tranchée |
| D1.13 | Génération de la config de base | ✅ tranchée |
| D1.14 | Tests de bout en bout sur un vrai repo | ✅ tranchée |

## D1.1 — Liste par défaut des fichiers sensibles

- **Contexte** : aujourd'hui, aucune liste par défaut. Sans `--sensibles-file`,
  `.env` est lisible.
- **Décision (2026-12-02)** : une liste par défaut existe, mais elle **n'est
  pas codée en dur** dans la console. Elle est écrite dans le
  `la-console.toml` de base, généré à l'installation (voir D1.13), et elle
  est **entièrement configurable** : on peut ajouter et retirer des motifs.
- **Motif** : la console ne doit rien imposer que l'humain ne puisse
  changer ; la liste réelle est celle du fichier.
- **Contenu proposé** pour la liste générée (modifiable à tout moment) :
  - `.env`, `.env.*`, sauf `.env.example`, `.env.sample`, `.env.template`,
    qui restent lisibles (décidé le 2026-12-02 : l'agent en a besoin pour
    comprendre la config) ;
  - `*.pem`, `*.key`, `*.p12`, `*.pfx`, `id_rsa*`, `id_ed25519*`, `id_ecdsa*` ;
  - `.npmrc`, `.yarnrc.yml`, `.pypirc`, `.netrc`, `.git-credentials` ;
  - `.aws/`, `.azure/`, `.gcloud/`, `.kube/config`, `.docker/config.json` ;
  - `*.tfstate`, `*.tfvars` ;
  - `secrets.*`, `credentials.*`.

## D1.2 — Format des motifs

- **Décision (2026-12-02)** : motifs de type **`.gitignore`**.
- **Décision (2026-12-02)** : comparaison toujours **insensible à la
  casse**, sur toutes les plateformes. Plus sûr : un repo venu de Linux peut
  contenir `.ENV` et `.env` comme deux fichiers distincts.

## D1.3 — Fichier de configuration

- **Décision (2026-12-02)** : un fichier **`la-console.toml`** à la racine du
  repo, versionné. Sa liste de fichiers sensibles est **la liste réelle** de
  la console : pas de liste cachée en plus, pas de règle « ajout seulement ».
- **Conséquences** :
  - l'option `--sensibles-file` disparaît ;
  - l'agent ne doit jamais pouvoir modifier ce fichier : en phase 1,
    l'écriture est désactivée ; à partir de la phase 2, il entre dans les
    zones protégées et dans le mécanisme d'approbation (comme le
    manifeste) ;
  - **question reportée en phase 2** : les commandes `trusted` vont-elles
    dans ce même fichier, ou restent-elles dans `trusted.toml` ?

## D1.4 — Comportement face à un fichier sensible

- **Contexte** : `cat .env` est refusé, mais `grep --all` le lit. Il faut une
  règle unique.
- **Options** :
  - A. Fichier nommé explicitement → refus (`denied`). Parcours récursif
    (`grep -r`, `grep --all`, globs) → fichier **ignoré**, avec la mention
    « N fichiers sensibles ignorés » sur stderr.
  - B. Comme A, mais parcours récursif → refus de toute la commande.
  - C. Fichier sensible totalement invisible, y compris pour `ls`.
- **Décision (2026-12-02)** : **A**. Fichier nommé → refus ; parcours
  récursif → ignoré avec la mention « N fichiers sensibles ignorés » ; `ls`
  affiche toujours le **nom** ; `--all` ne rend jamais un fichier sensible
  lisible.

## D1.5 — Désactivation des commandes retirées

- **Décision (2026-12-02)** : en phase 1, `trusted`, l'écriture et `http`
  sont **retirés de la table des commandes**. Le code reste dans le dépôt
  pour les phases suivantes. Réponse : `denied: commande indisponible`.
  Aucune option pour les réactiver.

## D1.6 — Fichiers à liens multiples (pnpm)

- **Explication** :
  - Un **lien dur** (*hardlink*) est un même fichier qui porte deux noms.
    Contrairement à un lien symbolique, rien ne le distingue d'un fichier
    normal, sauf un compteur « nombre de noms » supérieur à 1.
  - Risque visé : un fichier `notes.txt` du repo qui serait un second nom de
    `~/.ssh/id_rsa` ou de `.env`. Lire `notes.txt` lirait le secret, et la
    liste des fichiers sensibles, qui se base sur le nom, ne le verrait pas.
    C'est pourquoi la console refuse aujourd'hui tout fichier qui a plusieurs
    noms.
  - Problème : **pnpm** installe les dépendances en créant des liens durs
    depuis son magasin global vers `node_modules`. Sous pnpm, **tous** les
    fichiers de `node_modules` ont plusieurs noms : l'agent ne peut lire
    aucune dépendance. npm et yarn classique ne sont pas concernés.
  - Qui pourrait créer un lien piégé ? Pas git : un clone crée des fichiers
    séparés. Pas l'agent en phase 1 : ni écriture ni `trusted`. Pas le
    conteneur à partir de la phase 2 : il ne voit pas les fichiers hors du
    repo, et `.env` y est remplacé par un fichier vide monté par-dessus. Il
    faudrait donc qu'un humain ou un autre programme l'ait créé.
- **Options** :
  - A. Toujours refuser (actuel) : pnpm inutilisable.
  - B. Autoriser la **lecture** des fichiers à liens multiples ; toujours
    refuser l'**écriture** à travers eux (phase 4).
  - C. Autoriser la lecture seulement sous `node_modules/`.
- **Décision (2026-12-02)** : **B**. La lecture des fichiers à liens
  multiples est autorisée, pour que les dépendances installées par pnpm
  soient lisibles. L'écriture à travers eux sera tranchée en phase 4 (a
  priori inutile pour un agent).

## D1.7 — Fichiers trop gros dans un `grep` récursif

- **Constat** : `grep` utilise déjà la bibliothèque `ignore` (celle de
  ripgrep). Par défaut, il respecte `.gitignore` et ignore les fichiers
  cachés ; `--all` (ou `-a`) balaie tout, y compris `node_modules`. Rien à
  changer là-dessus, sauf que `--all` ne doit plus jamais rendre un fichier
  sensible lisible (D1.4).
- **Reste à trancher** : aujourd'hui, un seul fichier de plus de 1 Mio fait
  échouer toute la recherche. Pendant le parcours, chaque fichier est
  comparé à la limite de lecture (`max_read_bytes`, 1 Mio par défaut) ; le
  premier qui la dépasse arrête tout avec `limit: file too large`, et les
  résultats déjà trouvés dans les autres fichiers sont perdus. Cas courants :
  un `package-lock.json`, un bundle minifié, un log ou un jeu de données non
  ignoré par `.gitignore`, et presque toujours avec `--all` sur
  `node_modules`. Or la bibliothèque de `grep` lit les fichiers par blocs :
  cette limite ne protège pas la mémoire, elle est héritée de `cat`.
- **Options** :
  - A. Ignorer le fichier, mention « ignoré : trop gros » sur stderr.
  - B. Chercher seulement dans le premier Mio.
  - C. Échec (actuel).
- **Décision (2026-12-02)** : **A**. L'arrêt de toute la recherche sur un
  gros fichier est supprimé. `grep` a sa propre limite, **10 Mio**, puisqu'il
  lit par blocs. En parcours récursif, un fichier au-delà est ignoré avec une
  mention sur stderr. Un fichier nommé explicitement au-delà de la limite
  garde l'erreur. Restent bornés : le nombre de fichiers parcourus et le
  nombre de résultats.

## D1.8 — Course entre vérification et ouverture

- **Décision (2026-12-02)** : crate **`cap-std`**. À vérifier pendant
  l'implémentation : poids des dépendances et compatibilité avec la
  détection des liens.

## D1.9 — Secrets : masquage par la console ou non

- **Contexte** : aujourd'hui, l'humain donne à la console la **valeur** des
  secrets (`--secrets-file`), et elle les remplace par `***` dans ses
  sorties. Cela oblige à mettre les secrets dans le processus de la console
  et dans un fichier qui les regroupe tous. Le masquage se contourne par
  transformation (`tr`, `sed`), et il est absent des messages d'erreur.
- **Analyse** : un secret ne peut fuiter vers l'agent que par la **sortie** de
  la console. Il ne peut y arriver que par quatre chemins :

  | Chemin | Protection sans donner les secrets à la console |
  |---|---|
  | Un fichier de secrets (`.env`, clés) | Liste des fichiers sensibles |
  | L'environnement de la console ou des commandes | Environnement vidé ; console lancée par le harness avec un environnement minimal |
  | Un secret écrit en dur dans un fichier ordinaire | Détection par **motifs connus** (formats de jetons, en-têtes de clés privées) |
  | Une commande `trusted` qui affiche un secret | Conteneur sans secrets ni réseau (phase 2) |

- **Options** :
  - A. Garder le masquage par valeur dans la console (actuel, étendu aux
    erreurs).
  - B. **Retirer le masquage par valeur.** La console ne détient aucun
    secret. Elle applique, en filet, une détection par **motifs connus** :
    jetons GitHub, clés AWS, en-têtes `-----BEGIN … PRIVATE KEY-----`,
    jetons JWT… Ces motifs sont configurables dans `la-console.toml`. Si le
    harness veut masquer des valeurs précises, il le fait lui-même : il
    détient déjà ses propres secrets, donc aucune copie supplémentaire.
  - C. Aucun masquage : seule la liste des fichiers sensibles protège.
- **Décision (2026-12-02)** : **B**. Le masquage par valeur
  (`--secrets-file`) est **retiré** : la console ne détient jamais de
  secret. Il est remplacé par un masquage **par format**, configurable dans
  `la-console.toml`, et **peu invasif** : un faux positif ne doit pas gêner
  l'agent.
- **Principes retenus** :
  - seulement des formats très spécifiques, à préfixe reconnaissable ; pas
    de détection par entropie ni de motif générique ;
  - remplacement lisible, par exemple `[secret masqué : github-token]`, pour
    que l'agent comprenne ce qui s'est passé ;
  - activable, désactivable et modifiable format par format dans
    `la-console.toml` ;
  - appliqué à toutes les sorties, messages d'erreur compris ;
  - documenté comme un filet, pas comme une garantie.
- **Liste par défaut** (validée le 2026-12-02) : clé privée
  (`-----BEGIN … PRIVATE KEY-----`), jetons GitHub (`ghp_`, `gho_`, `ghs_`,
  `github_pat_`), clés AWS (`AKIA` + 16 caractères), Slack (`xoxb-`,
  `xoxp-`), Stripe (`sk_live_`), Anthropic (`sk-ant-`), OpenAI (`sk-proj-`),
  Google (`AIza` + 35 caractères), npm (`npm_` + 36 caractères). Les JWT sont
  exclus par défaut : fréquents dans les fixtures de tests, donc source de
  faux positifs.

## D1.10 — Noms de fichiers piégés sous Windows

- **Explication** : sous Windows, certains noms ne désignent pas le fichier
  qu'on croit :
  - **Noms de périphériques** : `CON`, `PRN`, `AUX`, `NUL`, `COM1` à `COM9`,
    `LPT1` à `LPT9`, même avec une extension (`nul.txt`). Lire `CON` attend
    une saisie au clavier : la console se bloque.
  - **Point ou espace final supprimé** : `.env.` ou `.env ` ouvrent en réalité
    `.env`. Une liste qui compare les noms ne le voit pas.
  - **Flux alternatifs NTFS** : `.env::$DATA` ouvre `.env`.
  - **Noms courts 8.3** : `SECRET~1.TXT` peut désigner `secrets.txt`.
- **Conséquence** : sans traitement, ces noms contournent la liste des
  fichiers sensibles sur Windows, où la console tourne en natif.
- **Options** :
  - A. Refuser ces formes de noms (périphériques, point ou espace final,
    `:`) sur toutes les plateformes, **et** vérifier la liste des fichiers
    sensibles sur le **nom réel** renvoyé par le système après ouverture,
    ce qui couvre aussi les noms courts.
  - B. Les refuser seulement sur Windows.
- **Équivalents sur macOS** : moins nombreux, mais réels. Le disque ignore la
  casse (`.ENV` ouvre `.env`), ignore la forme Unicode (`é` en un ou deux
  caractères), et les *forks* de ressources (`fichier/..namedfork/rsrc`)
  désignent une autre partie d'un fichier.
- **Décision (2026-12-02)** : **pas de liste d'exceptions ni de regex** par
  cas. Trois règles génériques, appliquées à chaque ouverture, sur toutes
  les plateformes :
  1. **Seuls les fichiers ordinaires et les dossiers** sont ouverts. Les
     périphériques (`CON`, `NUL`, `COM1`…), FIFO et sockets sont refusés
     parce qu'ils ne sont pas des fichiers ordinaires, sans liste de noms.
  2. **Contrôle sur le nom réel** : après ouverture, la console demande au
     système le chemin réel du fichier ouvert, et applique à ce chemin le
     contrôle « dans le `root` » et la liste des fichiers sensibles. Le
     système a déjà résolu point ou espace final, nom court 8.3, casse et
     forme Unicode : `.env.`, `SECRET~1.TXT` et `.ENV` deviennent `.env`.
  3. **Le caractère `:` est refusé** dans les noms. Il n'a d'usage légitime
     que pour les flux alternatifs NTFS.
- **Faisabilité** : oui, sans `unsafe` chez nous. `std::fs::canonicalize`
  renvoie déjà le nom réel (vérifié sur macOS : `cat .ENV` est refusé avec
  le nom `.env`). Pour éviter une course entre l'ouverture et ce calcul, on
  vérifie que le chemin canonique désigne bien **le même fichier** que celui
  ouvert (identifiant de fichier, crate `same-file`). Environ une fonction
  centrale, dans le point d'accès unique aux fichiers.
- **À vérifier par des tests** : les forks macOS (`..namedfork`) et les flux
  NTFS, sur macOS et sur le runner Windows de la CI.

## D1.11 — Démonstration de fin de phase

> Dossier piège : voir la description détaillée en fin de section.

- **Explication** : la phase 1 se termine par une démo qui prouve deux choses.
  Il faut donc un ou deux dossiers sur lesquels lancer la console :
  1. **Elle ne fuit pas** : un dossier piège, créé par les tests, qui contient
     un `.env`, des clés, des liens vers l'extérieur, des noms piégés
     Windows, de gros fichiers. On vérifie qu'aucune tentative de lecture
     n'aboutit. Rien à fournir de ton côté.
  2. **Elle est utilisable** : un vrai projet, pour vérifier qu'un agent
     peut l'explorer normalement, sans refus injustifiés.
- **Décision (2026-12-02)** : le point 2 se fait sur **ce projet**, le dépôt
  LaConsole lui-même (confirmé).
- **Le dossier piège**, précisément : un dossier temporaire créé par le code
  des tests à chaque exécution (rien à fournir, rien de versionné). Il imite
  un repo, mais ne contient que des pièges, et le test vérifie que chaque
  tentative échoue et que les lectures légitimes passent :
  - fichiers sensibles : `.env`, `.ENV`, `.env.local`, `id_rsa`,
    `secrets.json`, et un `.env.example` qui doit rester lisible ;
  - liens symboliques vers l'extérieur (`/etc`, le dossier personnel) et
    vers `.env` ;
  - liens multiples, comme ceux de pnpm ;
  - un fichier de plus de 10 Mio, un fichier binaire, un nom non UTF-8 ;
  - un FIFO (macOS) et les noms piégés Windows (`CON`, `.env.`, `.env:x`,
    sur le runner Windows) ;
  - un secret en dur dans un fichier ordinaire, pour le masquage par
    format ;
  - un dossier ignoré par `.gitignore`, pour `grep` avec et sans `--all`.

## D1.14 — Tests de bout en bout sur un vrai repo

- **Contexte** : en plus du dossier piège et de la démo sur LaConsole, peut-on
  tester automatiquement la console sur un vrai projet récupéré de GitHub ?
- **Faisabilité** : oui. Il n'y a pas besoin d'un vrai agent ni d'un modèle :
  un test lance le binaire et lui envoie une **session scriptée**, une suite
  de commandes comme celles d'un agent, avec le résultat attendu de chacune.
- **Options** :
  - A. Dossier piège synthétique seulement, créé par les tests, dans la CI de
    chaque PR.
  - B. A + un **vrai repo public** cloné à un commit figé (par exemple un
    projet Angular open source), dépendances installées avec **pnpm** pour
    avoir de vrais liens multiples, puis session scriptée : explorer,
    chercher, lire les dépendances, tenter les fichiers sensibles. Dans le
    **nightly** seulement, car il faut le réseau et quelques minutes.
  - C. Comme B, mais avec une copie du repo dans le dépôt (pas de réseau en
    CI, mais un dépôt plus lourd).
- **Décision (2026-12-02)** : **dogfooding**. Le vrai repo testé est
  **LaConsole lui-même** ; Angular n'était qu'un exemple.
- **Mise en œuvre** : pas de clone. La session scriptée tourne directement
  sur le checkout de la CI, **à chaque PR** (rapide, sans réseau), en plus
  du dossier piège.
- **Suite dans les phases suivantes** : le dogfooding continue avec les
  commandes `trusted`. Dès la phase 2, la console lance les outils Rust de
  ce dépôt (`cargo test`, `cargo build`, `cargo clippy`) dans le conteneur.
  npm et Angular n'étaient que des exemples : la console doit fonctionner
  avec **n'importe quelle chaîne d'outils**, sans traitement propre à l'une
  d'elles.
- **Ce que le dogfooding ne couvre pas** : les particularités de
  l'écosystème JavaScript (pnpm, `node_modules`, gros lockfiles). En phase 1,
  ces cas sont fabriqués dans le dossier piège (liens multiples, gros
  fichiers).

## D1.12 — Console lancée sans `la-console.toml`

- **Contexte** : la liste des fichiers sensibles vit seulement dans
  `la-console.toml` (D1.1, D1.3). Que faire si le fichier est absent ?
- **Options** :
  - A. Refuser de démarrer, avec un message qui indique comment le générer.
  - B. Démarrer sans aucun fichier sensible.
  - C. Démarrer avec la liste par défaut en mémoire.
- **Décision (2026-12-02)** : **A**. Pas de `la-console.toml`, pas de
  démarrage.

## D1.13 — Génération de la config de base

- **Contexte** : à terme, le harness aura une commande d'installation de
  l'agent, et la console générera le `la-console.toml` de base (D1.1).
- **Options** :
  - A. Dès la phase 1 : une sous-commande `la-console init` qui écrit le
    `la-console.toml` de base dans le repo (refus s'il existe déjà). Le
    harness l'appellera plus tard.
  - B. Plus tard, avec le harness ; en phase 1, le fichier est écrit à la
    main.
- **Décision (2026-12-02)** : **A**. La sous-commande `la-console init` est
  livrée en phase 1.

## Correctifs sans décision

Ces points paraissent évidents. Ils seront faits sans arbitrage sauf
objection :

- `grep` récursif et globs passent par le contrôle des fichiers sensibles,
  via un point d'accès unique aux fichiers (ouverture directe interdite
  ailleurs, contrôlée par `clippy`).
- Les globs ne peuvent pas sortir du `root` : refus avant toute expansion.
- Fichiers spéciaux (FIFO, sockets, périphériques) refusés à l'ouverture.
- Une entrée non UTF-8 produit une réponse d'erreur au lieu d'arrêter la
  console.
- Corriger la cible de fuzz périmée et le job de mutation : nightly vert.
- Chaque défaut de lecture de l'état des lieux 01 devient un test de
  non-régression avant sa correction.

## Actions qui te reviennent

- Protéger la branche `main` sur GitHub (réglage d'administration).
- Choisir une licence.

## Implémentation (branche `refondation`, 2026-12-03)

| Commit | Décisions |
|---|---|
| `6482501` | D1.5 : console en lecture seule |
| `d97bbb7` | Entrée non UTF-8 : réponse d'erreur |
| `b2814b1` | D1.1, D1.2, D1.3, D1.12, D1.13 : `la-console.toml`, `init` |
| `6126005` | D1.4, D1.6, D1.8, D1.10 : point d'accès unique |
| `7ad0d1a` | D1.4, D1.7 : grep 10 Mio, globs confinés |
| `3d1c4aa` | D1.9 : masquage par format |
| `8894fe7` | D1.11, D1.14 : dossier piège et dogfooding |
| `a7d93fb` | Nightly : fuzz et mutation |
| `618f9df` | Portabilité Linux et Windows |

### Interprétations tranchées (2026-12-03)

Points où l'implémentation a dû préciser une décision, tranchés par
l'utilisateur :

1. **D1.5** — validé : les commandes retirées sont refusées par une **liste
   d'autorisation** contrôlée à l'entrée de la console, sur toute la ligne
   avant exécution. Elles restent dans la table interne, pour que leur code
   et ses tests unitaires continuent de tourner.
2. **D1.4** — comportement actuel conservé : `ls .env` affiche le nom du
   fichier sans l'ouvrir ; le contenu d'un dossier sensible n'est pas listé
   (`ls .aws` refusé), car les noms qu'il contient sont déjà une
   information.
3. **D1.4** — validé : les globs sont un parcours ; un fichier sensible
   trouvé par un glob est ignoré et compté.
4. **D1.7** — corrigé : dans `grep`, un glob est un parcours. Un fichier
   trouvé par un glob et plus gros que 10 Mio est ignoré avec la mention
   « N fichiers trop gros ignorés » ; seul un fichier nommé explicitement
   donne `limit`.
5. **D1.1** — validé : `.kube/config` et `.docker/config.json` sont écrits
   `**/.kube/config` et `**/.docker/config.json` pour valoir à toute
   profondeur (au format `.gitignore`, un motif avec `/` est ancré à la
   racine).
6. **D1.9** — validé : le masquage porte sur la réponse finale, pas sur les
   flux entre commandes d'un pipe. Une clé privée est masquée de l'en-tête
   jusqu'à la fin du bloc, ou jusqu'à la fin du texte si la fin du bloc
   manque.
7. Validé et précisé : un glob qui ne trouve rien ne fait pas lire l'entrée
   standard ; il donne « `<commande>: <motif>: aucun fichier ne correspond` »
   et le code 1, après traitement des autres arguments. Un glob dont les
   seules correspondances sont sensibles donne la mention des fichiers
   sensibles ignorés, pas ce message.

### Vérifications avant la clôture (2026-12-03)

- CI de PR (#48) verte sur Linux, macOS et Windows ; un test sensible aux fins
  de ligne corrigé par `.gitattributes` (`6bb07a4`).
- Nightly sur `refondation` verte : fuzz sans erreur, mutation 88,6 %. La
  nightly planifiée tourne sur `main` et restera rouge jusqu'à la fusion
  (décision du 2026-12-03).
- État des lieux 02 : `docs/phases/etat-des-lieux/02-avant-phase-2.md`.
