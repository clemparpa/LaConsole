# État des lieux 05 — avant la phase 5

Date : 2026-12-03. Commit de référence : `a41582c` (branche `refondation`,
PR brouillon #48, non fusionnée dans `main`, décision D3.0).

Légende : **vérifié** = lancé ou testé le 2026-12-03 ; **lu** = constaté dans
le code, non exécuté.

Ce document décrit les défauts par leur effet. Il ne donne aucune recette
d'exploitation (dépôt public).

## Résumé

| Objectif | État |
|---|---|
| Explorer un repo sans en sortir ni lire un secret | **Atteint** (phase 1) |
| Lancer les commandes du projet autorisées par l'humain | **Atteint** (phases 2 et 3) |
| Modifier le code sans toucher aux zones protégées | **Atteint** (phase 4) |
| Travailler aussi naturellement qu'avec un shell | Partiel : plusieurs formes usuelles refusées (phase 5) |

**Phase 4 close le 2026-12-03** : tous ses critères de sortie sont vérifiés
(voir `decisions/phase-4.md`).

## Ce qui marche (vérifié)

**Qualité et outillage**

- `cargo fmt --check`, `cargo clippy -D warnings` propres.
- 571 tests verts et 7 ignorés sur macOS en local ; tests réels du
  conteneur verts sur Docker Desktop.
- CI de PR (#48, run `47207145317`, commit `a41582c`) verte, les 7 jobs.

**Écriture** (phase 4) : `>`, `>>`, `2>`, `&>`, `tee`, `sed -i`, `mkdir
[-p]`, `rm [-f]`, `mv`, par un point d'accès unique, atomique et confiné ;
zones protégées refusées par toutes les commandes ; quota par requête ;
`writes = true` pour les commandes `trusted` qui le déclarent, avec
détection et verrouillage ; démo `fmt-fix` sur ce dépôt.

**Formes du shell qui marchent** (essai sur un repo jetable) :

- quotes simples et doubles, mots collés (`"a"'b'c`), espaces conservés
  entre quotes, `\"` entre quotes doubles ;
- `&&`, `|`, `<`, `2>&1`, globs (`cat src/*.txt`) ;
- `grep -rn`, `grep -E 'a|b'`, `head -n 2`, `head -n2`, `wc -l`,
  `ls --all`, `ls -a`.

## Ce qui ne marche pas

### Sécurité

| Sujet | Gravité | |
|---|---|---|
| `http` (désactivé) : le client suit le proxy système (variables `HTTP_PROXY`…), ce qui ferait passer une requête « locale » par un tiers | À corriger avant de réactiver (phase 5 : « proxy ignoré ») | lu |
| Un message d'erreur de glob contient le chemin absolu du repo sur l'hôte | Faible (fuite d'information) | vérifié |
| `la-console install` lance du code tiers avec le réseau et le repo monté | Accepté (D2.6) | lu |
| `COPY` du Dockerfile peut inscrire un fichier sensible dans l'image | Accepté (D2.5) | lu |
| Masquage contournable par transformation : un filet (D1.9) | Accepté | vérifié |
| `writes = true` : une zone créée ou déplacée est détectée, pas empêchée (verrouillage) | Accepté (D4.7) | vérifié |

### Fonctionnel (confort)

| Sujet | Gravité | |
|---|---|---|
| `;` se comporte comme `&&` : arrêt au premier échec, seule la sortie de la dernière commande revient (`echo un ; echo deux` → `deux`) | Gênant | vérifié |
| Deux lexeurs : un maison pour les opérateurs, `shell-words` pour les quotes ; ils divergent | Gênant | lu |
| `'it'\''s'` (quote échappée, forme courante) : « unterminated quote » | Gênant | vérifié |
| `\` hors quotes n'échappe pas (`echo a\ b` → `a\ b`) | Gênant | vérifié |
| `$` refusé même entre quotes simples (`grep -F '$x'`) ; aucune variable n'est jamais déclarée, donc tout `$` est refusé | Gênant | vérifié |
| Glob entre quotes développé quand même (`cat 'src/*.txt'`) ; un nom de fichier avec `[ ]` est illisible, avec un message d'erreur confus | Gênant | vérifié |
| Options usuelles absentes : `ls -l`, `head -5`, `tail -2`, `sort -u`, `cat -n`, `sed -n '2,3p'` | Gênant | vérifié |
| `2>/dev/null` refusé (« chemin absolu hors du root ») | Gênant | vérifié |
| `\|\|` refusé | Gênant | vérifié |
| Absentes : `find`, `pwd`, `git`, `diff` | Gênant | vérifié |
| `grep` sur l'entrée standard préfixe `(stdin):` (`-n` toujours actif) ; `grep -c` donne `(stdin):1` | Faible | vérifié |
| `ls src/*` mélange fichiers et contenus de dossiers sans en-tête | Faible | vérifié |
| BRE (`grep 'a\|b'`) non comprise : dialecte ERE seulement, documenté | Faible | vérifié |
| Option facultative `--opt valeur` impossible à déclarer dans `trusted.toml` (D3.11) | Gênant | vérifié (phase 3) |
| Console bloquée pendant une longue commande `trusted` (D3.6) | Accepté | lu |

### Ménage

| Sujet | |
|---|---|
| 7 tests ignorés « à réactiver en phase 4 » (`commands.rs`, `e2e.rs`) : écriture couverte autrement, `sub` supprimée, `http` encore désactivé | lu |
| `Cargo.toml` déclare `MIT OR Apache-2.0`, aucun fichier `LICENSE` | lu |
| `reqwest` (et sa pile asynchrone) ne sert qu'à `http`, désactivé | lu |
| Fichier de tests `phase2_trusted.rs` couvre aussi les phases 3 et 4 | lu |
| Toutes les autres dépendances sont utilisées | lu |

### Non vérifié (reporté par l'humain)

| Sujet | |
|---|---|
| Rancher Desktop (D2.4) | — |
| Windows avec un moteur : `trusted` et `writes = true` | lu |
| Nightly (mutation, fuzz) : dernier lancement le 2026-12-03 avant la phase 2 | — |
| Outils Read et Edit du harness (D4.2) | — |

## Changements depuis l'état des lieux précédent

Phase 4 en 15 commits sur `refondation` (après `c8f3ef4`, jusqu'à
`a41582c`), décisions et documentation comprises :
modules `protected`, `write`, `commands/files.rs`, `container/writable.rs` ;
`sub` et `FileSink` retirés ; `writes = true`, détection, verrouillage ;
`fmt-fix` dans `trusted.toml` ; `tests/phase4_ecriture.rs` ;
`docs/README.md` à jour.

## CI

- **CI de PR** (#48) sur `a41582c` : verte, les 7 jobs.
- **Nightly** sur `refondation` : lancement manuel du 2026-12-03, avant la
  phase 2 ; non relancée (reporté).
- **Nightly planifiée** : rouge (workflow de `main`) jusqu'à la fusion.

## Écarts entre doc et code

- `docs/README.md` : à jour pour la phase 4.
- `spec/` (12 fichiers), `ROADMAP.md`, `AGENTS.md` : décrivent encore
  `nono`, WSL2 et le format `trusted` v1.
- `help` décrit `http` comme « localhost only in v1 » alors qu'elle est
  indisponible (elle n'est pas listée, la description reste dans le code).

## Conséquences pour la phase 5

1. Décisions de la liste de la phase 5 : sémantique des quotes et des
   variables ; client HTTP et ports ; périmètre de `git` ; Seatbelt.
2. Nouvelles questions révélées par l'essai : sémantique de `;` et de `||` ;
   options usuelles à ajouter ; `2>/dev/null` ; `find`, `pwd` ; globs entre
   quotes.
3. `git` : une commande `trusted` déclarée par l'humain tourne déjà dans le
   conteneur, avec `.git` en lecture seule ; une commande intégrée à la
   console devrait, elle, tenir compte des fichiers sensibles présents dans
   l'historique et dans les diffs.
4. `http` : `no_proxy` obligatoire ; la décision sur les ports fixe aussi
   ce que `http` peut joindre sur l'hôte (les tests dans le conteneur ne
   voient pas l'hôte).
5. Ménage : licence, `spec/`, `ROADMAP.md`, `AGENTS.md`, tests ignorés,
   renommage de `phase2_trusted.rs`.
6. Critère de sortie « session agent complète sur un vrai projet » : projet
   à choisir.
7. Questions reportées : D4.2 (Read et Edit), Rancher Desktop, Windows avec
   moteur, nightly ; fusion de la PR #48 dans `main` quand l'humain le dira (D5.20).
