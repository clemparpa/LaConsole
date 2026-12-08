# la-console — vue d'ensemble

**la-console** est une fausse console, volontairement très limitée et très sûre,
destinée à être pilotée par un agent (IA) sans risque de sortie de son périmètre.
L'agent envoie des commandes en texte — une ligne JSON par commande sur stdin —
et la console répond en JSON, une ligne par réponse sur stdout.

Le projet se reconstruit par phases ([phases/README.md](phases/README.md)).
Ce document décrit l'état de la **phase 6 (Git en lecture)** : une console qui
lit et **modifie** les fichiers du dépôt (redirections, `sed -i`, `tee`,
`mkdir`, `mv`, `rm`) avec la syntaxe de bash (quotes, `&&`, `||`, `;`,
pipes), sans jamais toucher aux zones protégées, qui interroge un serveur
local (`http`), qui lit le dépôt git avec sa propre commande `git` en
lecture seule, et qui lance **les commandes du projet déclarées par
l'humain** (`trusted build`, `trusted test`…) dans un conteneur.

## Principes

- **Périmètre absolu** : tout accès fichier est confiné sous un répertoire `root` donné.
- **Écriture contrôlée** : toute écriture passe par un point d'accès unique,
  atomique, bornée par requête, refusée sur les zones protégées. `http`
  ne joint que `localhost`, sur les ports déclarés. `trusted` lance ses commandes dans un conteneur où le repo est en
  lecture seule, sauf pour les commandes marquées `writes = true`.
- **Fail-closed** : au doute, refuser. Aucun `unsafe`.
- **Aucun secret dans la console** : elle protège les secrets par la liste des
  fichiers sensibles et par un masquage par format, sans jamais en détenir.

## Avec pi

L'extension [pi](https://pi.dev) `la-console` (`pi install npm:la-console`,
source dans [integrations/pi](../integrations/pi/README.md)) ne laisse à
l'agent de pi qu'un outil, `console`, branché sur ce protocole. Elle
télécharge le binaire, vérifié par son empreinte, s'il n'est pas dans le
`PATH` (phase 6 ter).

## Installation dans un dépôt

```sh
la-console init --root <dépôt>
```

écrit `la-console.toml` à la racine du dépôt (refus s'il existe déjà). Ce fichier
est versionné ; **la console ne démarre pas sans lui**. Il contient :

- `[sensitive_files]` : la liste des fichiers que l'agent ne peut jamais lire.
  Motifs au format `.gitignore`, comparés sans tenir compte de la casse ; un
  motif `!` rend un fichier lisible ; un dossier sensible couvre son contenu.
  La liste générée couvre `.env` et `.env.*` (sauf `.env.example`,
  `.env.sample`, `.env.template`), clés et certificats, identifiants npm, pip,
  git, AWS, Azure, GCloud, Kubernetes, Docker, état Terraform, `secrets.*`,
  `credentials.*`. Elle est entièrement modifiable. Seule exception, hors de
  la liste : `.git` (dossier ou fichier, à toute profondeur) est toujours
  sensible, même avec un motif `!` ; seule la commande `git` intégrée lit
  le dépôt (D6.25).
- `[secret_masking.formats.<nom>]` : les formats de jetons masqués dans toutes
  les réponses, messages d'erreur compris (`[secret masqué : <nom>]`). Chaque
  format s'active, se désactive (`enabled = false`), se modifie ou s'ajoute.
  C'est un filet, pas une garantie.
- `[protected_files]` : motifs (même format) que l'agent ne peut jamais
  créer, modifier, déplacer ni supprimer, **en plus** des zones toujours
  protégées : `.git` et `.pi` (à toute profondeur), `la-console.toml`,
  `trusted.toml`, `.la-console/`, les fichiers sensibles et les `lockfiles`
  du manifeste approuvé. Facultatif.
- `[write_limits]` : `max_mib_per_request`, octets que l'agent peut écrire
  en une requête, tous fichiers confondus (16 par défaut, de 1 à 1024).
  Facultatif.
- `[container_limits]` : mémoire (`memory_mib`), processus (`pids`) et CPU
  (`cpus`) de chaque conteneur de `trusted`. Un fichier écrit avant la phase 2
  ne l'a pas : `trusted` le réclame.

## Lancement et protocole

```sh
la-console --root <dépôt> [--timeout-secs N] [--max-output-bytes N]
```

- Entrée : `{"op": "exec", "cmd": "ls src"}`
- Sortie : `{"ok": true, "code": 0, "stdout": "...", "stderr": "", "truncated": false}`
- Refus : `{"ok": false, "code": 2, "kind": "denied", "stdout": "", "stderr": "denied: ...", "truncated": false}`

En cas d'échec, le champ `kind` (absent en cas de succès) classe l'erreur :
`denied` (code 2, refus de sécurité), `limit` (code 3, limite dépassée),
`fail` (code 1, erreur d'usage ou d'entrée-sortie) ou `exit` (`trusted` : la
commande a tourné et a échoué ; `code` est son code de sortie). Une requête non UTF-8 ou
non JSON reçoit un refus ; elle n'arrête jamais la console.

La console est stateless : chaque commande repart du `root`. Elle tourne sur
macOS, Linux et Windows natif.

## Commandes disponibles

`help [commande]` liste les commandes et leurs syntaxes :

- lecture : `cat [-n]`, `ls [-l] [-a|--all]` (plusieurs arguments : les fichiers,
  puis un bloc `dossier:` par dossier), `pwd` (affiche `/`, le root),
  `find [chemin…] [-name|-iname|-path motif] [-type f|d] [-maxdepth N]
  [-mindepth N] [--all]` (prédicats combinés par « et » ; `.gitignore` et
  fichiers cachés respectés sauf `--all` ; fichiers sensibles omis et
  comptés ; aucune action : `-exec`, `-delete`, `-print`… refusés), `head [-N]`, `tail [-N]`, `wc` (comme GNU : une
  ligne par fichier avec son nom, puis `total`), `json`, `grep` (flags
  usuels, `-r`, `--all`/`-a`, `--include`/`--exclude`/`--exclude-dir`,
  `-f`, `--exclude-from` ; sortie comme GNU grep : nom du fichier seulement
  s'il y en a plusieurs ou s'il vient d'un dossier, numéro de ligne avec
  `-n`, `-H`/`-h` pour forcer, `grep -r motif` sans chemin cherche dans
  `.` ; syntaxe étendue (ERE), avec `-E` ou sans ; `\|` est
  aussi un « ou », comme dans GNU grep, sauf avec `-F` ; `\(` et `\{`
  restent littéraux) ;
- filtres de flux : `sort [-rnu]`, `uniq`, `cut`, `tr`, `sed s///` (affiche le
  résultat, ne modifie rien), `sed -n 'N,Mp'` (plage de lignes ;
  plusieurs, comme GNU : `'1,5p;20,30p'`, 16 au plus) ;
- `echo <texte>` ;
- écriture (phase 4) : redirections `>`, `>>`, `2>`, `&>`, `sed -i s///`,
  `… | tee <fichier>`, `mkdir [-p]`, `mv <src> <dst>` ou
  `mv <src…> <dossier>`, `rm [-f]` (fichiers, liens, dossiers vides ; pas de
  `-r`) ;
- opérateurs : `|`, `&&`, `||`, `;` (ou une fin de ligne), redirection
  d'entrée `<`, `2>&1`, globs ; `#` en début de mot ouvre un commentaire ;
- here-document (D5.27) : `cat <<'EOF' > notes.md`, puis les lignes, puis
  `EOF` seul sur sa ligne ; le corps est littéral (ni `$`, ni `` ` ``, ni
  `\` interprétés) et devient l'entrée de la commande (`> f`, `>> f`,
  `| sort`…). Sans quotes (`<<EOF`), un corps qui contient `$`, `` ` `` ou
  `\` est refusé, car bash le développerait ; `<<-` et `<<<` sont refusés ;
- `/dev/null` : `>`, `>>`, `2>`, `&>` vers `/dev/null` jettent le flux sans
  rien écrire, `< /dev/null` donne une entrée vide ; `2>/dev/null` est permis
  devant un `|`. C'est le seul chemin de l'hôte hors du dépôt.

Une ligne enchaînée se comporte comme sous bash (D5.2) : `;` continue après
un échec, `&&` et `||` selon le code de la commande précédente
(`a || b && c` se lit `(a || b) && c`). Les sorties de toutes les commandes
lancées sont cumulées, dans la limite de sortie ; le code est celui de la
dernière. Un `fail` ou une `limit` est un échec ordinaire ; un refus
(`denied`, verrouillage compris) arrête la ligne, les sorties déjà produites
restent dans la réponse. Dans un pipe aussi, chaque commande tourne même
si la précédente échoue (D5.23) ; le code est celui de la dernière.

Quotes et échappements suivent le shell POSIX (D5.1) : entre quotes
simples tout est littéral (`'it'\''s'`, `'$x'`) ; entre quotes doubles, `\`
n'échappe que `"`, `\`, `$` et `` ` `` ; hors quotes, `\` rend littéral le
caractère suivant (`a\ b`). Un glob entre quotes ou échappé est un nom
littéral (`cat 'w[1].txt'`). Il n'existe aucune variable : hors quotes simples
(et non échappés), `` ` `` et un `$` qui ouvrirait une expansion (`$x`,
`${`, `$(`, `$?`…) sont refusés, comme les parenthèses nues, un groupe
`{ …; }` et une expansion d'accolades (`{a,b}`, `{1..3}`) ; ailleurs `{` et
`}` sont littéraux comme sous bash (`HEAD@{1}`, `{}`, D6.26) ; un autre `$` est littéral, comme sous bash (`grep -c "^$" f`). Une affectation (`NOM=valeur`) n'est refusée qu'avant le nom
de la commande.

Comme dans un chroot (D5.26), `/` est la racine du dépôt : `cat /src/a.rs`
lit `src/a.rs`, `ls /` liste le dépôt, `cat /etc/passwd` cherche
`etc/passwd` dans le dépôt. Un chemin absolu de l'hôte qui est sous le dépôt
reste accepté : il est réécrit en chemin vu de l'agent (`/…`) avant
l'exécution, si bien qu'aucune sortie ne le renvoie (D6b.8). Aucun message ne montre le chemin du dépôt sur
l'hôte (D5.12) : les erreurs citent des chemins relatifs, et le root y
apparaît comme `/`, comme pour `pwd` ; `grep -r` nomme les fichiers depuis
le root, quel que soit le dossier donné. Comme sous bash, un glob qui traverse un dossier absent ou illisible
n'y trouve simplement rien, et `*` ou `**` ne trouvent pas les noms cachés
(il faut `.*` ou `.git/*`, D5.24) ; `./*.txt` donne `./a.txt` ; un mot
qui n'est pas un motif valide (`[`) est un nom littéral (D5.25).

`git <sous-commande>` (phase 6) lit le dépôt de la racine, dans le
processus de la console (`gix`) : aucun programme `git` lancé, aucune
écriture dans `.git` (ni index ni verrou), aucun accès réseau. Sortie au
format de git. Disponible :

- `git log` : révisions et plages (`a..b`, `a...b`, `^a`), `--all`,
  `-n N` (`-N`, `--max-count`), `--oneline`, `--pretty=oneline|medium`,
  `--format=<modèle>` et `--pretty=format:<modèle>` (champs `%H %h %T %t
  %P %p %an %ae %ad %ai %aI %as %at %cn %ce %cd %ci %cI %cs %ct %s %b %B
  %d %D %n %%`), `--author`, `--grep`, `--since`/`--after`,
  `--until`/`--before`, `--no-merges`, `--first-parent`, `--reverse`,
  `-- chemin` (fichier ou dossier ; sans `--`, un chemin existant qui
  n'est pas une révision). Sans `-n`, 200 commits au plus (signalé dans
  `stderr`) ; `-n` vaut 10 000 au plus. Avec un chemin, un commit
  identique à l'un de ses parents pour ce chemin est omis, mais les
  branches fusionnées ne sont pas élaguées comme le fait git (des commits
  d'une branche dont la fusion n'a rien gardé pour ce chemin peuvent
  apparaître) ;
- `git log -p`, `--stat`, `--name-only`, `--name-status` : le diff de
  chaque commit avec son premier parent (rien pour une fusion) ;
  `-S <texte>` (le nombre d'occurrences change) et `-G <regex>` (une ligne
  ajoutée ou retirée correspond) ne gardent que les commits concernés et
  n'affichent que les fichiers trouvés ; ils ne fouillent jamais un fichier
  sensible, binaire ou au-delà de la borne de lecture. `--follow -- <fichier>`
  suit le fichier à travers ses renommages ;
- `git diff` : sans révision, index → arbre de travail ; `--staged` ou
  `--cached [rév]`, révision (`HEAD` par défaut) → index ; `git diff rév`,
  révision → arbre de travail ; `rév1 rév2`, `a..b`, `a...b` (depuis la
  base commune) ; avec `--stat`, `--name-only`, `--name-status`, `-U<n>`,
  `-w`, `-- chemin` ;
- `git branch` (`-a`, `-r`, `-v`, `-vv`, `--show-current`,
  `--contains [rév]`, `--merged [rév]`, `-l motif…`) et `git tag`
  (`-l motif…`, `--contains [rév]`) : en liste seulement ; créer,
  supprimer, renommer ou déplacer une référence est refusé ;
- `git ls-files [-c] [-m] [-o [--exclude-standard]] [chemin…]` ;
- `git ls-tree [-r] [--name-only] <rév> [chemin…]` : l'identifiant du blob
  d'un fichier sensible est remplacé par `(sensitive)` ;
- `git status` : format long, `-s`/`--short`, `--porcelain`, `-b`,
  `-uno`/`-uall` (`--untracked-files=`), `-- chemin` ; branche amont
  (avance, retard) d'après la configuration du dépôt, fusion en cours,
  conflits ; un worktree lié est signalé par une ligne `Linked worktree`
  (D6.19). Les autres opérations en cours (rebase, cherry-pick, bisect)
  ne sont pas signalées ;
- `git show [rév…]` : commit et son diff (pas de diff combiné pour une
  fusion), tag annoté, arbre ; `-s`, `--stat`, `--name-only`,
  `--name-status`, `--oneline`, `--format` ; `git show rév:chemin` :
  contenu d'un fichier (borne de lecture, binaire refusé) ou liste d'un
  dossier. Un blob désigné par son identifiant n'est pas affiché ;
- `git rev-parse <rév>…`, `--short[=N]`, `--abbrev-ref HEAD`,
  `--show-toplevel` (répond `/`) ;
- `git rev-list --count` : révisions et plages comme `log`, `--all`,
  `--no-merges`, `--first-parent`, `-- chemin` ; la liste des commits
  passe par `git log` ;
- `git merge-base <rév1> <rév2>` ;
- `git describe [rév…]` : `--tags`, `--always`, `--long`, `--abbrev=0`,
  `--first-parent`, `--exact-match` (pas de `--dirty`) ;
- `git shortlog -s [-n] [-e]` : commits par auteur, révisions et plages
  comme `log` (`HEAD` par défaut), `--all`, `--no-merges`, `-- chemin` ;
  le fichier `.mailmap` n'est pas appliqué ;
- `git blame [-L a,b]… [rév] [--] fichier` : plages `a,b`, `a,+n`,
  `a,-n`, `a`, `,b` (pas de `/regex/` ni `:fonction`) ; renommages suivis.
  Sans révision, le fichier de l'arbre de travail est comparé à `HEAD`
  (lignes nouvelles « Not Committed Yet »). Diff de la console, sans
  driver ni filtre du dépôt ; `-w` refusé (D6.21), fichier sensible ou
  binaire refusé, borne de lecture appliquée. `.mailmap` non appliqué.
- `git grep [options] [-e] motif <rév>… [[--] chemin…]` : `-n`, `-i`,
  `-w`, `-v`, `-l`, `-c`, `-F`, `-E`, `-G` (expression basique par
  défaut, comme git). Une révision est obligatoire : l'arbre de travail se
  cherche avec le `grep` de la console. Fichiers sensibles et fichiers
  au-delà de la borne de lecture omis, comptés sur stderr ; code 1 sans
  correspondance.

Arbre de travail (D6.23) : la console compare elle-même l'index à
l'arbre de travail, métadonnées d'abord, puis contenu lu par son accès
confiné (règles des fichiers sensibles, borne de lecture), sans aucun
filtre ; l'index n'est ni rafraîchi ni réécrit. Le contenu d'un fichier
sensible n'est jamais lu : modifié d'après ses métadonnées, il apparaît
modifié, contenu omis. Limites : un fichier sous filtre (git-lfs, fins de
ligne converties) touché sans être modifié peut apparaître modifié, et son
diff montre le contenu non filtré ; un fichier illisible ou au-delà de la
borne de lecture apparaît modifié, contenu omis.

Diffs (D6.10) : renommages détectés comme dans git ; un fichier sensible,
dans l'historique comme ailleurs, garde son nom mais jamais son contenu —
ni lignes, ni comptes dans `--stat`, ni identifiant de blob — y compris
quand il est renommé (l'un des deux noms suffit) ; `git show
rév:<sensible>` est refusé. Les blobs sont comparés tels que stockés :
aucun driver de diff, `textconv`, `diff.external` ou filtre n'est jamais
lancé, même configuré. Un fichier au-delà de la borne de lecture n'est pas
montré.

Toujours refusés (`denied`) : `config`, `remote`, `reflog`, `stash`, toute
sous-commande qui écrit, les options globales `-C`, `-c`, `--git-dir`,
`--work-tree`, et toute option hors liste (`--output`, `--ext-diff`,
`--no-index`, `blame -w`…) ; le message rappelle la syntaxe acceptée de la
sous-commande (D6.24). Révisions : `HEAD`, `HEAD~n`,
`HEAD^`, branches, tags, identifiants abrégés ; pas de reflog (`@{…}`), ni
`:/texte` ni `rév:chemin` hors de `show`. Ouverture du dépôt (D6.12,
D6.19, D6.22) : `.git` à la racine, ou fichier `.git` qui désigne un
dossier sous la racine, ou worktree lié vérifié dans les deux sens (le
dossier désigné est sous `<commun>/worktrees/` et son lien retour désigne
bien ce `.git`) ; un `.git` lien symbolique, un `.git` qui pointe ailleurs,
un dossier commun ou des dépôts d'objets annexes (alternates) hors de la
racine sont refusés. Configuration globale et système, variables `GIT_*`
de l'hôte et `include` de configuration sont ignorés.

`trusted <nom> [--arg valeur…]` lance une commande du projet (section
suivante) ; `help trusted` les liste.

`http <MÉTHODE> http://localhost:<port>/… [--data <corps>] [--header k:v]`
(D5.6) joint un serveur de l'hôte (serveur de développement, par exemple),
seulement sur un port déclaré dans `la-console.toml` :

```toml
[http]
ports = [3000, 8080]
```

Sans port déclaré, `http` est indisponible. Hôtes : `localhost`,
`127.0.0.1`, `[::1]` ; `http://` seulement (la console n'embarque aucun
certificat) ; le proxy du système est toujours ignoré ; une redirection
n'est suivie que vers le même hôte et le même port ; les en-têtes de
transport (`Host`, `Content-Length`, `Transfer-Encoding`, `Connection`…)
sont ceux de la console, `--header` les refuse (D6b.8). Les tests de `trusted`
tournent dans un conteneur et ne voient pas ces ports. `sub` a été supprimé
(D4.5) : `sed -i` le remplace.

## `trusted` : les commandes du projet, dans un conteneur

Décisions : [phase 2](phases/decisions/phase-2.md),
[phase 3](phases/decisions/phase-3.md).

**Prérequis** : Docker Desktop, ou Rancher Desktop en mode « dockerd (moby) »,
démarré par l'humain (la console ne démarre jamais le moteur). Sans moteur,
`trusted` répond `denied` avec un message qui dit quoi faire ; le reste de la
console marche.

**Manifeste** `trusted.toml`, à la racine du dépôt, écrit par l'humain :

```toml
version = 2

[commands.test]                  # nom libre : [a-z][a-z0-9-]*
description = "Tests du projet"
program = "cargo"                # cherché dans le PATH de l'image, sans shell
args = ["test", "--workspace", "{release}", "{filter}"]
timeout_secs = 900
env = { RUST_BACKTRACE = "1" }   # valeurs fixes, jamais de secret
arguments.release = { type = "flag", description = "Profil release", args = ["--release"] }
arguments.filter = { type = "choice", description = "Groupe de tests", values = ["unit", "e2e"] }

[commands.lint]
description = "Clippy"
program = "cargo"
args = ["clippy", "--workspace"]
timeout_secs = 600

[container]                      # commun à toutes les commandes
image = "rust:1.93"
install = { program = "cargo", args = ["fetch", "--locked"] }   # la-console install
volumes = ["target"]             # dossiers inscriptibles
lockfiles = ["Cargo.lock"]       # changés : `trusted` refusé jusqu'à install
inputs = ["/Cargo.toml", "/crates/*/Cargo.toml"]    # lus par install : protégés, approuvés
extra_inputs = ["/crates/*/src/lib.rs", "/crates/*/src/main.rs"]  # présents pour install, non protégés
# build_context = "docker"       # facultatif : seul dossier vu par docker build

[commands.fmt-fix]
description = "Formate le code"
program = "cargo"
args = ["fmt", "--all"]
timeout_secs = 300
writes = true                    # repo inscriptible pour cette commande (D4.7)
```

Champs inconnus refusés. **Arguments** (D3.2, D3.11), déclarés par l'humain,
chacun avec une `description` et `required = true` s'il est obligatoire :

- `path` : chemin relatif au repo, qui existe, hors des fichiers sensibles et
  des volumes, ne commençant pas par `-` ; passé résolu (`./src//a.rs` →
  `src/a.rs`) ;
- `choice` : une valeur de `values` ;
- `int` : entier entre `min` et `max` ;
- `flag` : présent ou absent ; présent, il ajoute `args` ;
- `commit` : identifiant de commit git, 4 à 40 caractères `0-9a-f` (ni nom
  de branche, ni option, ni `HEAD~1`).

Un argument prend la place d'un élément entier `"{nom}"` de `args`, retiré
s'il est absent ; `"--x={nom}"` est refusé. Pas de texte libre.

**Commandes de l'humain** (absentes du protocole : l'agent ne peut pas les
lancer) :

- `la-console approve --root <dépôt> [--yes]` : crée `.la-console/Dockerfile`
  s'il manque, affiche le manifeste et le Dockerfile, demande confirmation,
  construit l'image (avec le réseau), enregistre l'empreinte des deux
  fichiers dans le dossier de configuration de l'utilisateur
  (`~/.config/la-console`, `~/Library/Application Support/la-console`,
  `%APPDATA%\la-console`, ou `$LA_CONSOLE_CONFIG_DIR`) puis supprime les
  anciennes images du dépôt. Le Dockerfile reçoit ce que l'humain veut
  (outils, `ENV`), mais doit garder la ligne qui copie `timeout` (voir plus
  bas) ; `approve` refuse sans elle. Toute modification de l'un des deux
  fichiers exige une nouvelle approbation.

  **Contexte de construction** (D6b.6) : par défaut, aucun. Le Dockerfile
  est passé seul au moteur, rien du dépôt n'entre dans l'image (un `COPY`
  depuis le dépôt échoue ; `COPY --from=<image>` marche). Un Dockerfile qui
  a besoin de fichiers les trouve dans un sous-dossier déclaré par
  `build_context = "docker"` dans `[container]` : ce dossier, son
  `.dockerignore` compris, est protégé en écriture, et son contenu entre
  dans l'empreinte approuvée. Un lien, un fichier spécial ou un fichier
  sensible y est refusé.
- `la-console install --root <dépôt>` : lance `install` dans le conteneur,
  **avec** le réseau, pour remplir les volumes (dépendances) ; si elle
  réussit, enregistre l'empreinte des `lockfiles`. Le conteneur
  d'installation **ne voit pas le dépôt** (D6b.4) : son dossier de travail
  est une copie, faite hors du dépôt, des seuls fichiers déclarés :
  - `inputs` (motifs `.gitignore`) et `lockfiles`, d'office : ce que l'outil
    lit (manifestes, réglages de l'outil). Ils sont protégés en écriture ;
    `approve` les liste et enregistre leur empreinte ; un changement exige
    une nouvelle approbation avant `install` ;
  - `extra_inputs` : fichiers dont l'outil exige seulement la présence
    (`cargo fetch` veut `src/lib.rs` ou `src/main.rs`), copiés tels quels,
    ni protégés ni approuvés. **N'y mettez aucun fichier de réglage** : son
    contenu, écrit par l'agent, serait lu par un outil qui a le réseau.

  Un fichier sensible désigné est refusé. Le `HOME` et les volumes du
  dépôt sont vidés avant chaque installation (une commande `trusted` a pu
  les écrire) : tout est retéléchargé, et `target` reconstruit. `install`
  est refusé tant que le dépôt est verrouillé.
- `la-console clean --root <dépôt> [--images]` : supprime les volumes du
  dépôt, et ses images avec `--images`.
- `la-console unlock --root <dépôt>` : affiche la raison du verrou posé
  après une commande `writes = true` (voir plus bas), puis le lève après
  confirmation.

**Côté agent** (D3.3) :

```
trusted test --release --filter unit
trusted test 2>&1 | grep -i warning
trusted lint && trusted test
```

- `trusted` seule, en tête de pipe, ou dans une suite `&&` / `||` / `;` ; chaque
  commande a son propre délai ;
- en tête de pipe, sa sortie entre dans le pipe jusqu'à 16 Mio (début et fin
  gardés) ; si elle échoue, le pipe continue, et la réponse prend son code et
  `kind: "exit"` ; son stderr reste dans la réponse, sauf avec `2>&1`
  (stderr ajouté après stdout) ou `2>/dev/null` ;
- `>/dev/null`, `&>/dev/null` acceptés (flux jetés) ;
- refusés : redirection vers un fichier, `<`, `trusted` après un `|`, motifs
  (`*`) dans les arguments ;
- `trusted` refusé tant qu'aucune installation n'est enregistrée ou si un
  lockfile a changé : « pnpm-lock.yaml modifié depuis la dernière
  installation : demandez à l'humain de lancer `la-console install` » ;
- la console a lu le manifeste et le Dockerfile une seule fois, au
  démarrage, et refuse si ces octets ne sont pas approuvés ; elle traite une
  requête à la fois, y compris pendant une longue commande.

**Le conteneur** (un par commande, supprimé à la fin ou au délai) :

- le dépôt est monté en lecture seule sur `/work` ; seuls les `volumes`
  déclarés, le `HOME` du conteneur (`/home/la-console`, volume) et `/tmp`
  sont inscriptibles ; un volume cache le dossier du dépôt du même nom, et ce
  qui y est écrit ne revient pas dans le dépôt ;
- avec `writes = true` (D4.7), le dépôt est monté en écriture, et les zones
  protégées existantes sont remontées en lecture seule, avec leur contenu.
  La commande est refusée si un fichier partage son contenu (lien dur) avec
  une zone protégée ou sensible. Le montage ne peut empêcher ni la
  **création** d'une zone absente (un nouveau `.env.local`), ni son
  **déplacement** par le renommage d'un dossier parent. La console relève
  les zones avant et après la commande, et répond par un refus qui les nomme
  si l'une a été créée, déplacée ou remplacée. Elle ne peut pas l'annuler :
  elle se **verrouille** et refuse toute requête (lecture comprise) jusqu'à
  ce que l'humain vérifie le dépôt et lance `la-console unlock`. Le verrou
  est enregistré dans le dossier de configuration, hors du dépôt : il
  survit au redémarrage de la console et vaut pour toute console lancée sur
  ce dépôt ; `install` est refusé tant qu'il est posé (D6b.3). Il est posé
  **avant** la commande et levé seulement après une vérification propre :
  une console arrêtée pendant la commande, ou une vérification qui échoue,
  laisse le dépôt verrouillé. Les volumes ne sont pas vérifiés : leur
  contenu n'est pas dans le dépôt de l'hôte. Les écritures de la commande ne comptent pas dans
  le quota de la requête. Sous Windows, ce chemin n'est pas encore vérifié
  avec un moteur ;
- les fichiers et dossiers sensibles sont recouverts par un fichier ou un
  dossier vide. **Ce recouvrement n'arrête pas du code hostile** (D6b.1) :
  sur un système de fichiers insensible à la casse ou à la normalisation
  (macOS, Windows), le code exécuté dans le conteneur peut lire un fichier
  sensible en écrivant son nom sous une autre forme ; la sortie de la
  commande revient à l'agent. La console garantit que **l'agent** ne lit
  pas un secret par ses commandes ; elle ne le garantit pas pour **le code
  lancé par `trusted`**. Ne laissez pas de secret dans un dépôt où
  `trusted` est utilisé ; `approve` liste ceux qu'il trouve ;
- pas de réseau (le loopback interne marche : un test peut démarrer son
  serveur sur `localhost` ; l'hôte n'est pas joignable), aucune capacité,
  `no-new-privileges`, image en lecture seule, utilisateur non root, socket
  du moteur jamais monté, limites de `[container_limits]`, aucune variable de
  l'hôte ;
- la commande est lancée par `timeout` (busybox statique copié dans l'image
  par la ligne `COPY --from=busybox:1.37-musl /bin/busybox
  /usr/local/lib/la-console/timeout`) : si la console est tuée net, le
  conteneur s'arrête seul 30 s après le délai ;
- réponse : stdout et stderr séparés ; au-delà de `--max-output-bytes`, le
  début (20 %) et la fin (80 %) de chaque flux sont gardés, avec le nombre
  d'octets coupés ; secrets masqués ; délai dépassé → `limit` ;
- les conteneurs d'une console arrêtée brutalement sont supprimés au
  démarrage suivant.

**`git` en `trusted`** (D5.4) : la console a sa propre commande `git` en
lecture seule (phase 6, voir plus haut), qui suffit en général ; ce dépôt
n'a plus de commande `git` en `trusted` (D6.16). Un projet qui veut malgré
tout lancer le vrai `git` le déclare en `trusted` ; il tourne alors dans le
conteneur, `.git` en lecture seule (l'image doit contenir `git` ; c'est le
cas de `rust:1.93`). Exemple :

```toml
[commands.git-status]
description = "État du dépôt git (fichiers modifiés, branche)"
program = "git"
args = ["status", "--short", "--branch"]
timeout_secs = 60
# pas d'écriture de l'index ; dépôt monté sur /work déclaré sûr
env = { GIT_OPTIONAL_LOCKS = "0", GIT_CONFIG_COUNT = "1", GIT_CONFIG_KEY_0 = "safe.directory", GIT_CONFIG_VALUE_0 = "/work" }

[commands.git-show]
description = "Un commit : message et changements"
program = "git"
args = ["show", "{commit}"]
timeout_secs = 60
env = { GIT_OPTIONAL_LOCKS = "0", GIT_CONFIG_COUNT = "1", GIT_CONFIG_KEY_0 = "safe.directory", GIT_CONFIG_VALUE_0 = "/work" }
arguments.commit = { type = "commit", description = "Identifiant du commit", required = true }
```

Côté agent : `trusted git-status`, `trusted git-show --commit 0565516`.

**À savoir** :

- `.git` garde le contenu de tout fichier suivi, à toutes ses versions. Si
  un fichier sensible a un jour été suivi, `git` peut le montrer (le
  masquage par format n'est qu'un filet) : ne déclarez pas de commande
  `git` dans ce cas. Un fichier sensible suivi apparaît aussi modifié dans
  le conteneur, où il est recouvert par un fichier vide ;

- les installeurs qui écrivent à la racine du projet échouent (lecture
  seule) : pnpm a besoin de `--store-dir=/home/la-console/.pnpm-store`
  (exemple complet : [examples/pnpm-demo](../examples/pnpm-demo/README.md)) ;
- la préparation des volumes exige `chown` dans l'image ; la console crée
  elle-même le point de montage vide d'un volume absent du dépôt ;
- une option facultative de la forme `--opt valeur` ne s'écrit pas encore :
  `"--opt={x}"` est refusé, et `["--opt", "{x}"]` laisserait `--opt` seul
  (D5.17, reportée).

## Règles d'écriture

Toute écriture passe par un **point d'accès unique** (module `write`), comme
la lecture :

- confinement : le chemin est résolu sous le `root` ; le dossier parent est
  ouvert par la racine `cap-std`, puis on vérifie que c'est bien le dossier
  contrôlé ; la suite se fait relativement à ce dossier ouvert ;
- zones protégées et fichiers sensibles refusés avant toute écriture, avec
  la casse ignorée (`.GIT/config` est `.git/config`) ; un chemin absent est
  comparé aux motifs de fichier et de dossier ;
- noms déguisés (D6b.2) : le chemin est aussi contrôlé sous les formes
  qu'un système de fichiers insensible à la casse et à la normalisation
  Unicode confond avec lui (pliage de casse complet, formes NFC et NFD), et,
  s'il existe, sous les vrais noms sur le disque de l'entrée qu'il désigne.
  Un nom contenant un caractère invisible ou de contrôle, ou un caractère
  non ASCII plié en ASCII (`ſ`, signe Kelvin, `ß`, `ı`, ligatures), est
  refusé ; les lettres accentuées ordinaires restent permises ;
- écriture **atomique** : fichier temporaire dans le même dossier, puis
  renommage ; un échec laisse le fichier intact, ses permissions sont
  gardées ; `>>` copie l'existant puis ajoute ;
- quota par requête (`[write_limits]`), tous fichiers confondus ;
- refus des fichiers à liens multiples, des fichiers spéciaux, des noms
  finissant par `.` ou une espace (Windows les retirerait) ;
- une redirection est contrôlée avant de lancer la commande ; le contenu est
  écrit d'un bloc à la fin (`sort < a > a` garde le contenu lu) ;
- `mkdir`, `mv`, `rm` contrôlent tous leurs opérandes avant de modifier quoi
  que ce soit ; `mv` d'un dossier vérifie tout son contenu, sous l'ancien et
  le nouveau nom ; `rm` et `mv` désignent un lien lui-même, pas sa cible ;
  `rm -r` est refusé (D4.3).

Les outils Read et Edit d'un harness auront les mêmes garanties en phase 7
(D4.2, D5.11, D6.2) ; d'ici là, la garantie ne porte
que sur les commandes de la console.

## Règles de lecture

Toute lecture de contenu passe par un **point d'accès unique** (module
`access`, ouverture directe interdite ailleurs par `clippy`) :

- confinement sous le `root` avec `cap-std` : un chemin modifié entre la
  vérification et l'ouverture ne peut pas en sortir ;
- seuls les fichiers ordinaires et les dossiers sont ouverts : FIFO,
  sockets et périphériques (`CON`, `NUL`...) sont refusés, sans bloquer ;
- le nom réel du fichier ouvert est redemandé au système puis contrôlé : un
  lien vers `.env` ou `.ENV` sur un disque insensible à la casse sont reconnus
  comme `.env` (vérifié sur macOS). Les formes Windows (`.env.`, nom court
  8.3) reposent sur la même règle ; `.env.` est testé sur le runner Windows de
  la CI, le nom court ne l'est pas encore ;
- `:` est refusé dans les chemins (flux alternatifs NTFS) ;
- les fichiers à liens multiples (pnpm) sont lisibles.

Un fichier sensible nommé explicitement est refusé. Dans un parcours (`grep`
récursif, glob), il est ignoré et compté : « N fichiers sensibles ignorés ».
`ls` affiche toujours son nom, sans l'ouvrir ; entrer dans un dossier sensible
est refusé. `--all` ne rend jamais un fichier sensible lisible.

`grep` a sa propre limite de 10 Mio par fichier : en parcours (récursif ou
glob), un fichier plus gros est ignoré avec une mention ; nommé explicitement,
il donne `limit`. Les globs qui sortent du `root` sont refusés avant toute
expansion. Un glob qui ne trouve rien donne « aucun fichier ne correspond » et
le code 1, après traitement des autres arguments.

## Documents de référence

- [phases/](phases/README.md) — plan de reconstruction, états des lieux et
  décisions de chaque phase ;
- [securite.md](securite.md) — modèle de menaces, confinement, limites
  connues ;
- [tests.md](tests.md) — vérifications, niveaux de test, CI.

## Développement

Gate « prêt pour PR » : `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.

Tests réels du conteneur (moteur démarré, réseau pour les images et la
démo pnpm) :
`LA_CONSOLE_DOCKER_TESTS=1 cargo test -p la-console --test conteneur`
(lancés par la CI sur Linux).

Publication : un tag `vX.Y.Z` (même version dans `Cargo.toml` et
`integrations/pi/package.json`) lance `.github/workflows/release.yml`, qui
publie les binaires (macOS arm64 et x64, Windows x64) en release GitHub,
puis le paquet npm avec leurs empreintes. Voir
[integrations/pi/README.md](../integrations/pi/README.md#publication).

## Licence

Au choix, [MIT](../LICENSE-MIT) ou [Apache 2.0](../LICENSE-APACHE), comme le
déclare `Cargo.toml` (D5.9).
