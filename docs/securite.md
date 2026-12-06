# Sécurité

Ce document reprend ce qui reste vrai de l'ancienne spécification (`spec/`,
supprimée par la décision D5.8 ; l'historique git la garde). Les règles de
lecture, d'écriture et de `trusted` sont dans [README.md](README.md).

## Modèle de menaces

La console est pilotée par un **agent non fiable** : toute commande reçue
peut être hostile. Objectifs :

- aucune lecture ni écriture hors du `root` ;
- aucune lecture d'un fichier sensible par l'agent, aucune écriture d'une
  zone protégée ;
- aucune exécution en dehors des commandes intégrées et des commandes
  `trusted` déclarées et approuvées par l'humain ;
- aucun secret détenu par la console ;
- aucune sortie qui puisse être confondue avec la réponse de la console
  (une ligne JSON par réponse).

Principes : refus au doute (fail-closed), un seul point d'accès pour lire
(`access`) et un seul pour écrire (`write`), aucun `unsafe`
(`#![forbid(unsafe_code)]`).

## Confinement des chemins

- Le `root` est rendu canonique une fois, au démarrage ; tout chemin donné
  par l'agent est relatif à lui. `pwd` affiche `/` (D5.3), et un chemin qui
  commence par `/` part du root, comme dans un chroot (D5.26) ; seul un
  chemin absolu de l'hôte qui est déjà sous le root est pris tel quel.
- Toute résolution passe par `resolve` (contrôle) puis par le point d'accès
  (`cap-std`), qui ouvre sous le root : un chemin modifié entre le contrôle
  et l'ouverture ne peut pas en sortir.
- `/dev/null` est accepté comme cible ou source de redirection (D5.3), sans
  que rien n'y soit écrit ni lu.
- Refusés avant tout accès :
  - toute remontée `..` ;
  - l'octet NUL ;
  - les formes Windows absolues sur toutes les plateformes : lettre de
    lecteur `C:`, préfixes `\\…` ; sur Windows, tout `:` (flux alternatifs
    NTFS) ; sur macOS et Linux, tout `\` (jamais un séparateur).
- Les liens symboliques sont suivis puis contrôlés : une cible hors du root
  est refusée.
- Un fichier sur un autre volume que le root est refusé. Un fichier à liens
  multiples (liens durs, pnpm) reste lisible (D1.6).
- Les globs sont refusés avant toute expansion s'ils sortent du root ; chaque
  résultat repasse par `resolve`.
- Les messages ne montrent jamais le chemin de l'hôte (D5.12).

## Plateformes

Un seul module connaît le système (`platform`) :

- identité d'un fichier : `st_dev`/`st_ino`/`nlink` sur macOS et Linux ;
  numéro de série du volume, index du fichier et nombre de liens sur Windows
  (`winapi-util`, `GetFileInformationByHandle`) ;
- chemins rendus canoniques avec `dunce` sur Windows (pas de préfixe
  `\\?\`) ;
- chemins internes (résultats des parcours et des globs) toujours relatifs,
  avec des `/`, avant de repasser par `resolve`.

`trusted` tourne dans un conteneur (phase 2) ; sans moteur, elle est refusée
avec un message clair. Il n'y a pas d'autre bac à sable (D5.7).

## `git` intégré

La commande `git` (phase 6) lit le dépôt dans le processus de la console,
avec `gix` (D6.1) :

- aucun programme lancé : ni driver de diff, ni `textconv`, ni filtre
  (`clean`/`smudge`, git-lfs), ni hook. Diffs, `blame` et comparaison de
  l'arbre de travail passent par le moteur de la console, sans driver
  (D6.23) ;
- aucune écriture dans `.git` : ni index (jamais rafraîchi), ni verrou, ni
  reflog (D6.13) ; aucun accès réseau, `remote` et `config` refusés
  (D6.7, D6.17) ;
- ouverture isolée (D6.12) : configuration globale et système, variables
  `GIT_*` et inclusions ignorées ; `.git` à la racine seulement (dossier,
  fichier qui désigne un dossier sous la racine, ou worktree lié vérifié,
  D6.19) ; `.git` lien symbolique refusé ; `commondir`, objets et
  alternates hors de la racine refusés (D6.22). Les options globales qui
  changent de dépôt (`-C`, `--git-dir`…) sont refusées ;
- `.git` toujours sensible pour les autres commandes (D6.25) : `cat`,
  `grep`, `head`… ne lisent jamais sa configuration ni ses journaux de
  références ; seule la commande `git` les lit, et refuse `config`,
  `remote` et `reflog` ;
- fichiers sensibles (D6.10) : nom affiché, contenu jamais (diff, `show`,
  `blame`, `grep`), quelle que soit la version ; l'arbre de travail est lu
  par le point d'accès de la console (`access`), avec ses règles ;
- budget (D6.14) : temps de commande, taille de sortie, borne de lecture
  par fichier ; masquage par format sur toute la sortie (D6.11).

## Limites connues

- Un lien dur, dans le dépôt, vers un fichier hors du dépôt mais sur le même
  volume est lisible : rien ne le distingue d'un fichier ordinaire à liens
  multiples (D1.6). Créer un tel lien demande un accès à l'hôte.
- Sur ReFS (Windows), l'index de fichier n'est pas garanti unique.
- Le masquage des secrets par format est un filet : une transformation
  (`sed`, `tr`) peut produire une chaîne qui ne ressemble plus au format
  (D1.9).
- **Noms qu'APFS confond** (D6b.9, mesuré sur macOS 15) : la casse, `ſ`
  et `s`, le signe Kelvin et `k`, `ß` et `ss`, les formes NFC et NFD, les
  ligatures (`ﬃ`), le signe angström et `Å`, `ς` et `σ`. Il distingue `ı`,
  `İ`, les lettres pleine chasse et les caractères invisibles. La console
  refuse toutes ces variantes d'une zone à l'écriture, sur tous les
  systèmes (D6b.2).
- **Conteneur** (D6b.9) : le profil seccomp par défaut du moteur est exigé
  explicitement (`seccomp=builtin`) ; Docker Desktop a été observé réglé
  sans filtre. Un volume neuf est vide : rien du dossier du dépôt qu'il
  cache n'y est recopié. Les messages du moteur cités à l'agent masquent le
  dossier de configuration (`<config>`) et le dossier personnel (`~`).
- **Secrets et `trusted`** (D6b.1) : la console empêche l'agent de lire un
  fichier sensible ; elle ne garantit pas que du code exécuté dans le
  conteneur `trusted` ne le lise pas. Les fichiers sensibles y sont
  recouverts par leur nom exact ; sur un système de fichiers insensible à
  la casse ou à la normalisation (macOS, et probablement Windows), une
  autre forme du nom atteint le vrai fichier. Le nom est construit par le
  code pendant son exécution : aucun filtre des commandes de l'agent ne
  peut l'empêcher, et la sortie de la commande revient à l'agent, donc
  peut quitter la machine avec la conversation, malgré l'absence de
  réseau. Consigne : pas de secret dans un dépôt où `trusted` est utilisé ;
  `la-console approve` liste les fichiers sensibles présents.
- **Fichiers des outils de l'hôte** (D6b.5) : réglages d'agent ou
  d'éditeur, hooks, `.envrc`, fichiers de CI ne sont pas protégés par
  défaut. L'agent peut les modifier ; un outil de l'hôte les relira ou les
  exécutera plus tard, hors de tout confinement. C'est à l'humain de les
  déclarer dans `[protected_files]` ; le gabarit de `la-console init`
  propose des exemples en commentaire.
- Pour une commande `writes = true`, la création ou le déplacement d'une
  zone protégée est détecté après coup, pas empêché ; la console se
  verrouille alors (D4.7), jusqu'à `la-console unlock`, y compris après un
  redémarrage (D6b.3). Sur un système de fichiers insensible à la casse
  (macOS), la commande peut aussi **réécrire** un fichier protégé existant
  en l'écrivant sous un autre nom que ce système confond avec le vrai :
  détecté et verrouillé de même : le relevé compare l'identité, la date de
  changement et l'empreinte du contenu de chaque fichier protégé ou
  sensible (l'empreinte est la seule trace sous Windows).
- `git` : le classement sensible porte sur le chemin de chaque version
  (D6.10). Un contenu sensible commité un jour sous un nom ordinaire reste
  lisible dans l'historique sous ce nom.
- **Empreintes git** (F4, D6b.9) : les identifiants de commit et d'arbre
  (`git log`, `git rev-parse`) dépendent du contenu de tous les fichiers
  suivis, sensibles compris. C'est inhérent à git : un secret court et
  devinable, commité, pourrait être retrouvé hors ligne en recalculant ces
  empreintes. Les identifiants de blob des fichiers sensibles sont masqués
  (`ls-tree`), pas ceux des arbres et des commits qui les contiennent. Ne
  commitez pas de secret.
- `git blame` : le calcul lui-même n'est pas interruptible ; le budget de
  temps est vérifié avant et après (D6.14).
- `la-console install` a le réseau : elle ne voit qu'une copie des
  fichiers déclarés (`inputs`, protégés et approuvés ; `extra_inputs`, tels
  quels), avec un `HOME` et des volumes vidés (D6b.4). Un fichier de réglage
  d'outil mis dans `extra_inputs` serait lu avec le réseau : c'est à
  l'humain de ne pas l'y mettre.
- Une commande `trusted` lit tout le dépôt monté, `.git` compris : un
  fichier sensible déjà suivi par git y reste lisible dans l'historique
  (D5.4, voir README.md).
- Les autres risques acceptés sont listés dans le dernier état des lieux
  ([phases/etat-des-lieux/](phases/etat-des-lieux/)).
