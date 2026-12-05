# Décisions — phase 5 (Confort)

Référence : [état des lieux 05](../etat-des-lieux/05-avant-phase-5.md),
[spec des phases](../README.md#phase-5--confort).

Statut : décisions tranchées le 2026-12-04, implémentées et démo de sortie
faite le 2026-12-04 ; phase close par l'humain le 2026-12-05 (voir
[Clôture](#clôture)).

| # | Sujet | Statut |
|---|---|---|
| D5.1 | Quotes et variables | ✅ tranchée |
| D5.2 | `;` et `\|\|` | ✅ tranchée |
| D5.3 | Options usuelles | ✅ tranchée |
| D5.4 | `git` en lecture seule | ✅ tranchée |
| D5.5 | `find` | ✅ tranchée |
| D5.6 | `http` : client et ports | ✅ tranchée |
| D5.7 | Backend Seatbelt pour macOS | ✅ tranchée |
| D5.8 | `spec/`, `ROADMAP.md`, `AGENTS.md` | ✅ tranchée |
| D5.9 | Licence | ✅ tranchée |
| D5.10 | Projet de la démo de sortie | ✅ tranchée |
| D5.11 | Outils Read et Edit du harness (D4.2) | ✅ tranchée |
| D5.12 | Chemin de l'hôte dans un message d'erreur | ✅ tranchée |
| D5.13 | Sortie de `grep` sur l'entrée standard | ✅ tranchée |
| D5.14 | `ls` sur plusieurs dossiers | ✅ tranchée |
| D5.15 | Tests ignorés depuis la phase 1 | ✅ tranchée |
| D5.16 | Nom du fichier de tests du conteneur | ✅ tranchée |
| D5.17 | Option facultative dans `trusted.toml` (D3.11) | ✅ tranchée (reportée) |
| D5.18 | Phase 6 dans le plan | ✅ tranchée |
| D5.19 | `\|` dans un motif `grep` | ✅ tranchée, révisée |
| D5.20 | Fusion de la PR #48 | ✅ tranchée |
| D5.21 | `#` (commentaire) | ✅ tranchée |
| D5.22 | Fin de ligne | ✅ tranchée |
| D5.23 | Échec dans un pipe | ✅ tranchée |
| D5.24 | `*` et noms cachés | ✅ tranchée |
| D5.25 | Motif de glob invalide | ✅ tranchée |
| D5.26 | Chemins qui commencent par `/` | ✅ tranchée |
| D5.27 | Here-document | ✅ tranchée |

## D5.1 — Quotes et variables

- **Contexte** : deux lexeurs (un maison pour les opérateurs, `shell-words`
  pour les quotes) qui divergent ; `'it'\''s'` refusé ; `\` hors quotes
  sans effet ; glob développé même entre quotes ; tout `$` refusé, même
  entre quotes simples.
- **Options** : POSIX avec `$` refusé ; POSIX avec quelques variables
  fournies par la console ; garder l'existant.
- **Décision (2026-12-04)** : un seul lexeur conforme au shell POSIX :
  - quotes simples littérales (`'$x'` donne `$x`) ;
  - `\` échappe hors quotes, et devant `"`, `\`, `$` entre quotes doubles ;
  - glob entre quotes (ou échappé) littéral ;
  - hors quotes simples, `$` reste refusé : aucune variable.

## D5.2 — `;` et `||`

- **Contexte** : `;` se comporte comme `&&` ; `||` refusé. Ni l'un ni
  l'autre n'ajoute de capacité : tout est faisable en plusieurs requêtes,
  chaque commande reste contrôlée, la ligne entière est vérifiée avant de
  partir.
- **Décision (2026-12-04)** :
  - `;` continue après un échec ordinaire ; stdout et stderr de toutes les
    commandes lancées sont cumulés (dans la limite de sortie), le code est
    celui de la dernière ;
  - `||` ajouté : la commande de droite ne part que si celle de gauche
    échoue ;
  - `&&` cumule aussi les sorties ;
  - un refus de sécurité (`denied`) ou le verrouillage (D4.7) arrête toute
    la ligne, quel que soit l'opérateur.

## D5.3 — Options usuelles

- **Décision (2026-12-04)** : ajouter
  - `head -N`, `tail -N` ;
  - `sort -u`, `-r`, `-n` (et leurs combinaisons) ;
  - `sed -n 'a,bp'` (plage de lignes) ;
  - `cat -n` ;
  - `ls -l` : type, taille, date, sans propriétaire ;
  - `pwd` : affiche `/` (le root), jamais le chemin de l'hôte ;
  - `2>/dev/null` (et `>/dev/null`) : sortie jetée, rien n'est écrit.

## D5.4 — `git` en lecture seule

- **Options** : par `trusted` ; `git` intégré limité (gix, chemins
  sensibles filtrés) ; pas de `git`.
- **Décision (2026-12-04)** : par `trusted`. Pas de `git` intégré à la
  console. Exemples (`git-status`, `git-diff`, `git-log`) dans
  `trusted.toml` de ce dépôt et dans la doc ; la commande tourne dans le
  conteneur, `.git` en lecture seule.

## D5.5 — `find`

- **Décision (2026-12-04)** : sous-ensemble.
  - Prédicats : `-name`, `-iname`, `-path`, `-type f|d`, `-maxdepth`,
    `-mindepth`.
  - `.gitignore` respecté sauf `--all`, comme `ls` et `grep`.
  - Fichiers sensibles omis, avec un compteur.
  - Aucune action : `-exec`, `-delete` et les autres refusés.

## D5.6 — `http` : client et ports

- **Contexte** : `http` joint `localhost` sur l'hôte, pas les conteneurs.
  Le client actuel suit le proxy système (défaut de l'état des lieux 05).
- **Décision (2026-12-04)** :
  - `http` disponible seulement si `la-console.toml` déclare des ports
    (`[http] ports = [...]`) ; sans déclaration, indisponible ;
  - hôtes : `localhost`, `127.0.0.1`, `[::1]` ; redirection vers un autre
    port ou un autre hôte refusée ;
  - proxy toujours ignoré ;
  - `ureq` remplace `reqwest`.

## D5.7 — Backend Seatbelt pour macOS

- **Décision (2026-12-04)** : non. Un seul backend, le conteneur (phase 2).
  Sans moteur, `trusted` reste refusé avec un message clair.

## D5.8 — `spec/`, `ROADMAP.md`, `AGENTS.md`

- **Décision (2026-12-04)** : `docs/` fait foi. `spec/` et `ROADMAP.md`
  supprimés (l'historique git les garde) ; ce qui est encore vrai migre
  dans `docs/` ; `AGENTS.md` réécrit, il renvoie à `docs/`.

## D5.9 — Licence

- **Décision (2026-12-04)** : `MIT OR Apache-2.0`, comme le déclare déjà
  `Cargo.toml` : ajout de `LICENSE-MIT` et `LICENSE-APACHE`.

## D5.10 — Projet de la démo de sortie

- **Décision (2026-12-04)** : ce dépôt. Une tâche réelle sur LaConsole,
  faite par un agent à travers la console seule ; le journal des refus est
  relu avec l'humain.

## D5.11 — Outils Read et Edit du harness (D4.2)

- **Décision (2026-12-04)** : phase 6 dédiée, après la phase 5, avec son
  propre état des lieux et ses décisions.
- **Révision (2026-12-05, D6.2)** : ces outils deviennent la phase 7 ; la
  phase 6 est git en lecture.

## D5.12 — Chemin de l'hôte dans un message d'erreur

- **Contexte** : un nom de fichier avec `[ ]` (`cat 'w[1].txt'`) donne une
  erreur de glob qui contient le chemin absolu du repo sur l'hôte.
- **Décision (2026-12-04)** : corriger ; aucun message ne montre un chemin
  de l'hôte. Avec D5.1, ce nom entre quotes est de plus lu littéralement.

## D5.13 — Sortie de `grep` sur l'entrée standard

- **Contexte** : `cat f | grep x` donne `(stdin):1:x`, `grep -c` donne
  `(stdin):1`.
- **Décision (2026-12-04)** : même sortie que `grep` sous bash : la ligne
  seule, le nombre seul. Le comportement exact (fichier unique, plusieurs
  fichiers, `-n`) est aligné sur GNU grep et couvert par des tests.

## D5.14 — `ls` sur plusieurs dossiers

- **Décision (2026-12-04)** : comme un shell : fichiers d'abord, puis un
  bloc par dossier, précédé d'une ligne vide et de l'en-tête `dossier:`.

## D5.15 — Tests ignorés depuis la phase 1

- **Décision (2026-12-04)** : réactiver ou réécrire ceux qui ont encore un
  sens (`tee`, redirections, `sed -i`, `http` avec D5.6) ; supprimer ceux
  de `sub`.

## D5.16 — Nom du fichier de tests du conteneur

- **Décision (2026-12-04)** : `tests/phase2_trusted.rs` devient
  `tests/conteneur.rs`. Le nom est cité dans `trusted.toml`
  (`test-suite`) : nouvelle approbation par l'humain.

## D5.17 — Option facultative dans `trusted.toml` (D3.11)

- **Décision (2026-12-04)** : reportée ; deux commandes (`test` et
  `test-suite`) restent le contournement.

## D5.18 — Phase 6 dans le plan

- **Décision (2026-12-04)** : la phase 6 (outils Read et Edit du harness,
  D5.11) est ajoutée à `docs/phases/README.md` ; l'état des lieux final
  devient `07-final.md`, après la phase 6.
- **Révision (2026-12-05, D6.2)** : outils du harness en phase 7, sondes
  en phase 8 ; l'état des lieux final devient `09-final.md`.

## D5.19 — `\|` dans un motif `grep`

- **Contexte** : sous bash, `grep 'a\|b'` (« ou » en syntaxe de base, BRE)
  marche ; la console ne connaît que la syntaxe étendue (`grep -E 'a|b'`)
  et ne trouve rien, sans prévenir.
- **Décision (2026-12-04)** : on garde la syntaxe étendue seule. Un motif
  qui contient `\|` reçoit un message clair qui indique la forme
  `grep -E 'a|b'`.
- **Révision (2026-12-04, après la démo D5.10)** : l'agent de la démo a
  tapé `\|` quatre fois, malgré le message. `\|` est désormais le « ou »,
  comme dans GNU grep (avec ou sans `-E`, littéral avec `-F`). La syntaxe
  reste étendue pour le reste : `\(` et `\{` sont des caractères.

## D5.20 — Fusion de la PR #48

- **Décision (2026-12-04)** : la PR #48 sera fusionnée dans `main` quand
  l'humain le dira. D'ici là, tout le travail reste sur `refondation`.

## D5.21 — `#` (commentaire)

- **Contexte** : révélé par D5.1. Sous bash, `#` en début de mot ouvre un
  commentaire ; la console le gardait comme un caractère ordinaire
  (`echo a # note` affichait `a # note`).
- **Décision (2026-12-04)** : comme bash. Un `#` en début de mot, hors
  quotes, ignore la fin de la ligne ; `'#x'`, `\#x` et `a#b` restent
  littéraux.

## D5.22 — Fin de ligne

- **Contexte** : révélé par D5.1. La console traitait une fin de ligne
  comme une espace (`ls`, puis `cat a` à la ligne, devenait `ls cat a`).
- **Décision (2026-12-04)** : comme bash. Une fin de ligne hors quotes
  sépare deux commandes avec la sémantique de `;` (D5.2) ; entre quotes, elle
  reste dans le texte. Lignes vides permises, et fin de ligne permise après
  `&&`, `||`, `|`.

## D5.23 — Échec dans un pipe

- **Contexte** : révélé par D5.3. Un pipe s'arrêtait au premier élément en
  échec (`cat nope | wc -l` ne lançait pas `wc`).
- **Décision (2026-12-04)** : comme bash. Chaque élément tourne ; les stderr
  sont cumulés ; le code est celui du dernier élément (sauf `trusted` en
  tête, D3.3). Un refus arrête toujours la ligne.

## D5.24 — `*` et noms cachés

- **Contexte** : révélé par D5.12. `*` développait aussi les noms qui
  commencent par `.` (`cat */*` lisait `.git/config`).
- **Décision (2026-12-04)** : comme bash. Un nom caché n'est trouvé que par
  un motif dont l'élément commence lui-même par `.` (`.*`, `.git/*`).

## D5.25 — Motif de glob invalide

- **Contexte** : révélé par D5.12. `cat [` était refusé comme motif
  invalide.
- **Décision (2026-12-04)** : comme bash. Un mot qui n'est pas un motif
  valide est un nom littéral.

## D5.26 — Chemins qui commencent par `/`

- **Contexte** : `pwd` affiche `/` (D5.3), mais `cat /src/a.rs` était
  refusé comme chemin absolu de l'hôte hors du dépôt.
- **Options** : `/` toujours la racine du dépôt, comme un chroot ; ou `/x`
  relatif au dépôt seulement si `x` y existe, refus sinon.
- **Décision (2026-12-04)** : comme un chroot. `/etc/passwd` désigne
  `etc/passwd` du dépôt (« introuvable » s'il n'existe pas) ; un chemin
  absolu de l'hôte qui est sous le dépôt reste accepté tel quel. Les globs
  (`/src/*.rs`) et les arguments `path` de `trusted` suivent la même règle.

## D5.27 — Here-document

- **Contexte** : démo D5.10. Sans `<<`, écrire un long fichier Markdown
  oblige à jongler avec les quotes ; le refus disait « redirection is
  missing a target path ».
- **Décision (2026-12-04)** : `<<'EOF'` accepté, corps littéral, vers un
  fichier ou un `|`. Un délimiteur sans quotes n'est accepté que si le
  corps ne contient ni `$`, ni `` ` ``, ni `\` (bash les développerait) ;
  `<<-` et `<<<` reçoivent un message clair.

## Précisions d'application

- **D5.1** : comme en POSIX, `\`` est littéral entre quotes doubles ; une
  affectation (`NOM=valeur`) n'est refusée qu'avant le nom de la commande
  (`grep key=value f` est permis) ; accolades et parenthèses nues restent
  refusées.
- **D5.2** : dans une ligne enchaînée, un `fail` ou une `limit` est un échec
  ordinaire ; un refus arrête la ligne et la réponse garde les sorties déjà
  produites, suivies de `denied: …`.
- **D5.3** : `ls -l` affiche `type taille date nom` ; la date est en UTC
  (`AAAA-MM-JJ HH:MM`, comme `--time-style=long-iso`) pour ne dépendre
  d'aucun fuseau ; la cible d'un lien n'est jamais affichée ; la taille et
  la date d'un fichier sensible sont remplacées par `?`. `sed -n` n'accepte
  que `Np` et `N,Mp` (`$` permis) ; `sed -i -n` est refusé.
  `/dev/null` vaut aussi pour `trusted` et, pour `2>/dev/null` seulement,
  devant un `|` (stdout reste au pipe) ; `< /dev/null` donne une entrée vide.
  Comme pour les autres redirections, leur ordre n'est pas suivi :
  `2>&1 >/dev/null` jette les deux flux, alors que bash garderait stderr.
- **D5.12** : corrigé à la source (erreurs de parcours des globs, de `ls` et
  de `grep -r` réécrites avec le chemin relatif), avec un filet dans la
  réponse : le root de l'hôte devient `/` dans stderr. Pendant l'expansion
  d'un glob, un dossier absent ou illisible ne correspond à rien, comme sous
  bash, au lieu d'arrêter la commande.
- **D5.13** : comme GNU grep, `-H`, `-h` et `-n` sont acceptés, et
  `grep -r motif` sans chemin cherche dans `.` ; un glob sans
  correspondance compte comme un fichier pour décider d'afficher les noms
  (bash le passe tel quel). Le code de sortie ne change pas : un fichier
  absent ne donne pas 2, qui signifie `denied` dans la console.
- **D5.5** : comme `ls` et `grep`, `find` masque aussi les fichiers cachés
  sans `--all` ; `-print` est refusé comme les autres actions (la sortie
  affiche déjà les chemins) ; `-a` est accepté (« et » implicite) ; sorties
  triées par nom pour être stables.
- **D5.24** : deux défauts voisins corrigés en même temps, comme sous bash :
  `**/*` ne renvoie plus le root lui-même, et `./*.txt` trouve `./a.txt`
  (le préfixe `./` faisait échouer l'expansion).
- **D5.6** : `https://` est refusé avec un message clair : l'ancien client
  n'embarquait aucun certificat racine, donc aucune requête `https` ne
  pouvait aboutir ; `ureq` est compilé sans TLS (122 crates au lieu de 212).
  Une URL avec identifiants (`user@`) est refusée. `localhost` et
  `127.0.0.1` sont deux hôtes distincts pour la règle des redirections.
- **D5.12** (suite) : les consignes de `trusted` pour l'humain disent
  `la-console approve --root <dépôt>` ; elles contenaient le chemin de
  l'hôte, que le filet de stderr changeait en `--root /` et que
  `help trusted` montrait dans stdout.
- **D5.16** : un test vérifie que les valeurs de `test-suite` sont
  exactement les fichiers `tests/*.rs`.
- **D5.4** : `git-status`, `git-diff` (`--staged`, `--path`) et `git-log`
  (`--path`, 50 commits) ; variables fixes `GIT_OPTIONAL_LOCKS=0` (pas
  d'écriture de l'index) et `safe.directory=/work`. Limite documentée :
  `.git` garde le contenu de tout fichier suivi, sensibles compris.
- **D5.1** (suite, démo D5.10) : comme bash, un `$` qui n'ouvre aucune
  expansion est littéral (`grep -c "^$" f`, `grep ^$ f`) ; `$nom`, `${`,
  `$(`, les paramètres spéciaux, `$'…'` et `$"…"` restent refusés.
- **Démo D5.10** : un test (`own_process_is_alive`) échouait parfois dans le
  conteneur : un pid hors de la plage `i32` était lu par `kill` comme un
  groupe de processus. Un tel pid est désormais « absent » sans appel.
- **D5.3** (suite, démo D5.10) : `sed -n` accepte plusieurs plages séparées
  par `;` ou une fin de ligne (`'1,5p;20,30p'`), comme GNU sed : chaque
  plage est évaluée sur chaque ligne ; 16 plages au plus.
- **D5.4** (suite, démo D5.10) : `trusted git-show --commit <id>`, avec un
  nouveau type d'argument `commit` (4 à 40 caractères `0-9a-f`) : aucun
  texte libre n'arrive à `git`.

## Clôture

### Implémentation

Commits sur `refondation`, de `a0a7f2f` à `58918d4`, chacun vérifié avant le
commit (fmt, clippy `-D warnings`, tests du workspace ; tests réels du
conteneur sur Docker Desktop pour `trusted`). Décisions D5.1 à D5.27
implémentées, sauf D5.17 (reportée) et D5.20 (fusion quand l'humain le
dira) ; D5.7 et D5.11 sont des décisions de périmètre.

### Démo de sortie (D5.10, 2026-12-04, macOS, Docker Desktop)

Tâche réelle sur ce dépôt : rédiger l'état des lieux 06
([06-avant-phase-6.md](../etat-des-lieux/06-avant-phase-6.md)), par un agent
qui n'a eu accès au dépôt **que par la console** ; chaque requête est
journalisée, les refus sont relus avec l'humain.

- **Première partie** (72 requêtes, sans `trusted` : approbation périmée).
  Refus « à tort » relevés : `\|` dans `grep` (4 fois), here-document
  absent, `wc` sans une ligne par fichier, limite de `grep --all` sans
  piste, et trois écarts du README. Tous corrigés : `aa47e75`, `23b4935`,
  `487318a` (D5.19 révisée), `5a4fc9a`, `0565516` (D5.27).
- **Seconde partie** (43 requêtes, avec `trusted` après approbation et
  `la-console install`) : `git-status`, `git-log`, `git-diff`, `test`
  dans le conteneur ; l'état des lieux réécrit par here-documents. Refus
  « à tort » relevés : `"^$"` refusé, une seule plage par `sed -n`, pas de
  contenu de commit ; un test instable dans le conteneur. Tous corrigés :
  `40980ec`, `93b00c4`, `58918d4` (`git-show`, nouvelle approbation de
  `trusted.toml` requise).
- **Refus légitimes** gardés : `trusted` sans approbation, chemins absents,
  `..`, fichiers sensibles.

### Critères de sortie

| Critère | État |
|---|---|
| Session agent complète sur un vrai projet sans commande refusée à tort | Fait sur macOS : chaque refus à tort de la démo est corrigé et couvert par un test |
| Docs à jour | Fait : `docs/` fait foi (D5.8), README, sécurité, tests, décisions |
| Démo sur Windows | Non faite : tests de la CI sur Windows seulement (reportée avec Rancher Desktop et Windows avec moteur) |
| CI de la PR #48 sur le dernier commit | Fait : verte sur `0123ee1` (Ubuntu, macOS, Windows, conteneur Docker), après correction de tests propres à Windows, à D5.2 et d'une course ETXTBSY (`c615427`, `0123ee1`) |

Phase close par l'humain le 2026-12-05, la démo sur Windows restant
reportée. La phase 6 commence par l'état des lieux 06, rédigé pendant la
démo.
