# la-console — vue d'ensemble

**la-console** est une fausse console, volontairement très limitée et très sûre,
destinée à être pilotée par un agent (IA) sans risque de sortie de son périmètre.
L'agent envoie des commandes en texte — une ligne JSON par commande sur stdin —
et la console répond en JSON, une ligne par réponse sur stdout.

Le projet se reconstruit par phases ([phases/README.md](phases/README.md)).
Ce document décrit l'état à la fin de la **phase 1 (Lire)** : une console en
**lecture seule**.

## Principes

- **Périmètre absolu** : tout accès fichier est confiné sous un répertoire `root` donné.
- **Lecture seule** en phase 1 : pas d'écriture, pas de `trusted`, pas de `http`.
- **Fail-closed** : au doute, refuser. Aucun `unsafe`.
- **Aucun secret dans la console** : elle protège les secrets par la liste des
  fichiers sensibles et par un masquage par format, sans jamais en détenir.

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
  `credentials.*`. Elle est entièrement modifiable : c'est la seule liste.
- `[secret_masking.formats.<nom>]` : les formats de jetons masqués dans toutes
  les réponses, messages d'erreur compris (`[secret masqué : <nom>]`). Chaque
  format s'active, se désactive (`enabled = false`), se modifie ou s'ajoute.
  C'est un filet, pas une garantie.

## Lancement et protocole

```sh
la-console --root <dépôt> [--timeout-secs N] [--max-output-bytes N]
```

- Entrée : `{"op": "exec", "cmd": "ls src"}`
- Sortie : `{"ok": true, "code": 0, "stdout": "...", "stderr": "", "truncated": false}`
- Refus : `{"ok": false, "code": 2, "kind": "denied", "stdout": "", "stderr": "denied: ...", "truncated": false}`

En cas d'échec, le champ `kind` (absent en cas de succès) classe l'erreur :
`denied` (code 2, refus de sécurité), `limit` (code 3, limite dépassée) ou
`fail` (code 1, erreur d'usage ou d'entrée-sortie). Une requête non UTF-8 ou
non JSON reçoit un refus ; elle n'arrête jamais la console.

La console est stateless : chaque commande repart du `root`. Elle tourne sur
macOS, Linux et Windows natif.

## Commandes disponibles

`help [commande]` liste les commandes et leurs syntaxes. En phase 1 :

- lecture : `cat`, `ls [--all]`, `head`, `tail`, `wc`, `json`, `grep` (flags
  usuels, `-r`, `--all`/`-a`, `--include`/`--exclude`/`--exclude-dir`,
  `-f`, `--exclude-from`) ;
- filtres de flux : `sort`, `uniq`, `cut`, `tr`, `sed s///` (affiche le
  résultat, ne modifie rien) ;
- `echo <texte>` ;
- opérateurs : `|`, `&&`, `;`, redirection d'entrée `<`, `2>&1`, globs.

`trusted`, `http`, `sub`, `tee`, `sed -i` et les redirections vers un fichier
répondent `denied: commande indisponible` (décision D1.5). Leur code reste dans
le dépôt pour les phases suivantes.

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
- [spec/](../spec/README.md) — spécification de la cible ; certaines parties
  décrivent des fonctions des phases suivantes.

## Développement

Gate « prêt pour PR » : `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
