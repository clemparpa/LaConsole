# État des lieux 01 — départ

Date : 2026-12-02. Commit de référence : `9a32efb` (`main`), identique en code
à la branche `refondation` au moment de la rédaction.

Légende : **vérifié** = lancé ou testé le 2026-12-02 ; **lu** = constaté dans
le code, non exécuté.

Ce document décrit les défauts par leur effet. Il ne donne aucune recette
d'exploitation (dépôt public).

## Résumé

| Objectif | État |
|---|---|
| Explorer un repo sans en sortir ni lire un secret | Bon socle, mais pas atteint : plusieurs fuites de lecture |
| Lancer les commandes du projet autorisées par l'humain | Fonctionne sur macOS **sans aucun confinement** ; absent sur Windows |
| Modifier le code sans toucher aux zones protégées | Possible mais fragile, aucune zone protégée par défaut |

`trusted`, tel qu'il existe, revient à donner un shell complet à l'agent. Il
ne doit pas être activé avec un agent non fiable.

## Ce qui marche (vérifié)

**Qualité et outillage**

- `cargo fmt --check` et `cargo clippy -D warnings` propres.
- 454 tests, tous verts, sur macOS en local.
- CI de PR verte sur `main` (Linux, macOS, Windows), actions épinglées par
  SHA, `cargo deny` et `cargo audit` en place.
- `#![forbid(unsafe_code)]` dans la bibliothèque.

**Protocole et parseur**

- Protocole JSON ligne par ligne, codes `denied` (2), `limit` (3), `fail` (1).
- Opérateurs dangereux refusés (`||`, backticks, sous-shells, affectations).
- Les commandes intégrées ne passent par aucun shell.

**Confinement des chemins**

- Remontée par `..`, chemins absolus hors du `root` : refusés.
- Liens à cibles multiples et périphériques étrangers : refusés.
- Fichiers sensibles déclarés : refusés par `cat`, par `grep` sur un fichier
  nommé, par les globs et par les redirections, y compris avec une casse
  différente du nom réel.

**Commandes**

- Lecture : `cat`, `ls` (`--all`), `head`, `tail`, `wc`, `grep` (avec
  `-r`, `-n`, `-i`, `-v`, `-c`, `--include`…), `json`.
- Filtres de flux : `sort`, `uniq`, `cut`, `tr`, `sed s///` sur un flux.
- Écriture : `echo >` et `>>`, `tee`, `sed -i`, `sub`.
- `http` vers `localhost`.
- `trusted <nom>` exécute une commande du manifeste, et le manifeste modifié
  sur le disque est détecté avant exécution.

**Sorties**

- Masquage des secrets déclarés dans la sortie normale.
- Sorties bornées et marquées comme tronquées.

## Ce qui ne marche pas

### Sécurité

| Sujet | Gravité | |
|---|---|---|
| `trusted` s'exécute sans aucun confinement : la commande lit et écrit hors du `root` | Critique | vérifié |
| L'agent peut modifier les fichiers que lance une commande `trusted` (`package.json`, scripts) et donc exécuter ce qu'il veut | Critique | vérifié |
| L'empreinte du manifeste n'est pas vérifiée sur le contenu réellement chargé | Critique | vérifié |
| `grep` récursif lit les fichiers sensibles | Critique | vérifié |
| Aucun fichier sensible par défaut : sans configuration, `.env` est lisible | Élevée | vérifié |
| Aucune zone protégée en écriture : `.git/config`, hooks git et manifeste modifiables | Élevée | vérifié |
| Course entre la vérification d'un chemin et son ouverture : lecture hors du `root` possible (environ 4 % des essais) | Élevée | vérifié |
| Création d'un fichier sensible avec une autre casse, puis lecture | Moyenne | vérifié |
| Arguments de `trusted` insuffisamment restreints | Élevée | lu et vérifié |
| Des processus lancés par `trusted` survivent à la commande et à la console | Élevée | vérifié |
| Mémoire non bornée dans certains chemins de sortie | Élevée | vérifié |
| Masquage des secrets contournable par transformation, et absent des messages d'erreur | Élevée | vérifié |
| Les globs révèlent l'existence de fichiers hors du `root` | Moyenne | vérifié |
| Un fichier spécial (FIFO) bloque la console ; une entrée non UTF-8 la fait quitter | Moyenne | vérifié |
| `http` suit `HTTP_PROXY` : une requête « locale » peut sortir de la machine | Moyenne | lu |
| Pas de quota d'écriture global par requête (180 Mo écrits en une requête) | Moyenne | vérifié |
| Le parseur et le lexeur peuvent interpréter différemment une même ligne | Moyenne | lu |

### Fonctionnel

| Sujet | Gravité | |
|---|---|---|
| `npm` introuvable : le PATH fixe ignore Homebrew, nvm, volta | Bloquant | vérifié |
| Plus d'environ 64 Ko sur stderr : blocage jusqu'au timeout | Bloquant | vérifié |
| `trusted x \| grep` ne renvoie rien quand la commande échoue | Bloquant | vérifié |
| `trusted` refusé sur Windows (pas de shell) | Bloquant | lu |
| `sub` et `sed -i` vident le fichier en cas d'échec | Élevée | vérifié |
| Quotes simples non respectées (`'foo$'`, backticks, `'a*'` développé) | Gênant | vérifié |
| `a; b` et `a && b` ne renvoient que la sortie de `b` | Gênant | vérifié |
| Fichiers à liens multiples refusés : `node_modules` sous pnpm illisible | Gênant | vérifié |
| Un fichier de plus de 1 Mio fait échouer tout le `grep` récursif | Gênant | lu |
| Pas de `mkdir`, `rm`, `mv`, `find`, `pwd` ; `echo >` ne crée pas les dossiers | Gênant | vérifié |
| Options usuelles absentes (`ls -l`, `head -5`, `sort -n`, `sed -n`) | Faible | vérifié |
| Variables `$VAR` toujours vides | Faible | lu |
| `#` traité comme un commentaire en début de mot | Faible | vérifié |

## Changements depuis l'état des lieux précédent

État des lieux précédent : `docs/etat-des-lieux-2026-11-24.md` (commit
`7e54af4`). Depuis : manifeste `trusted.toml` et retrait des `ulimit`,
`platform.rs`, Windows compilé en mode refus, plan `nono` (PR #46).

Décisions du 2026-12-02 qui changent la direction :

- mode automatique, donc confinement obligatoire pour `trusted` ;
- confinement par **conteneur** (Docker ou Podman) au lieu de `nono` et WSL2 ;
- reconstruction par phases (`docs/phases/README.md`).

## CI

- **CI de PR** : verte sur `main` (dernier run le 2026-11-27).
- **Nightly** : rouge tous les jours depuis le 15 novembre. Deux causes : la
  cible de fuzz vérifie une règle devenue fausse depuis la PR #30, et le job
  de tests de mutation est interrompu par l'arrêt du runner.
- **PR #47** (`nono`), brouillon : CI rouge sur macOS et Windows.
- `main` **non protégée**. Pas de fichier `LICENSE`. 36 branches distantes.

## Écarts entre doc et code

- `docs/README.md`, `spec/platforms.md`, `spec/sandbox-backend.md` :
  décrivent `nono` et WSL2, abandonnés.
- `ROADMAP.md` : ordre remplacé par `docs/phases/README.md`.
- La doc annonce une CI (couverture, fuzz à chaque PR) qui n'existe pas.
- Champs `mem_bytes`, `cpus`, `max_write_bytes`, `network` du manifeste :
  documentés mais toujours refusés.
- Environ 1 950 lignes de docs, en partie contradictoires.

## Conséquences pour la phase 1

La phase 1 livre une console **en lecture seule**. Elle doit :

1. désactiver `trusted`, toute écriture et `http` ;
2. corriger les fuites de lecture : `grep` récursif, absence de liste par
   défaut, course sur les chemins, casse, globs hors du `root`, masquage dans
   les erreurs ;
3. corriger la robustesse en lecture : FIFO, entrée non UTF-8, gros fichiers
   dans `grep`, liens multiples (`node_modules` sous pnpm) ;
4. traiter les noms réservés Windows ;
5. remettre le nightly au vert.

Questions à trancher avant d'implémenter : voir `docs/phases/README.md`,
phase 1. Elles seront détaillées dans `docs/phases/decisions/phase-1.md`.
