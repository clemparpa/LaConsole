# État des lieux 07 — avant la phase 7

Date : 2026-12-05. Commit de référence : `21bcf2f` (vérifié par
`git rev-parse --short HEAD`), branche `refondation` (vérifié par
`git branch --show-current`). `git status -b` indique la branche à jour
avec `origin/refondation` (état du suivi local, sans accès au réseau).
`refondation` a 123 commits de plus que `main` (`git rev-list --count
main..refondation`), 0 de retard. PR brouillon #48, non fusionnée dans
`main` (**communiqué**, D5.20).

Arbre de travail (vérifié par `git status`, `git diff`, `git diff --staged`
et `git ls-files -o --exclude-standard`) : aucun fichier suivi modifié,
rien d'indexé, aucun fichier non suivi hors des fichiers ignorés ; seul ce
document s'y ajoute.

Rédigé pendant la démo de sortie de la phase 6 (D6.18) par un agent qui
n'a eu accès au dépôt **que par la console**, **sans `trusted`** : toute
lecture de git passe par la commande `git` intégrée. Chaque requête est
journalisée pour être relue avec l'humain.

Légende : **vérifié** = commande de la console lancée le 2026-12-05
pendant la rédaction ; **lu** = constaté dans le code ou la documentation,
non exécuté ; **communiqué** = information donnée par l'orchestrateur de la
démo, non vérifiable par la console (ni réseau ni `gh`).

Ce document décrit les défauts par leur effet. Il ne donne aucune recette
d'exploitation (dépôt public).

## Résumé

| Objectif | État |
|---|---|
| Explorer un repo sans en sortir ni lire un secret | **Atteint** par les commandes de la console (phase 1) |
| Lancer les commandes du projet autorisées par l'humain | **Atteint** (phases 2 et 3) |
| Modifier le code sans toucher aux zones protégées | **Atteint** par les commandes de la console (phase 4) |
| Travailler aussi naturellement qu'avec un shell | **Atteint** sur macOS (phase 5, close le 2026-12-05) ; démo Windows reportée |
| Lire l'état et l'historique git sans rien déclarer | **Implémenté** (D6.1 à D6.23) ; ce document est la démo de sortie ; clôture à écrire dans `phase-6.md` |
| Lire et modifier par les outils Read et Edit du harness, avec les mêmes garanties | **Non commencé** : aucun code du dépôt ne les intercepte (objet de la phase 7) |

## Ce qui marche (vérifié)

### Commande `git` intégrée (phase 6)

Toutes ces commandes ont été lancées sur ce dépôt, sans `trusted` :

- **Référence et état** : `git rev-parse --short HEAD`,
  `git rev-parse --abbrev-ref HEAD`, `git rev-parse --show-toplevel`
  (répond `/`, D5.12), `git status` (long), `git status -s -b`
  (`## refondation...origin/refondation`), `git diff`, `git diff --staged`,
  `git ls-files -m`, `git ls-files | wc -l` (162 fichiers suivis).
- **Historique** : `git log --oneline --reverse 0565516..HEAD` (28
  commits, chiffre confirmé par `git rev-list --count 0565516..HEAD`),
  `git log --format='%h %ad %an %s' -n 3`, `git log --stat -n 1 <rév>`,
  `git log --grep=D6.16`, `git log --since=… --author=…`,
  `git log --follow -- docs/phases/decisions/phase-6.md`,
  `git log -S ALWAYS_PROTECTED`, `git log -G 'D6\.1[0-9]' -- docs`,
  `git shortlog -s -n`, `git rev-list --count HEAD` (167).
- **Diffs** : `git diff --stat 0565516 HEAD` (43 fichiers), `git diff
  <rév>~1 <rév> --name-status`, `git diff -U1 <rév>~1 <rév> -- trusted.toml`,
  `git diff main...refondation --stat -- docs`,
  `git show --stat --oneline <rév>`.
- **Fichier à une révision** : `git show 0565516:trusted.toml | head`
  (l'ancien manifeste avec les quatre `git-*`), `git show 0565516:docs`
  (liste d'un dossier).
- **Blame** : `git blame -L 1,5 docs/securite.md`,
  `git blame -L 1,+2 HEAD~5 -- docs/README.md`.
- **Grep sur une révision** : `git grep -n -c gix HEAD --
  crates/la-console/Cargo.toml docs`.
- **Références** : `git branch -a -v` (branches locales et distantes),
  `git branch --contains 0565516`, `git branch --show-current`, `git tag`
  (aucun tag), `git merge-base main refondation`,
  `git describe --tags --always`, `git describe --always main`,
  `git ls-tree HEAD`.
- **Bornes (D6.14)** : `git log` sans `-n` s'arrête à 200 commits et le dit
  sur stderr (« limited to 200 commits (use -n N, at most 10000) ») ;
  `-n 20000` est refusé (`limit`) ; `git ls-files -o` sans
  `--exclude-standard` s'arrête au-delà de 10 000 fichiers (le dossier
  `target` ignoré) avec un message clair.
- **Utilisable dans les pipes** (D6.6) : `git … | head`, `| wc -l`,
  `| grep`, `| sort -u`.

### Garanties de `docs/README.md` et `docs/securite.md`, vérifiées par des refus

| Garantie | Commande essayée | Résultat |
|---|---|---|
| `config`, `remote`, `reflog`, `stash` refusés (D6.7) | `git config --list`, `git remote -v`, `git reflog`, `git stash list` | `denied`, avec la liste des sous-commandes acceptées |
| Sous-commandes qui écrivent ou joignent le réseau refusées (D6.17) | `git commit -m x`, `git checkout main`, `git fetch` | `denied` : « not available », liste des acceptées |
| `branch` et `tag` en liste seulement | `git branch nouvelle`, `git branch -d main`, `git tag v0`, `git tag -d v0` | `denied` : « only listing is accepted » |
| Options globales qui changent de dépôt refusées | `git -C docs log`, `git --git-dir=.git log`, `git -c … log` | `denied` : « global option … refused » |
| Options qui écrivent ou lancent un programme refusées (D6.8) | `git log --output=…`, `git diff --ext-diff`, `git diff --no-index` | refusées, mais en `fail` « unsupported option » (voir « Écarts ») |
| Pas de reflog dans les révisions | `git show 'HEAD@{1}'` | `fail` avec la liste des formes acceptées |
| `blame -w` refusé (D6.21) | `git blame -w docs/securite.md` | `fail` avec un message qui cite D6.21 |
| `--no-pager` accepté sans effet | `git --no-pager log -n 1 --oneline` | accepté |
| Aucune écriture de l'index par `status` (D6.13) | `ls -l .git/index`, `git status`, `ls -l .git/index` | taille et date inchangées (à la minute près) |
| `trusted git-*` retirés (D6.16) | `help` | `trusted` ne liste plus que `build`, `fmt`, `fmt-fix`, `lint`, `test`, `test-suite` |

**Fichiers sensibles dans l'historique (D6.10)** : non vérifiable sur ce
dépôt. Aucun fichier sensible n'y a jamais été suivi : `git log --all -n
10000 --name-only` filtré sur les noms sensibles usuels ne trouve rien, et
`git show HEAD:.env` répond « does not exist ». La garantie est **lue** dans
le test `sensitive_files_keep_their_name_but_never_their_content`
(`commands/git/tests.rs`) : nom affiché, contenu omis dans `log -p`,
`--stat`, `show`, `diff`, y compris après renommage ; `show rév:.env`
refusé ; blob par identifiant refusé.

**Configuration piégée (D6.1, D6.23)** : **lu** dans le test
`trapped_config_never_runs_a_program` : diff externe, `textconv`, moniteur
de fichiers, pager et filtres configurés ; aucun programme lancé par
`diff`, `show`, `log -p`, `log --stat`.

### Autres commandes de la console

Utilisées pendant la rédaction, sans refus à tort hors de ceux listés plus
bas : `help`, `cat`, `sed -n` (plusieurs plages), `grep -n`, `grep -rn
--include`, `grep -c`, `find --all -maxdepth -name`, `ls -a`, `ls -l`,
`wc -l`, `head`, `tail`, `sort -u`. Ce fichier est écrit par here-document
(`cat <<'EOF' > …`), D5.27.

## Ce qui ne marche pas / limites

### Sécurité

| Sujet | Gravité | |
|---|---|---|
| Outils Read, Edit et Write du harness hors de la console : confinement, fichiers sensibles, zones protégées, quota, masquage, verrouillage D4.7 non appliqués (tableau complet dans l'état des lieux 06, toujours exact) | Élevée (objet de la phase 7) | lu : aucun module, crochet ni configuration de harness dans `crates/` ; une seule opération `exec` dans `console.rs` |
| `git config` et `git remote` sont refusés parce que la configuration peut contenir des identifiants, mais le fichier de configuration du dépôt, sous `.git`, reste lisible par `cat` ; de même, les journaux de références refusés par `git reflog` restent lisibles par les commandes de lecture. Le motif de D6.7 ne tient donc que pour la commande `git` | Moyenne (un dépôt cloné avec un jeton dans l'URL l'exposerait ; le masquage par format est le seul filet) | vérifié (lisibilité seulement ; aucune valeur reproduite ici) |
| Contenu sensible commité sous un nom ordinaire : lisible dans l'historique (D6.10, limite documentée) | Acceptée | lu |
| `git blame` non interruptible pendant le calcul ; budget vérifié avant et après | Faible, acceptée | lu (`docs/securite.md`) |
| Le test d'absence d'écriture dans `.git` ne lance ni `git status` ni `git blame` (seulement `diff`, `ls-files`, `log -p`, `show`) ; le test de configuration piégée ne lance pas `status` | Faible (vérifié à la main pour `status` sur ce dépôt) | lu |
| Limites antérieures (lien dur sur le même volume, masquage contournable par transformation, détection après coup pour `writes = true`, `.git` lisible par `trusted`) | Acceptées | lu |

### Fonctionnel

| Sujet | Gravité | |
|---|---|---|
| Aucune opération autre que `exec` : un harness ne peut pas brancher Read ou Edit sur la console sans passer par une ligne de commande | Gênant (phase 7) | lu |
| `sed -i` ligne par ligne : aucun remplacement d'un bloc de plusieurs lignes, ce que fait Edit | Gênant | lu |
| `grep` : `(` ouvre toujours un groupe (syntaxe étendue) ; un motif qui mélange `\|` et une parenthèse seule, valide en GNU grep basique, échoue avec un message qui montre l'expression réécrite en interne | Faible | vérifié |
| `git diff --stat` sans différence affiche « 0 files changed… » là où git n'affiche rien | Faible (format, D6.9) | vérifié |
| `git show ':/texte'` reçoit un message qui parle de l'index (« ':<path>' (index) not supported ») alors que la forme désigne une recherche dans les messages de commit | Faible (refus justifié, message inexact) | vérifié |
| `.mailmap` non appliqué (`shortlog`, `blame`) ; opérations en cours autres que la fusion non signalées par `status` ; pas de `--dirty` pour `describe` | Faible, documenté | lu |

### Non vérifié

| Sujet | |
|---|---|
| Tests du workspace : non lancés pendant cette démo (`trusted` interdit) | CI communiquée verte, voir « CI » |
| Démo de la phase 6 sur Windows | Non faite ; tests Windows en CI seulement (communiqué) |
| Masquage de la sortie de `git` (D6.11) | lu : test ajouté par `8b0efc8` dans `tests/phase1_masquage.rs` ; aucun secret au format reconnu dans l'historique de ce dépôt pour le vérifier ici |
| Worktree lié, `.git` qui pointe dehors, alternates hors de la racine | lu : tests `linked_worktree_is_read`, `linked_worktree_with_mismatched_back_link_is_refused`, `dotgit_file_pointing_outside_is_refused`, `common_dir_or_alternates_outside_the_root_are_refused` ; ce dépôt n'est pas un worktree lié |
| Nightly, Rancher Desktop, Windows avec moteur | Reportés |

## Changements depuis l'état des lieux 06

28 commits après `0565516` (commit de référence du 06), vérifiés par
`git log --oneline --reverse 0565516..HEAD` ; contenu de certains vérifié
par `git show --stat` et `git diff`. Au total : 43 fichiers, environ
9 000 lignes ajoutées (`git diff --stat 0565516 HEAD`), dont la plus grande partie
dans `crates/la-console/src/commands/git/` et `Cargo.lock`.

**Fin de la phase 5** (déjà décrits dans le 06, comme « lu » ; présents
dans l'historique) :

- `40980ec` — `$` littéral comme bash, test de pid stable.
- `93b00c4` — `sed -n` à plusieurs plages.
- `58918d4` — `trusted git-show --commit <id>` (retiré depuis, `819f5a4`).
- `c651067`, `6f4b581`, `301b689` — clôture de la phase 5, état des lieux
  06, CI verte sur `0123ee1`.
- `c615427`, `0123ee1` — corrections de tests pour la CI (Windows,
  conteneur).

**Décisions de la phase 6** :

- `866fddb` — cadrage : git par `gix`, ordre des phases (git, puis Read et
  Edit, puis sondes), base des sondes (D6.1 à D6.5).
- `efebe6b` — décisions détaillées D6.6 à D6.19 (commande intégrée,
  worktrees liés) ; état des lieux 06 corrigé.
- `09229e6` — D6.20 à D6.23 (Rust stable et `gix` 0.91, `blame -w` refusé,
  alternates, `status` sans filtre).

**Commande `git` intégrée** (`crates/la-console/src/commands/git/`) :

- `e727848` — ouverture vérifiée du dépôt, `rev-parse`.
- `328e383` — `log` (révisions, plages, formats, filtres, chemins).
- `3f77a71` — moteur de diff de la console, `diff` entre révisions, `show`,
  `log -p`/`--stat`.
- `fff8818` — `log -S`, `-G`, `--follow`.
- `417b52d` — index et arbre de travail : `diff`, `--staged`, `diff <rév>`,
  `ls-files`.
- `51b1fb0` — `status` (long, court, porcelain, branche amont, conflits).
- `6b99f42`, `a2813d7` — `branch`, `tag` (en liste), `ls-tree` ; correction
  clippy.
- `b1f8516` — `rev-list --count`, `merge-base`, `describe`.
- `2eacc34` — `shortlog -s`.
- `66df2ad` — `blame`.
- `65106b1` — `grep` sur une révision.
- `ed109a5` — largeur des identifiants de `blame` comme le git actuel.

**Tests, sécurité, documentation, manifeste** :

- `8b0efc8` — test du masquage de la sortie de `git` (D6.11).
- `21bcf2f` — test d'absence d'écriture dans `.git` stable sous Windows.
- `82af903` — `docs/securite.md` : section « `git` intégré » et limites.
- `819f5a4` — `trusted.toml` : retrait des quatre commandes `git-*`
  (D6.16) ; `docs/README.md` garde un exemple de git en `trusted` pour les
  projets qui en veulent. Ce changement de `trusted.toml` demande une
  nouvelle approbation par l'humain (non vérifiable ici, `trusted`
  interdit pendant la démo).

Dépendance : `gix` 0.91 sans fonctionnalités par défaut, avec `sha1`,
`revision`, `blob-diff`, `blame` (vérifié dans
`crates/la-console/Cargo.toml`).

## Décisions de la phase 6 : critères de sortie (D6.18, D6.19)

| Critère | État | Preuve |
|---|---|---|
| Test : fichier sensible dans l'historique | Rempli (lu) | `sensitive_files_keep_their_name_but_never_their_content`, `pickaxe_never_searches_sensitive_files`, `modified_sensitive_file_shows_its_name_only`, `ls_tree_hides_sensitive_blob_ids`, `git_grep_omits_sensitive_and_needs_a_revision` |
| Test : `.git` qui pointe dehors | Rempli (lu) | `dotgit_file_pointing_outside_is_refused`, `dotgit_symlink_is_refused`, `common_dir_or_alternates_outside_the_root_are_refused` |
| Test : configuration piégée qui ne lance rien | Rempli (lu) | `trapped_config_never_runs_a_program`, `config_includes_and_host_environment_are_ignored` |
| Test : renommage d'un fichier sensible | Rempli (lu) | même test que le premier critère (`.env` renommé, nom affiché, contenu omis) |
| Test : worktree lié valide, lien retour qui ne correspond pas (D6.19) | Rempli (lu) | `linked_worktree_is_read`, `linked_worktree_with_mismatched_back_link_is_refused`, `status_names_a_linked_worktree` |
| CI verte sur Linux, macOS et Windows | Rempli (communiqué) | CI de la PR #48 verte sur `21bcf2f`, le commit de référence |
| Démo : une session agent rédige l'état des lieux 07 avec `git` intégré, sans `trusted` | Fait sur macOS (ce document) ; relecture du journal avec l'humain à faire | aucune commande `trusted` dans la session ; refus relevés à relire |
| Démo sur Windows (exigée par le cycle de `docs/phases/README.md`, non citée par D6.18) | Non faite | à trancher (question 12) |

Les autres décisions sont implémentées selon la documentation et les
essais ci-dessus : D6.6 à D6.14 et D6.21 vérifiées en partie par des
commandes (voir « Ce qui marche »), D6.15 et D6.20 lues dans
`Cargo.toml`, D6.16 vérifiée par `help` et `git show --stat 819f5a4`.
D6.3 et D6.4 portent sur la phase 8 ; D6.5 n'a rien à implémenter.
`phase-6.md` n'a pas encore de section de clôture.

## CI

**Communiqué** : la CI de la PR #48 est verte sur le commit `21bcf2f`
(fmt, clippy, `cargo deny` et audit, tests sur macOS, Ubuntu et Windows,
conteneur Docker). La PR #48 est en brouillon, non fusionnée.

Non vérifiable par la console : ni réseau, ni `gh`, et `trusted test`
interdit pendant cette démo. Workflows présents : `.github/workflows/ci.yml`
et `nightly.yml` (vérifié par `ls`) ; état du nightly inconnu.

## Après la démo (relecture du journal avec l'humain)

Relu le 2026-12-05 avec l'humain : 131 requêtes, aucune commande
`trusted`, 33 refus ou échecs. 24 refus sont justifiés et leurs messages
sont clairs. Les autres ont été corrigés, chacun avec un test, après les
décisions D6.24 à D6.26 (`phase-6.md`) :

- `82964d8` : décisions D6.24 à D6.26.
- `1b8eda6` : `git diff --stat` sans différence n'écrit plus rien, comme
  git. Le test d'absence d'écriture dans `.git` lance aussi `status`,
  `blame`, `grep`, `branch -vv` et `describe`.
- `d334bbf` (D6.24) : toute option de `git` hors liste est `denied`, avec
  la syntaxe acceptée de la sous-commande (`blame -w` compris). `git -c` a
  son propre message (configuration, pas dépôt), et `git show ':/texte'`
  renvoie vers `git log --grep`.
- `db144b4` (D6.25) : `.git` est toujours sensible pour les commandes de
  lecture, même avec un motif `!` ; seule la commande `git` le lit. Cela
  répond à la question 11 et au défaut « `.git` lisible » plus haut.
- `e6b0289` (D6.26) : `{` et `}` sont littéraux comme dans bash
  (`git show HEAD@{1}` arrive à git et reçoit son message). Un groupe
  `{ …; }` et une expansion `{a,b}` sont refusés, chacun avec son message.
- `42b1e49` : un motif `grep` invalide est cité tel qu'écrit, sans
  l'expression réécrite en interne. Un `(` qui ouvre un groupe est
  expliqué.
- `b5e0782` : docs périmées corrigées (écarts 1, 3 et 6 ci-dessous ;
  l'écart 2 dans `d334bbf`).

Approbation de `trusted.toml` après `819f5a4` : faite par l'humain, avec
`la-console approve` puis `la-console install` (**communiqué**).

## Écarts entre doc et code

1. `docs/README.md`, ligne 9 : « Ce document décrit l'état de la
   **phase 5 (Confort)** », alors qu'il décrit aussi `git` intégré
   (phase 6).
2. `docs/README.md`, section `git` : « Les autres sous-commandes de lecture
   arrivent au fil de la phase. » Toutes les sous-commandes de D6.7 sont
   là ; la phrase est périmée.
3. `docs/phases/README.md`, phase 6 : « `blame` si possible » et
   « Critères de sortie : à fixer avec les décisions », alors que `blame`
   est livré et que D6.18 fixe les critères.
4. D6.6 : « toute sous-commande ou option hors liste est refusée avec un
   message qui dit ce qui est accepté ». Pour une sous-commande, c'est le
   cas ; pour une option, le message est « unsupported option '…' », de
   type `fail` et non `denied`, sans la liste des options acceptées
   (`--output`, `--ext-diff`, `--no-index`, que D6.8 dit « refusées
   explicitement »).
5. Le message de refus de `git -c …` dit « the repository is always the one
   at the root », raison exacte pour `-C` et `--git-dir`, mais pas pour
   `-c` (qui change la configuration, pas le dépôt).
6. D5.11 et D5.18 (`phase-5.md`) parlent encore d'une phase 6 « Read et
   Edit » et d'un état des lieux final `07-final.md` ; D6.2 les a remplacées
   (phase 7, `09-final.md`) sans que ces entrées soient annotées comme
   révisées.
7. D6.19 dit que le dossier commun d'un worktree lié n'est « jamais lu par
   `cat`, `ls` » ; pour un dépôt ordinaire, `.git` reste lisible par ces
   commandes (voir « Sécurité »). Ce n'est pas contraire à la lettre de
   D6.19, mais les deux cas ne sont pas traités de la même façon.

## Conséquences pour la phase 7 : questions à trancher

Aucune n'est tranchée ici, sauf la 11 et la 13, tranchées et traitées
après la démo (D6.24, D6.25) ; la 14 est traitée (voir « Après la
démo »). Chaque question donne le contexte, les options
et une recommandation de l'agent ; la décision revient à l'humain. Les
questions 1 à 10 reprennent celles de l'état des lieux 06 (toujours
ouvertes, D6.2 les a passées à la phase 7) ; les suivantes viennent de
cette démo.

1. **Où se fait le contrôle ?**
   Contexte : Read, Edit et Write du harness ouvrent le disque eux-mêmes.
   Options : A. crochet du harness avant chaque appel (par exemple
   `PreToolUse` dans Claude Code) qui demande à la console si le chemin est
   permis, puis l'outil natif agit ; B. crochet qui refuse les outils
   natifs et renvoie vers la console ; C. outils de remplacement servis par
   la console, outils natifs désactivés dans la configuration du harness ;
   D. C avec B comme filet.
   Recommandation : D. En A, le contrôle et l'accès sont deux étapes
   séparées (un chemin peut changer entre les deux) et l'accès ne passe ni
   par `access` ni par `write` ; en C seul, un outil natif réactivé par
   erreur contourne tout.
2. **Forme côté console**.
   Options : A. nouvelles opérations du protocole (`read`, `edit`, `write`)
   à côté de `exec`, ce qui rouvre explicitement D4.1 ; B. nouvelles
   commandes de style shell dans `exec` ; C. bibliothèque appelée par un
   autre programme.
   Recommandation : A, en rouvrant D4.1 par une entrée datée. Les
   arguments d'un Edit (deux textes de plusieurs lignes) passent mal dans
   une ligne de commande ; une opération JSON garde le point unique
   `handle_line` (verrouillage D4.7, masquage, format de réponse).
3. **Outils concernés**.
   Options : Read et Edit seulement ; plus Write ; plus Glob, Grep,
   NotebookEdit ; plus l'outil Bash du harness, qui contourne lui aussi la
   console.
   Recommandation : Read, Edit, Write, Glob, Grep servis par la console ;
   Bash du harness et NotebookEdit désactivés par la configuration
   installée. Sans traiter Bash, la garantie de la phase reste partielle.
4. **Sémantique de Read**.
   Options : décalage et nombre de lignes ; numérotation ; plafond (1 Mio
   aujourd'hui) ; binaires, images, PDF refusés ou pris en charge ;
   masquage appliqué ou non.
   Recommandation : décalage et nombre de lignes, numérotation comme
   `cat -n`, même plafond, binaires refusés au départ, masquage appliqué
   comme partout (D1.9).
5. **Sémantique d'Edit**.
   Options : remplacement exact d'une chaîne unique, ou toutes les
   occurrences ; CRLF, BOM, non UTF-8 ; passage par `write::Writer` ;
   détection d'une modification entre lecture et écriture (empreinte).
   Recommandation : chaîne exacte et unique, option « toutes » ; passage
   obligé par `write::Writer` (atomique, quota, zones protégées) ; fins de
   ligne et BOM conservés ; non UTF-8 refusé ; empreinte : oui.
6. **Masquage et réécriture**.
   Contexte : un contenu lu avec un secret masqué, réécrit par Edit ou
   Write, remplacerait le secret par le marqueur de masquage.
   Options : refuser l'écriture d'un fichier dont la lecture a été masquée ;
   appliquer Edit au contenu réel en ne masquant que l'affichage ; accepter
   et documenter.
   Recommandation : appliquer Edit au contenu réel, et refuser tout texte
   à écrire qui contient le marqueur de masquage (Write comme Edit).
7. **Chemins**.
   Options : chemins absolus de l'hôte acceptés s'ils sont sous le root
   (D5.26) ; chemins relatifs au root ; réponses avec des chemins relatifs
   seulement (D5.12).
   Recommandation : accepter les deux formes en entrée (les harness donnent
   des chemins absolus), répondre toujours en relatif.
8. **Harness visés et installation**.
   Options : Claude Code seul ou interface générique (serveur MCP) ;
   configuration installée par `la-console init`, par une commande à part,
   ou documentée seulement.
   Recommandation : interface générique, démontrée sur Claude Code ;
   commande à part qui écrit la configuration du harness et que l'humain
   lance, pour ne pas mélanger avec `la-console.toml`.
9. **Verrouillage et journal**.
   Recommandation : les nouveaux accès suivent le verrouillage D4.7, le
   même format de réponse et le même journal que `exec`.
10. **Critères de sortie de la phase 7**.
    Proposition : démo d'une session agent qui lit et modifie par Read et
    Edit, avec un Read d'un fichier sensible et un Edit d'une zone
    protégée refusés, et un outil natif désactivé qui ne peut pas être
    utilisé ; sur macOS et Windows ; CI verte ; état des lieux 08.
11. **Lecture de `.git` par les commandes de lecture**.
    Contexte : `git config`, `git remote` et `git reflog` sont refusés,
    mais la configuration et les journaux de références restent lisibles
    sous `.git` par `cat`, `grep`… (voir « Sécurité »). Read, servi par la
    console, hériterait de la même règle.
    Options : A. rendre `.git` illisible pour toutes les commandes sauf
    `git` intégré ; B. classer seulement la configuration (et les journaux)
    comme sensibles dans la liste par défaut ; C. accepter et documenter.
    Recommandation : A, la commande `git` couvrant désormais la lecture du
    dépôt ; à défaut B. À trancher avant la phase 7, puisque Read en
    dépend.
12. **Clôture de la phase 6 et démo Windows**.
    Contexte : D6.18 ne cite que la CI sur Windows ; le cycle de
    `docs/phases/README.md` exige la démo sur Windows et macOS ; la démo
    Windows de la phase 5 est déjà reportée.
    Options : clore sur macOS avec la démo Windows reportée (comme la
    phase 5) ; faire la démo Windows avant la clôture.
    Recommandation : faire au moins une courte démo `git` sur Windows avant
    la phase 7 : la commande ne demande aucun moteur (D6.1), c'est donc la
    première phase où la démo Windows ne dépend pas de Docker.
13. **Messages de refus de `git`** (écarts 4 et 5, message de `:/texte`).
    Recommandation : options refusées en `denied` avec la liste des options
    acceptées de la sous-commande ; message propre à `-c` ; message de
    `:/texte` qui parle de recherche dans les messages. Petite correction
    avant la clôture.
14. **Documentation périmée** (écarts 1, 2, 3, 6).
    Recommandation : corriger avant la clôture de la phase 6.
15. **Reportés**, à reconfirmer : D5.17 (option facultative dans
    `trusted.toml`), Rancher Desktop, Windows avec moteur, nightly, fusion
    de la PR #48 (D5.20), démo de la phase 5 sur Windows ; approbation de
    `trusted.toml` après `819f5a4` (communiquée ou à faire).
