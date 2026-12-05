# État des lieux 06 — avant la phase 6

Date : 2026-12-04. Commit de référence : `0565516` (dernier commit de
`trusted git-log`), branche `refondation`, 33 commits en avance sur
`origin/refondation` selon `trusted git-status` (état du suivi local, sans
accès au réseau). PR brouillon #48, non fusionnée dans `main` (lu, décision
D5.20 ; non vérifiable sans réseau).

Arbre de travail (vérifié par `trusted git-status`, `trusted git-diff` et
`trusted git-diff --staged`) : aucun fichier suivi modifié, rien d'indexé ;
seul ce document est non suivi.

Rédigé pendant la démo de sortie de la phase 5 (D5.10) par un agent qui n'a
eu accès au dépôt **que par la console**. Première partie sans `trusted`
(approbation périmée) ; seconde partie avec `trusted`, donc avec `git` en
lecture seule et les tests.

Légende : **vérifié** = commande de la console lancée le 2026-12-04 pendant
la rédaction ; **lu** = constaté dans le code ou la documentation, non
exécuté.

Ce document décrit les défauts par leur effet. Il ne donne aucune recette
d'exploitation (dépôt public).

## Résumé

| Objectif | État |
|---|---|
| Explorer un repo sans en sortir ni lire un secret | **Atteint** par les commandes de la console (phase 1) |
| Lancer les commandes du projet autorisées par l'humain | **Atteint** (phases 2 et 3) |
| Modifier le code sans toucher aux zones protégées | **Atteint** par les commandes de la console (phase 4) |
| Travailler aussi naturellement qu'avec un shell | Décisions D5.1 à D5.27 tranchées, implémentées sur `refondation` ; démo de sortie faite sur macOS (ce document), refus à tort corrigés ; clôture rédigée dans `phase-5.md` |
| Lire et modifier par les outils Read et Edit du harness, avec les mêmes garanties | **Non commencé** : ces outils ne passent pas par la console (D4.2, D5.11) |

La phase 6 part d'un constat simple : toutes les garanties de la console
tiennent dans son processus, derrière une seule opération JSON (`exec`).
Un outil Read ou Edit du harness qui ouvre le disque lui-même n'en hérite
d'aucune.

## Ce qui marche (vérifié)

**Par la console, pendant la rédaction de ce document**

- Lecture et recherche : `cat`, `sed -n 'N,Mp'`, `head`, `tail -n`, `grep -n`, `grep -rnE`,
  `grep --include`/`--exclude-dir`, `find -name -path`, `find -iname -maxdepth`,
  `ls -l`, `ls -a`, `wc -l`, `cut -d -f` (délimiteur tabulation entre
  quotes), `sort`, `uniq -c`, `pwd` (affiche `/`), `help <commande>`.
- `.gitignore` respecté par défaut, `--all` pour l'ignorer.
- `wc` sur plusieurs fichiers : une ligne par fichier avec son nom, puis
  `total`, comme GNU.
- `grep` : `\|` est le « ou », comme GNU (D5.19 révisée).
- Écriture : la première version de ce fichier a été écrite par `echo … >`
  puis `>>` et retouchée par `sed -i` ; celle-ci est réécrite par
  here-documents `cat <<'EOF' > …` puis `>> …` (D5.27), corps littéral
  (`$` et `` ` `` compris).
- `trusted` : `git-status`, `git-log` (avec `--path`), `git-diff` (avec
  `--staged`), `test`.
- `trusted test` : tous les tests passent (452 dans la bibliothèque, 157
  dans les tests d'intégration, 0 ignoré) au second lancement. Au premier
  lancement, un test unitaire de `container::session`
  (`own_process_is_alive`) a échoué une fois dans le conteneur : corrigé
  depuis (`40980ec`, voir plus bas).

**Lu dans le code** (`crates/la-console/src/`)

- Une seule opération du protocole : `{"op": "exec", "cmd": …}`
  (`console.rs`, `handle_line`) ; toute autre opération reçoit `unknown op`.
- Le verrouillage D4.7 est contrôlé en tête de `handle_line`, avant toute
  commande.
- `LICENSE-MIT`, `LICENSE-APACHE` présents ; `spec/` et `ROADMAP.md`
  absents ; `ureq` sans fonctions par défaut a remplacé `reqwest` ;
  `tests/conteneur.rs` remplace `phase2_trusted.rs`.

## Ce que garantit la console, et ce que Read et Edit ne garantissent pas

Les garanties de la console sont décrites dans `docs/README.md` (règles de
lecture et d'écriture) et `docs/securite.md`. Pour les outils du harness, le
constat est **lu** : aucun code du dépôt ne les intercepte (pas de module,
de crochet ni de configuration de harness ; `harness` n'apparaît dans le code
que dans deux commentaires de variables de test). Un outil Read ou Edit agit
donc avec les droits du processus du harness, sans consulter
`la-console.toml` ni `trusted.toml`.

| Garantie de la console | Mécanisme (lu) | Read / Edit du harness aujourd'hui |
|---|---|---|
| Confinement sous le root (pas de `..`, `/` = racine du dépôt, liens suivis puis contrôlés, autre volume refusé) | `resolve` puis ouverture par `cap-std` sous la racine | Aucun : un chemin hors du dépôt est accessible si le processus du harness peut l'ouvrir |
| Fichier sensible jamais lu (casse ignorée, nom réel redemandé au système après ouverture) | `access::open`, `config::Sensibles` | Aucun : le contenu d'un fichier sensible est lisible |
| Fichiers spéciaux (FIFO, sockets, périphériques) refusés sans bloquer | `access` | Dépend du harness |
| Zones protégées jamais écrites (`.git`, `la-console.toml`, `trusted.toml`, `.la-console/`, sensibles, lockfiles approuvés, `[protected_files]`) | `protected::Protected`, contrôlé par `write` | Aucun : la configuration de la console et le manifeste peuvent être modifiés hors de son contrôle |
| Écriture atomique (temporaire puis renommage), permissions gardées | `write::Writer::replace` / `append` | Dépend du harness |
| Quota d'écriture par requête | `sink::DiskQuota`, `[write_limits]` | Aucun |
| Liens multiples et noms finissant par `.` ou une espace refusés en écriture | `resolve::Resolver::resolve`, `write` | Aucun |
| Masquage des formats de secrets dans toutes les sorties (filet, D1.9) | `mask::SecretFormats::mask` | Aucun : le contenu lu revient tel quel à l'agent |
| Verrouillage après une écriture de `trusted` sur une zone (D4.7) | `console::handle_line` | Ignoré : Read et Edit continuent |
| Aucun chemin de l'hôte dans les messages (D5.12) | messages réécrits, filet sur stderr | Le harness manipule des chemins absolus de l'hôte |

**Gravité** : élevée pour la lecture d'un fichier sensible et pour
l'écriture d'une zone protégée par ces outils ; ce sont les deux premiers
objectifs du modèle de menaces (`docs/securite.md`). La garantie actuelle est
écrite noir sur blanc dans `docs/README.md` : « d'ici là, la garantie ne
porte que sur les commandes de la console ».

## Ce qui ne marche pas

### Sécurité

| Sujet | Gravité | |
|---|---|---|
| Outils Read et Edit (et Write) du harness hors de la console : confinement, fichiers sensibles, zones protégées, quota, masquage non appliqués | Élevée (objet de la phase 6) | lu |
| Limites connues et risques acceptés de `docs/securite.md` (lien dur vers l'extérieur sur le même volume, masquage contournable par transformation, détection après coup pour `writes = true`, `.git` lisible par `trusted`) | Acceptés | lu |

### Fonctionnel : ce que la console offre aujourd'hui à la place de Read et Edit

| Sujet | Gravité | |
|---|---|---|
| Aucune opération autre que `exec` : lire ou modifier passe par une ligne de commande de style shell | Gênant pour un harness | lu |
| Lecture par morceaux possible (`sed -n` sur une plage, `cat -n`, `head`, `tail`) ; sortie plafonnée à 1 Mio par réponse (`DEFAULT_MAX_OUTPUT_BYTES`), lecture plafonnée à 1 Mio (`DEFAULT_MAX_READ_BYTES`) | Faible | lu |
| `sed -i s///` travaille ligne par ligne : aucun remplacement d'un bloc de plusieurs lignes, ce que fait l'outil Edit | Gênant | lu (`commands/sed.rs`) |
| Écrire un contenu complet passe par un here-document (D5.27) : le corps est littéral, mais il reste à l'intérieur d'une ligne de commande, que l'appelant doit lui-même transmettre intacte ; réécrire un fichier long demande plusieurs requêtes (`>` puis `>>`) | Faible | vérifié (rédaction de ce document) |

### Non vérifié

| Sujet | |
|---|---|
| CI de la PR #48 : vérifiée après coup, verte sur `0123ee1` (voir « CI ») | — |
| Démo Windows de la phase 5 ; Rancher Desktop ; Windows avec moteur ; nightly | reportés |

## Points d'appui dans le code

- `resolve` : `Resolver::resolve_read` (lecture, liens multiples acceptés,
  autre volume refusé), `Resolver::resolve` (écriture, liens multiples
  refusés), `Resolver::resolve_entry` (un lien désigné lui-même).
- `access` : `open` et `open_file`, point d'accès unique en lecture ;
  l'ouverture directe est interdite ailleurs par `clippy.toml`
  (`disallowed-methods`).
- `write` : `Writer::target`, `replace`, `append`, `create_dir`, `remove`,
  `rename`, point d'accès unique en écriture, atomique, avec quota.
- `protected` : `Protected::is_protected`, `ALWAYS_PROTECTED`.
- `config` : `Sensibles` (fichiers sensibles), `[write_limits]`.
- `mask` : `SecretFormats::mask`, appliqué à toutes les réponses.
- `sink` : `DiskQuota`, `sensitive_match`, plafonds de sortie.
- `console` : `Request { op, cmd }` et `handle_line`, seul endroit où une
  nouvelle opération s'ajouterait ; le verrouillage D4.7 y est déjà vérifié.
- Décisions : D4.1 (l'écriture passe par des commandes de style shell dans
  `exec` ; « l'écriture d'un contenu complet relève des outils du harness »),
  D4.2 (Read et Edit passeront par des opérations de la console), D5.11
  (phase dédiée), D1.9 (masquage : filet ; le harness masque lui-même ses
  propres valeurs).

## Changements depuis l'état des lieux précédent

Phase 5 sur `refondation` (après `c90f43f`, qui clôt la phase 4, jusqu'à
`0565516`, vérifié par `trusted git-log`) : un seul lexeur POSIX (D5.1,
D5.21, D5.22) ; `;` et `||` (D5.2) ; options usuelles, `pwd`, `/dev/null`
(D5.3) ; `find` (D5.5) ; `http` par `ureq`, ports déclarés (D5.6) ; `git`
par `trusted` (D5.4) ; chemins commençant par `/` (D5.26) ; sortie de
`grep` et de `ls` alignée sur bash (D5.13, D5.14) ; pipe, globs et noms
cachés comme bash (D5.23, D5.24, D5.25) ; aucun chemin de l'hôte dans les
messages (D5.12) ; `spec/` et `ROADMAP.md` supprimés, `AGENTS.md` réécrit
(D5.8) ; licences (D5.9) ; tests ignorés traités et `tests/conteneur.rs`
(D5.15, D5.16) ; phase 6 ajoutée au plan (D5.18).

### Après la première partie de la démo de sortie (D5.10)

Cinq commits après `0d60878`, vérifiés par `trusted git-log` et
`trusted git-log --path`, puis par la console :

- `aa47e75` — `docs/README.md` à l'état de la phase 5 : la ligne 9 dit
  « phase 5 (Confort) », `http` est décrit, Read et Edit sont renvoyés à
  la phase 6. Les trois écarts relevés dans la première version de ce
  document sont corrigés.
- `23b4935` — `wc` comme GNU : une ligne par fichier avec son nom, puis
  `total` (`commands/wc.rs`, `docs/README.md`).
- `487318a` — D5.19 révisée : `\|` est le « ou » de `grep`, comme GNU, avec
  ou sans `-E`, littéral avec `-F` ; `\(` et `\{` restent des caractères
  (`commands/grep.rs`, `docs/README.md`, `phase-5.md`).
- `5a4fc9a` — `grep` : le message de la limite de fichiers dit comment
  réduire la recherche (dossier plus précis, `--include`, `--exclude-dir`)
  (`commands/grep.rs`, test `grep_file_limit_suggests_how_to_narrow`).
- `0565516` — D5.27 : here-document `<<'EOF'`, corps littéral, vers un
  fichier ou un `|` ; délimiteur sans quotes accepté seulement si le corps
  ne contient ni `$`, ni `` ` ``, ni `\` ; `<<-` et `<<<` reçoivent un
  message clair (`docs/README.md`, `phase-5.md`).

### Après la seconde partie de la démo

Ajouté par l'humain et son assistant après la démo (**lu**, non vérifié
par l'agent) :

- `40980ec` — un `$` qui n'ouvre aucune expansion est littéral, comme bash
  (`grep -c "^$" f`) ; le test `own_process_is_alive` est stable (un pid
  hors de la plage `i32` était lu par `kill` comme un groupe de processus).
- `93b00c4` — `sed -n` accepte plusieurs plages (`'1,5p;20,30p'`), comme
  GNU sed.
- `58918d4` — `trusted git-show --commit <id>` (nouveau type d'argument
  `commit`) ; `trusted.toml` modifié, nouvelle approbation par l'humain.
- Section de clôture ajoutée à `phase-5.md`.

## CI

Tests locaux : `trusted test` passe (voir « Ce qui marche »). La CI de la
PR #48 n'était pas vérifiable depuis la console (ni réseau ni `gh`) ; vérifiée
ensuite hors console : verte sur `0123ee1` (Linux, macOS, Windows, conteneur,
clippy, fmt, deny), après deux corrections de tests (voir `phase-5.md`).
Workflows présents : `.github/workflows/ci.yml` et `nightly.yml`.

## Écarts entre doc et code

Aucun connu : l'écart relevé ici (`phase-5.md` sans clôture) est corrigé.

## Conséquences pour la phase 6 : questions à trancher

Aucune n'est tranchée ici ; options listées sans ordre de préférence.

1. **Où se fait le contrôle ?**
   A. un crochet du harness avant chaque appel (par exemple `PreToolUse`
   dans Claude Code) qui demande à la console si le chemin est permis, puis
   laisse l'outil natif agir ; B. un crochet qui refuse Read et Edit et
   renvoie l'agent vers la console ; C. des outils de remplacement servis par
   la console (opérations JSON dédiées, ou serveur MCP) et les outils natifs
   désactivés dans la configuration du harness ; D. une combinaison.
   Point à peser : en A, le contrôle et l'accès sont deux étapes séparées ;
   en C, l'accès passe par `access` et `write`.
2. **Forme côté console** : nouvelles opérations du protocole (`read`,
   `edit`, `write`) à côté de `exec`, ce qui rouvre explicitement D4.1 ; ou
   nouvelles commandes de style shell dans `exec` ; ou une bibliothèque
   (`la_console::access`, `write`) appelée par un autre programme.
3. **Outils concernés** : Read et Edit seulement ; ou aussi Write (contenu
   complet, que D4.1 a renvoyé au harness), Glob, Grep, NotebookEdit ; et
   l'outil Bash du harness, qui contourne lui aussi la console.
4. **Sémantique de Read** : décalage et nombre de lignes ; numérotation des
   lignes ; plafond (1 Mio aujourd'hui) ; fichiers binaires, images, PDF :
   refus ou prise en charge ; masquage appliqué ou non au contenu lu.
5. **Sémantique d'Edit** : remplacement exact d'une chaîne qui doit être
   unique (ou toutes les occurrences) ; fins de ligne CRLF, BOM, fichiers
   non UTF-8 ; passage obligé par `write::Writer` (atomique, quota) ;
   détection d'une modification entre la lecture et l'écriture (empreinte) :
   oui ou non.
6. **Masquage et réécriture** : un contenu lu avec un secret masqué, puis
   réécrit par Edit ou Write, remplacerait le secret par
   `[secret masqué : …]` dans le fichier. Options : refuser l'écriture d'un
   fichier dont la lecture a été masquée ; appliquer Edit sur le contenu
   réel en ne masquant que l'affichage ; accepter et documenter.
7. **Chemins** : chemins absolus de l'hôte donnés par le harness (acceptés
   s'ils sont sous le root, D5.26) ; chemins relatifs au root ; réponse
   avec des chemins relatifs seulement (D5.12).
8. **Harness visés** : Claude Code seul, ou une interface générique ;
   installation de la configuration du harness par `la-console init`, par
   une commande à part, ou par la documentation seule.
9. **Verrouillage et journal** : les nouveaux accès suivent-ils le
   verrouillage D4.7 et le même format de réponse JSON ?
10. **Critères de sortie** : démo d'une session agent qui lit et modifie
    par Read et Edit, avec un Read sur un fichier sensible et un Edit sur une
    zone protégée refusés, sur macOS et sur Windows ; état des lieux final
    `07-final.md`.
11. **Reportés** : D3.11/D5.17 (option facultative dans `trusted.toml`),
    Rancher Desktop, Windows avec moteur, nightly, fusion de la PR #48
    (D5.20), démo de la phase 5 sur Windows. La nouvelle approbation de
    `trusted.toml` a été faite entre les deux parties de la démo, puis une
    autre après l'ajout de `git-show` (`58918d4`).
