# État des lieux 03 — avant la phase 3

Date : 2026-12-03. Commit de référence : `2403476` (branche `refondation`,
PR brouillon #48, non fusionnée dans `main`, décision D2.0).

Légende : **vérifié** = lancé ou testé le 2026-12-03 ; **lu** = constaté dans
le code, non exécuté.

Ce document décrit les défauts par leur effet. Il ne donne aucune recette
d'exploitation (dépôt public).

## Résumé

| Objectif | État |
|---|---|
| Explorer un repo sans en sortir ni lire un secret | **Atteint** (phase 1), inchangé |
| Lancer les commandes du projet autorisées par l'humain | **Partiel** : la seule commande `test`, dans un conteneur (phase 2) |
| Modifier le code sans toucher aux zones protégées | Désactivé (phase 4) |

**Phase 2 close le 2026-12-03** : tous ses critères de sortie sont vérifiés
(démo Windows reportée par D2.14).

## Ce qui marche (vérifié)

**Qualité et outillage**

- `cargo fmt --check`, `cargo clippy -D warnings` propres.
- 551 tests verts et 17 ignorés sur macOS en local ; les 10 tests réels du
  conteneur (`phase2_trusted`, `LA_CONSOLE_DOCKER_TESTS=1`) verts sur Docker
  Desktop.
- CI de PR (#48, run `47131839242`, commit `2403476`) verte : fmt, clippy,
  deny + audit, tests sur Linux, macOS et Windows, et nouveau job
  `container (ubuntu-latest, docker)` dont le journal confirme que les
  10 tests du conteneur ont tourné (pas sautés).

**`trusted test` dans un conteneur** (décisions D2.1 à D2.14)

- Démo sur ce dépôt, sur macOS (Docker Desktop), après approbation par
  l'humain : `trusted test` lance `cargo test --workspace` dans le
  conteneur ; succès (`ok`, code 0, 18 suites vertes, 11 s avec le volume
  `target` rempli) puis échec avec un test cassé exprès (`ok: false`,
  code 101, `kind: "exit"`, message du test dans la réponse).
- Manifeste `trusted.toml` v2 et `.la-console/Dockerfile` lus **une seule
  fois** au démarrage ; refus si leur empreinte n'est pas approuvée, avec la
  commande à lancer ; l'approbation est stockée hors du repo.
- `la-console approve`, `install`, `clean` : absentes du protocole, l'agent
  ne peut pas les lancer.
- Script de test piégé (critère de sortie) : dans le conteneur, il ne voit
  aucun fichier de l'hôte hors du repo, lit `.env` et `.aws/` vides, ne peut
  écrire ni dans `.git/`, ni dans `la-console.toml`, `trusted.toml`, le
  Dockerfile, le repo ou l'image ; pas de réseau, pas de root, aucune
  capacité, `no-new-privileges`, pas de socket du moteur, aucune variable de
  l'hôte. Contrôle du piège lui-même : dans un conteneur ordinaire, il
  signale 14 fuites.
- Sans moteur : `denied` avec un message qui cite Docker Desktop et le mode
  « dockerd (moby) » de Rancher Desktop, sur les 3 systèmes (CI).
- `trusted` en pipe, avec redirection, `;`, `&&` ou un argument : `denied`.
- Délai dépassé : `limit`, conteneur supprimé ; sortie longue : début
  (20 %) et fin (80 %) gardés, nombre d'octets coupés indiqué ; conteneurs
  d'une console morte supprimés au démarrage suivant.
- Masquage des secrets appliqué à la sortie des commandes.

**Mutants des gardes de pipe** (`pipe_has_stream_forbidden`,
`pipe_has_misplaced_trusted`) : couverts par des tests de chaque branche
(**lu** : non remesuré par `cargo mutants`, voir CI).

## Ce qui ne marche pas

### Sécurité

| Sujet | Gravité | |
|---|---|---|
| `la-console install` lance du code tiers **avec** le réseau et le repo monté : ce code peut lire le code du repo (hors fichiers sensibles) et l'envoyer au dehors | Accepté (D2.6 : lancé par l'humain) | lu |
| Construction de l'image avec le repo comme contexte : un `COPY` du Dockerfile peut inscrire un fichier sensible dans l'image | Accepté (D2.5, responsabilité de l'humain) | lu |
| Un lien dur vers un fichier sensible, sous un autre nom, n'est pas recouvert | Faible (même règle qu'en phase 1, liens multiples lisibles) | lu |
| Place disque des volumes non bornée : une commande de test peut remplir le disque du moteur | Moyen | lu |
| Masquage contournable par transformation : un filet, pas une garantie (D1.9) | Accepté | vérifié |

### Fonctionnel

| Sujet | Gravité | |
|---|---|---|
| Une seule commande (`test`), sans argument : pas de `build`, `lint`, ni de test d'un seul fichier | Bloquant pour la phase 3 | vérifié |
| La console est bloquée pendant `trusted test` (une requête à la fois) : l'agent ne peut rien faire d'autre pendant un long test | Gênant | lu |
| `help` ne liste ni `trusted` ni les commandes du manifeste | Gênant | vérifié |
| Les dépendances ne sont réinstallées que par `la-console install` (humain) | Prévu (phase 3) | vérifié |
| `clean` ne supprime pas les images : chaque approbation en laisse une | Faible | vérifié |
| Console tuée net pendant une commande : le conteneur tourne jusqu'à la fin de sa commande, supprimé au démarrage suivant | Faible | lu |
| La console crée elle-même le point de montage d'un volume absent du repo (dossier vide) | Faible (phase 4, zones protégées) | vérifié |
| La préparation des volumes exige `chown` dans l'image | Faible | lu |
| Défauts de la phase 1 inchangés : `a; b` ne rend que la sortie de `b`, `$` refusé entre quotes simples, options usuelles absentes (`ls -l`, `head -5`…), pas de `find` ni `pwd` | Gênant à faible | lu |

### Non vérifié

| Sujet | |
|---|---|
| **Rancher Desktop** en mode « dockerd (moby) » : visé par D2.4 (« les deux doivent marcher »), jamais essayé | lu |
| Windows avec un moteur Linux (démo reportée, D2.14) ; la CI Windows ne lance que les tests sans moteur | lu |
| Score de mutation du nouveau code (`container/`) : la nightly n'a pas tourné depuis la phase 2 | — |
| Projet d'une autre chaîne d'outils (Node, Python) dans le conteneur | — |

## Changements depuis l'état des lieux précédent

Toutes les décisions de `docs/phases/decisions/phase-2.md` (D2.0 à D2.14)
sont implémentées, en 14 commits sur `refondation` :

- module `container` (le code v1 `trusted.rs` reste intact et
  inaccessible, D2.13) : manifeste v2, approbation, moteur `docker`,
  arguments `docker run`, session, commandes de l'humain ;
- `[container_limits]` dans `la-console.toml`, écrit par `init` ;
- `kind = "exit"` dans le protocole ;
- `trusted.toml` et `.la-console/Dockerfile` de ce dépôt (dogfooding),
  approuvés sur la machine de l'utilisateur ;
- job CI `container` sur Linux ; documentation à jour (`docs/README.md`),
  `spec/sandbox-backend.md` marqué remplacé.

## CI

- **CI de PR** (#48) sur `2403476` : verte, les 7 jobs.
- **Nightly** sur `refondation` : dernier lancement manuel avant la phase 2
  (vert). À relancer pour mesurer la mutation du code `container/`.
- **Nightly planifiée** : rouge (workflow de `main`), jusqu'à la fusion de
  `refondation` (décision du 2026-12-03).
- `main` non protégée, pas de fichier `LICENSE` : reportés par l'utilisateur.

## Écarts entre doc et code

- `docs/README.md` : à jour pour la phase 2.
- `spec/` (`platforms.md`, `security.md`…), `ROADMAP.md`, `AGENTS.md` :
  décrivent encore `nono`, WSL2 et le format `trusted` v1. À reprendre au fil
  des phases.
- `docs/phases/README.md`, phase 3 : plusieurs « décisions à trancher » sont
  déjà tranchées par la phase 2 (voir ci-dessous).

## Conséquences pour la phase 3

1. Décisions de la liste de la phase 3 **déjà tranchées** en phase 2, à
   confirmer ou à rouvrir explicitement :
   - valeurs par défaut des limites : D2.10 (`la-console.toml`) ;
   - image par repo : D2.5 (image de base + Dockerfile du repo approuvé) ;
   - réseau pendant l'installation : D2.6 (avec réseau, lancée par
     l'humain) ; **à rouvrir** si la réinstallation devient automatique sur
     changement de lockfile.
2. Décisions **à trancher** : types d'arguments et validation ; sémantique de
   `trusted … | …` quand la commande échoue ; réseau `loopback` et où tourne
   une API locale ; déclenchement et réseau de la réinstallation
   automatique ; tri du code v1 (`trusted.rs` : `flags`, contrôle des
   chemins, validation des noms, D2.13).
3. Limites connues de la phase 2 (`phase-2.md`) à placer : disque des
   volumes, images accumulées, `help`, console tuée net, point de montage,
   `chown`.
4. Questions nouvelles relevées ici : console bloquée pendant une longue
   commande ; essai de Rancher Desktop ; relance de la nightly pour la
   mutation.
5. Démo de sortie sur un projet d'une autre chaîne d'outils : choisir le
   projet (Node ou Python).
