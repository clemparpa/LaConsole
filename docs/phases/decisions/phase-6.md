# Décisions — phase 6 (Git en lecture)

Référence : [état des lieux 06](../etat-des-lieux/06-avant-phase-6.md),
[spec des phases](../README.md#phase-6--git-en-lecture).

Statut : décisions de cadrage tranchées le 2026-12-05 (D6.1 à D6.5) ;
décisions détaillées D6.6 à D6.19 tranchées le même jour ; D6.20 à D6.23,
issues des vérifications dans `gix` au début de l'implémentation (D6.15),
tranchées le même jour. D6.24 à D6.26, issues de la démo de sortie (D6.18,
état des lieux 07), tranchées le même jour. Toutes les décisions de la
phase sont tranchées et implémentées ; phase close par l'humain le
2026-12-05 (voir [Clôture](#clôture)).

L'état des lieux 06 a été rédigé pour une phase 6 « Outils du harness » ;
le code qu'il décrit est celui qui ouvre cette phase. Ses questions sur
Read et Edit passent à la phase 7. Complément sur git : aujourd'hui, lire
git passe par quatre commandes `trusted` (`git-status`, `git-log` limité à
50 commits en une ligne, `git-diff`, `git-show`), qui demandent un moteur,
une approbation de `trusted.toml` à chaque ajout, et n'offrent ni options
libres ni filtrage des fichiers sensibles dans l'historique.

| # | Sujet | Statut |
|---|---|---|
| D6.1 | Moteur des commandes git | ✅ tranchée |
| D6.2 | Ordre des phases suivantes | ✅ tranchée |
| D6.3 | Code arbitraire de l'agent (sondes) : base | ✅ tranchée (à détailler en phase 8) |
| D6.4 | WebAssembly | ✅ tranchée (gardée en tête) |
| D6.5 | Commandes intégrées dans le conteneur | ✅ tranchée |
| D6.6 | Forme de la commande | ✅ tranchée |
| D6.7 | Sous-commandes | ✅ tranchée |
| D6.8 | Options et révisions | ✅ tranchée |
| D6.9 | Format de sortie | ✅ tranchée |
| D6.10 | Fichiers sensibles dans l'historique | ✅ tranchée |
| D6.11 | Masquage | ✅ tranchée |
| D6.12 | Ouverture du dépôt | ✅ tranchée (worktrees liés : D6.19) |
| D6.13 | Aucune écriture dans `.git` | ✅ tranchée |
| D6.14 | Bornes | ✅ tranchée |
| D6.15 | Dépendance `gix` | ✅ tranchée |
| D6.16 | `trusted git-*` du dépôt LaConsole | ✅ tranchée |
| D6.17 | Hors périmètre | ✅ tranchée |
| D6.18 | Critères de sortie | ✅ tranchée |
| D6.19 | Worktrees liés | ✅ tranchée |
| D6.20 | Version de Rust et de `gix` | ✅ tranchée |
| D6.21 | `blame -w` | ✅ tranchée |
| D6.22 | Dépôts d'objets annexes (alternates) | ✅ tranchée |
| D6.23 | `status` et `diff` de l'arbre de travail | ✅ tranchée |
| D6.24 | Option de `git` hors liste | ✅ tranchée |
| D6.25 | Lecture de `.git` par les autres commandes | ✅ tranchée |
| D6.26 | Accolades sans expansion | ✅ tranchée |

## D6.1 — Moteur des commandes git

- **Contexte** : lire git passe aujourd'hui par `trusted git-status`,
  `git-log`, `git-diff`, `git-show`, à déclarer dans `trusted.toml` et à
  faire approuver, avec un moteur de conteneurs. Le binaire `git` peut
  lancer d'autres programmes selon la configuration du dépôt (moniteur de
  fichiers, diff externe, filtres de conversion), et lit l'historique des
  fichiers sensibles.
- **Options** : A. bibliothèque `gix` (gitoxide) dans la console ; B. `git`
  de l'hôte avec une liste fermée de sous-commandes et une configuration
  neutralisée ; C. `git` dans le conteneur, intégré sans `trusted.toml`.
- **Décision (2026-12-05)** : A. Les commandes git sont intégrées à la
  console et tournent dans son processus, hors du conteneur, comme `cat`
  ou `grep` :
  - aucun processus lancé : rien de la configuration du dépôt ne peut
    exécuter un programme ;
  - chaque fichier d'une sortie passe par la console : fichiers sensibles
    omis (y compris dans l'historique), masquage, borne de sortie ;
  - aucun moteur requis, Windows compris.
- **Motif** : même modèle que les autres commandes intégrées (la console
  fait l'action elle-même et contrôle chaque accès). Risque restant : un
  défaut de lecture de `gix` face à un `.git` piégé, limité par la
  protection de `.git` en écriture (`ALWAYS_PROTECTED`).
- Les `trusted git-*` restent possibles pour qui veut la sortie exacte de
  git dans le conteneur ; ils ne sont plus nécessaires pour lire.

## D6.2 — Ordre des phases suivantes

- **Décision (2026-12-05)** : phase 6 git en lecture, phase 7 outils Read
  et Edit du harness (D5.11), phase 8 sondes (D6.3). L'état des lieux
  final devient `09-final.md`. Plan mis à jour dans
  [README.md](../README.md#les-phases).

## D6.3 — Code arbitraire de l'agent (sondes) : base

- **Contexte** : exécuter du code écrit par l'agent (sondes, inspection en
  profondeur) est utile, mais ce code n'est relu par personne et peut être
  hostile (injection de prompt). L'approbation humaine de `trusted.toml`
  ne s'applique pas : la garantie doit venir de l'isolation seule.
- **Décision (2026-12-05)** : base retenue, à détailler en phase 8 :
  - le moteur de conteneurs existant, un conteneur neuf par appel, détruit
    après ;
  - pas de réseau ; aucune variable d'environnement de l'hôte ; aucun
    montage hors du dépôt ;
  - dépôt monté en lecture seule, fichiers sensibles recouverts, `/tmp`
    éphémère ;
  - délai, limites de CPU, de mémoire et de processus ; sortie masquée et
    bornée ;
  - capacité activée une fois par l'humain dans `la-console.toml` (il
    approuve la capacité, pas chaque code) ;
  - environnement d'exécution renforcé (gVisor ou micro-VM) en option.
- **Risques acceptés à confirmer en phase 8** : un secret dans un fichier
  non classé sensible est lisible (comme avec `cat`) ; une faille du noyau
  ou du moteur de conteneurs.

## D6.4 — WebAssembly

- **Décision (2026-12-05)** : gardé en tête pour la phase 8. Isolation
  forte dans le processus de la console, sans moteur, sur tous les OS ;
  limites : peu de langages, pas d'accès aux dépendances natives du
  projet.

## D6.5 — Commandes intégrées dans le conteneur

- **Contexte** : faire tourner aussi les commandes intégrées dans le
  conteneur ajouterait une seconde barrière en cas de défaut du resolver.
- **Décision (2026-12-05)** : non, on garde le modèle actuel. Le coût est
  trop élevé : moteur obligatoire, latence (10 à 50 fois plus lent),
  lenteur des fichiers partagés sous macOS, deux binaires et un relais ;
  aucun contrôle de la console ne serait supprimé. La garantie reste
  portée par le resolver et ses tests (évasion, proptests, mutants).
- Alternative évoquée, non retenue pour l'instant : enfermer le processus
  de la console par l'OS (Landlock, Seatbelt, AppContainer).

## D6.6 — Forme de la commande

- **Décision (2026-12-05)** : une commande intégrée `git` avec des
  sous-commandes, dans la syntaxe de git (`git log -n 5 -- src/`),
  utilisable dans les pipes et les séquences. Toute sous-commande ou option
  hors liste est refusée avec un message qui dit ce qui est accepté.

## D6.7 — Sous-commandes

- **Décision (2026-12-05)** : `status`, `log`, `diff`, `show`, `blame`,
  `ls-files`, `ls-tree`, `branch` et `tag` (forme liste seulement : tout
  argument qui créerait, renommerait ou supprimerait est refusé),
  `rev-parse`, `merge-base`, `rev-list --count`, `describe`, `shortlog`,
  `grep` (sur une révision, fichiers sensibles omis).
- Exigence : couvrir ce dont un agent a besoin pour lire, sans aucune
  sous-commande, option ni forme d'argument qui écrive. La console n'appelle
  que des fonctions de lecture de `gix`.
- **Refusés explicitement** : `config` (jetons possibles), `remote` (URL
  avec identifiants possibles ; refusé dans tous les cas, sans usage pour
  l'agent), `reflog`, `stash` (repose sur le reflog), et toute sous-commande
  hors liste.

## D6.8 — Options et révisions

- **Décision (2026-12-05)** : liste fermée.
  - `log` : `-n`, `--oneline`, `--stat`, `--name-only`, `--name-status`,
    `-p`, `--follow`, `-S <texte>`, `-G <regex>`, `--author`, `--grep`,
    `--since`, `--until`, `--no-merges`, `--first-parent`, `--reverse`,
    `--all`, plages `a..b` et `a...b`, `-- chemin` ;
  - `diff` : arbre de travail, `--staged` et `--cached`, `rev`,
    `rev1 rev2`, `a...b`, `--stat`, `--name-only`, `--name-status`,
    `-U<n>`, `-w`, `-- chemin` ;
  - `show` : `rev`, `rev:chemin`, `-s`, `--stat`, `--name-only`,
    `--name-status` ;
  - `blame` : `-L a,b`, `-w`, `rev -- fichier` ;
  - `ls-tree` : `-r`, `--name-only`, `rev [chemin]` ;
  - `ls-files` : `-m`, `-o`, `--exclude-standard` ;
  - `branch` : `-a`, `-r`, `-v`, `--show-current`, `--contains`,
    `--merged` ; `tag` : `-l [motif]`, `--contains` ;
  - `rev-parse` : `HEAD`, `--short`, `--abbrev-ref HEAD`,
    `--show-toplevel` (répond `/`, D5.12) ;
  - `shortlog -sn` ;
  - `--format` et `--pretty` avec une liste fermée de champs (hash, auteur,
    date, sujet, corps, références) ;
  - `--no-pager`, `--no-color` acceptés sans effet.
- Révisions : `HEAD`, `HEAD~n`, `HEAD^`, branches, tags, identifiants
  abrégés. Pas de reflog (`@{…}`).
- **Refusées explicitement** : options globales `-C`, `-c`, `--git-dir`,
  `--work-tree` ; `--no-index`, `--output`, `--ext-diff`, `--textconv`.
- `--follow`, `-S`, `-G` et `blame` sont à vérifier dans `gix` au début de
  l'implémentation ; s'ils n'y sont pas proprement, retour vers l'humain
  (D6.15). Vérifié : `blame` (avec `-L` et renommages) est dans `gix` ;
  `--follow`, `-S` et `-G` se construisent sur son diff d'arbres avec
  détection des renommages ; seul `blame -w` manque (D6.21). `-S`, `-G`, `--follow` sont soumis au budget de temps (D6.14).

## D6.9 — Format de sortie

- **Décision (2026-12-05)** : texte au format de git, dans l'enveloppe JSON
  habituelle du protocole.

## D6.10 — Fichiers sensibles dans l'historique

- **Décision (2026-12-05)** : le classement s'applique au chemin de chaque
  version (un `.env` ancien reste sensible). Le nom est affiché, le contenu
  jamais (ligne « fichier sensible : contenu omis »), comme `ls` (D1.4).
  `git show rev:<sensible>` est refusé.

## D6.11 — Masquage

- **Décision (2026-12-05)** : masquage des secrets appliqué au contenu des
  diffs, de `show`, de `blame`, et aux messages de commit.

## D6.12 — Ouverture du dépôt

- **Décision (2026-12-05)** : `.git` à la racine. Refus si `.git` est un
  fichier qui pointe hors de la racine, sauf worktree lié vérifié (D6.19) ;
  les
  sous-modules ne sont pas parcourus ; configuration globale et système et
  variables `GIT_*` de l'hôte ignorées.
- Les worktrees liés sont pris en charge (D6.19) ; les sous-modules
  ouverts comme racine restent hors phase.

## D6.13 — Aucune écriture dans `.git`

- **Décision (2026-12-05)** : aucune écriture, ni rafraîchissement de
  l'index ni verrou, quitte à un `status` un peu plus lent. Cohérent avec
  `.git` dans `ALWAYS_PROTECTED`.

## D6.14 — Bornes

- **Décision (2026-12-05)** : `log` limité par défaut (200 commits) avec une
  limite haute pour `-n` ; borne de sortie existante ; budget de temps pour
  les gros dépôts. Valeurs fixées à l'implémentation.

## D6.15 — Dépendance `gix`

- **Décision (2026-12-05)** : fonctionnalités minimales, sans réseau ni
  transport ; doit passer `cargo deny` et l'audit. Si `gix` ne permet pas
  proprement un point, retour vers l'humain avant tout contournement.

## D6.16 — `trusted git-*` du dépôt LaConsole

- **Décision (2026-12-05)** : retirés de notre `trusted.toml` une fois la
  commande intégrée prête (nouvelle approbation par l'humain).

## D6.17 — Hors périmètre

- **Décision (2026-12-05)** : aucune écriture git (`add`, `commit`,
  `checkout`, `stash`…), aucun accès réseau (`fetch`, `pull`…).

## D6.18 — Critères de sortie

- **Décision (2026-12-05)** :
  - tests sur dépôts de test : fichier sensible dans l'historique, `.git`
    qui pointe dehors, configuration piégée qui ne lance rien, renommage
    d'un fichier sensible ;
  - CI verte sur Linux, macOS et Windows ;
  - démo : une session agent rédige l'état des lieux 07 avec `git` intégré,
    sans `trusted`.

## D6.19 — Worktrees liés

- **Contexte** : dans un worktree lié, `.git` est un fichier qui désigne
  `<commun>/worktrees/<nom>` dans le dépôt principal, hors de la racine ;
  objets, branches et tags sont dans le dossier commun. Usage important
  (agents qui travaillent en parallèle).
- **Options** : A. prise en charge automatique, avec vérification ;
  B. dossier commun déclaré par l'humain dans `la-console.toml`.
- **Décision (2026-12-05)** : A. Avant toute lecture, la console vérifie le
  lien dans les deux sens, sinon refus :
  - le fichier `.git` de la racine désigne un dossier D ;
  - D est directement sous `<commun>/worktrees/` ;
  - `D/gitdir` désigne en retour le `.git` de la racine.
- Le dossier commun est lu seulement par `gix` (jamais par `cat`, `ls`…),
  jamais écrit ; seul l'index du worktree courant est lu (ni fichiers de
  travail ni index des autres worktrees) ; les `include` de configuration
  qui sortent du dossier commun ne sont pas suivis ; D6.10 et D6.11
  s'appliquent. `git status` indique qu'il s'agit d'un worktree lié.
- **Motif** : pas de nouvelle classe de risque (aucune écriture, aucun
  programme lancé, même historique filtré). Seul changement : les lectures
  de git s'étendent au dossier commun du même dépôt. La vérification
  aller-retour écarte un `.git` qui désignerait un dossier quelconque, en
  plus de la protection de `.git` en écriture.
- Critère de sortie ajouté (D6.18) : tests d'un worktree lié valide, et
  d'un `.git` dont le lien retour ne correspond pas (refusé).

## D6.20 — Version de Rust et de `gix`

- **Contexte** : `gix` 0.91, dernière version, demande Rust 1.95 ; la
  machine de développement avait 1.93, la CI suit `stable`.
- **Options** : A. mettre à jour Rust stable et prendre `gix` 0.91 ;
  B. rester en 1.93 avec `gix` 0.90 figé.
- **Décision (2026-12-05)** : A. Rust stable mis à jour (1.100), `gix` 0.91.
- Fonctionnalités retenues : `sha1`, `revision`, `blob-diff`, `blame`.
  `gix-transport` et `gix-protocol` restent tirés par `gix`, mais sans leurs
  fonctionnalités client : aucun code réseau n'est compilé. `gix-command`
  (lancement d'un programme) est tiré par `blob-diff` ; seuls les drivers
  de diff et de filtre configurés y mènent, et la console n'en passe
  jamais, avec une configuration isolée (D6.12).

## D6.21 — `blame -w`

- **Contexte** : `gix-blame` n'a pas d'option pour ignorer les espaces.
- **Options** : A. refuser `blame -w` ; B. écrire notre propre blame.
- **Décision (2026-12-05)** : A. `blame -w` est refusé avec un message
  clair ; `diff -w` reste prévu (écrit par la console au-dessus du moteur
  de diff).

## D6.22 — Dépôts d'objets annexes (alternates)

- **Contexte** : un dépôt peut déclarer d'autres dépôts d'objets
  (`objects/info/alternates`, créé par `git clone --reference` ou
  `--shared`) ; `gix` les lit toujours, sans option pour les couper. Seul
  l'humain peut créer ce fichier (`.git` est protégé en écriture).
- **Options** : A. refus s'ils pointent hors de la racine ; B. accepter ;
  C. refus dès qu'il y en a un.
- **Décision (2026-12-05)** : A. Un alternate hors de la racine (et, pour un
  worktree lié, hors du dossier commun) fait refuser `git` avec un message
  qui l'explique. Même logique que D6.12.

## D6.23 — `status` et `diff` de l'arbre de travail

- **Contexte** : le module `status` de `gix` lit l'arbre de travail
  lui-même et peut lancer les filtres configurés dans le dépôt (par exemple
  git-lfs).
- **Options** : A. comparaison écrite par la console, sans filtre ;
  B. `status` de `gix`, filtres retirés.
- **Décision (2026-12-05)** : A. La console compare l'index à l'arbre de
  travail : métadonnées d'abord, puis contenu lu par l'accès confiné de la
  console (règles des fichiers sensibles et bornes de lecture), sans aucun
  filtre. Limite documentée : un fichier sous filtre (lfs) touché sans être
  modifié peut apparaître modifié, et son diff montre le pointeur.

## D6.24 — Option de `git` hors liste

- **Contexte** (démo D6.18) : une option hors liste (`--output`,
  `--ext-diff`, `--no-index`…) sort en `fail` « unsupported option », sans
  dire ce qui est accepté, alors que D6.6 le demande.
- **Options** : A. `denied` pour les options refusées explicitement (D6.8),
  `fail` pour les autres ; B. `denied` pour toute option hors liste ;
  C. `fail` partout, avec la syntaxe acceptée.
- **Décision (2026-12-05)** : B. Toute option hors liste est `denied`, avec
  la syntaxe acceptée de la sous-commande. Une valeur invalide d'une option
  acceptée (`-n abc`, motif invalide) reste `fail`.

## D6.25 — Lecture de `.git` par les autres commandes

- **Contexte** (démo D6.18) : `git config`, `git remote` et `git reflog`
  sont refusés (D6.7) parce que la configuration et les journaux de
  références peuvent contenir des identifiants, mais ces fichiers restaient
  lisibles sous `.git` par `cat`, `grep`, `head`…
- **Options** : A. `.git` illisible pour toutes les commandes de lecture,
  seule la commande `git` intégrée le lit ; B. seulement la configuration
  et les journaux classés sensibles ; C. accepter et documenter.
- **Décision (2026-12-05)** : A. `.git` (dossier ou fichier, à toute
  profondeur, casse ignorée) est toujours sensible, quelle que soit la
  liste de `la-console.toml` : contenu jamais lu par les commandes de
  lecture, nom affiché comme tout fichier sensible (D1.4). La commande
  `git` intégrée lit le dépôt avec ses propres règles (D6.12). `trusted`
  monte toujours `.git` en lecture seule (D5.4, limite documentée).

## D6.26 — Accolades sans expansion

- **Contexte** (démo D6.18) : `git show HEAD@{1}` sans quotes est refusé
  par l'analyseur (« unexpected operator '{' »), alors que bash passe le
  mot tel quel.
- **Options** : A. accepter `{` et `}` littéraux comme bash quand il n'y a
  pas d'expansion d'accolades (ni virgule ni `..`) ; B. garder le refus
  avec un meilleur message ; C. ne rien changer.
- **Décision (2026-12-05)** : A. Une forme qui serait une expansion
  d'accolades dans bash reste refusée.

## Clôture

### Implémentation

Commits sur `refondation`, de `09229e6` à `ff3c62a`, chacun vérifié avant
le commit (fmt, clippy `-D warnings`, tests du workspace). Commande `git`
intégrée dans `crates/la-console/src/commands/git/`, avec `gix` 0.91
(D6.15, D6.20) ; toutes les sous-commandes de D6.7, sorties comparées
octet par octet au vrai git dans les tests. `trusted git-*` retirés de
`trusted.toml` (D6.16, `819f5a4`), nouvelle approbation et installation
faites par l'humain.

### Démo de sortie (D6.18, 2026-12-05, macOS)

Tâche réelle sur ce dépôt : rédiger l'état des lieux 07
([07-avant-phase-7.md](../etat-des-lieux/07-avant-phase-7.md)), par un agent
qui n'a eu accès au dépôt **que par la console**, avec `git` intégré et
sans `trusted` (bloqué par l'outil de la démo, aucune tentative).

- 131 requêtes, 33 refus ou échecs relus avec l'humain : 24 justifiés,
  messages clairs.
- Corrigés après décision (D6.24 à D6.26), chacun avec un test : options
  hors liste `denied` avec la syntaxe acceptée, messages de `git -c` et de
  `:/texte` (`d334bbf`) ; `.git` illisible pour les commandes de lecture
  (`db144b4`) ; accolades littérales comme bash (`e6b0289`) ; `--stat` vide
  (`1b8eda6`) ; message de motif `grep` (`42b1e49`) ; docs périmées
  (`b5e0782`).

### Critères de sortie

| Critère | État |
|---|---|
| Tests sur dépôts de test : fichier sensible dans l'historique, `.git` qui pointe dehors, configuration piégée, renommage d'un fichier sensible, worktrees liés (D6.19) | Fait : tests de `commands/git/tests.rs` (liste dans l'état des lieux 07) |
| CI verte sur Linux, macOS et Windows | Fait : verte sur `ff3c62a` (fmt, clippy, deny + audit, tests Ubuntu, macOS, Windows, conteneur Docker), après correction de tests propres à la version de git de la CI (`ed109a5`), à NTFS (`21bcf2f`) et à la casse sous Linux (`ff3c62a`) |
| Démo : une session agent rédige l'état des lieux 07 avec `git` intégré, sans `trusted` | Fait sur macOS ; chaque refus à tort corrigé et couvert par un test |
| Démo sur Windows (cycle de `../README.md`) | Non faite : tests de la CI sur Windows seulement ; reportée comme celle de la phase 5 (question 12 de l'état des lieux 07). Phase close par l'humain le 2026-12-05 malgré ce report |
