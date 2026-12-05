# État des lieux 04 — avant la phase 4

Date : 2026-12-03. Commit de référence : `c8f3ef4` (branche `refondation`,
PR brouillon #48, non fusionnée dans `main`, décision D3.0).

Légende : **vérifié** = lancé ou testé le 2026-12-03 ; **lu** = constaté dans
le code, non exécuté.

Ce document décrit les défauts par leur effet. Il ne donne aucune recette
d'exploitation (dépôt public).

## Résumé

| Objectif | État |
|---|---|
| Explorer un repo sans en sortir ni lire un secret | **Atteint** (phase 1), inchangé |
| Lancer les commandes du projet autorisées par l'humain | **Atteint** (phases 2 et 3) |
| Modifier le code sans toucher aux zones protégées | Désactivé (phase 4) |

**Phase 3 close le 2026-12-03** : tous ses critères de sortie sont vérifiés.

## Ce qui marche (vérifié)

**Qualité et outillage**

- `cargo fmt --check`, `cargo clippy -D warnings` propres.
- 544 tests verts et 7 ignorés sur macOS en local (le tri du code v1 a
  retiré les tests v1 ignorés) ; les 18 tests réels du conteneur
  (`phase2_trusted`, `LA_CONSOLE_DOCKER_TESTS=1`) verts sur Docker Desktop.
- CI de PR (#48, run `47153281723`, commit `c8f3ef4`) verte : fmt, clippy,
  deny + audit, tests sur Linux, macOS et Windows, job `container` dont le
  journal confirme que les 18 tests du conteneur ont tourné, démo pnpm
  comprise.

**Les commandes du projet** (décisions D3.0 à D3.11)

- Démo sur ce dépôt (macOS, Docker Desktop), après `approve` et `install`
  par l'humain : `trusted build`, `trusted lint`, `trusted fmt`,
  `trusted test`, `trusted test-suite --suite phase1_demo`, puis
  `trusted fmt && trusted lint && trusted build && trusted test` : ok ;
  `trusted test 2>&1 | grep -c 'test result: ok'` : 18.
- Démo pnpm (`examples/pnpm-demo`, test `pnpm_demo_end_to_end`, local et
  CI) : approbation, refus avant installation, installation, tests complets
  et d'un seul fichier, échec en pipe (`kind: "exit"`), refus après
  changement de `pnpm-lock.yaml`, `node_modules` vide sur l'hôte.
- Manifeste à plusieurs commandes, aux noms libres ; arguments typés
  (`path`, `choice`, `int`, `flag`) contrôlés avant le moteur ; `help
  trusted` donne syntaxe et descriptions.
- `trusted` en tête de pipe (sortie jusqu'à 16 Mio dans le pipe : `grep`
  trouve une ligne au milieu de 6 Mio), `2>&1`, `&&`, `;` ; un échec en tête
  laisse le pipe continuer et la réponse prend son code.
- Lockfiles déclarés : `trusted` refusé avec le message qui demande
  `la-console install`, jusqu'à la prochaine installation réussie.
- Console tuée net pendant une commande : le conteneur s'arrête seul
  (délai + 30 s, `timeout` copié dans l'image) ; `approve` refuse un
  Dockerfile sans cette copie.
- `approve` supprime les anciennes images du repo ; `clean --images`.
- Loopback interne au conteneur : un serveur sur `localhost` est joint,
  l'extérieur reste coupé.
- Code v1 (`trusted.rs`, shell de l'hôte) retiré.

## Ce qui ne marche pas

### Sécurité

| Sujet | Gravité | |
|---|---|---|
| `la-console install` lance du code tiers **avec** le réseau et le repo monté : ce code peut lire le code du repo (hors fichiers sensibles) et l'envoyer au dehors | Accepté (D2.6 : lancé par l'humain) | lu |
| Construction de l'image avec le repo comme contexte : un `COPY` du Dockerfile peut inscrire un fichier sensible dans l'image | Accepté (D2.5, responsabilité de l'humain) | lu |
| Un lien dur vers un fichier sensible, sous un autre nom, n'est pas recouvert dans le conteneur | Faible (même règle qu'en phase 1) | lu |
| Place disque des volumes non bornée | Accepté (D3.7) | lu |
| Masquage contournable par transformation : un filet, pas une garantie (D1.9) | Accepté | vérifié |
| Code d'écriture hérité (désactivé) : ouverture par chemin après la vérification, sans la protection contre un chemin modifié entre les deux qu'a la lecture, et fichier vidé avant d'être réécrit | À reprendre (phase 4) | lu |

### Fonctionnel

| Sujet | Gravité | |
|---|---|---|
| Aucune écriture : l'agent ne peut pas corriger un fichier | Bloquant pour la phase 4 | vérifié |
| Option facultative `--opt valeur` impossible à déclarer (D3.11) ; contournement par une commande à argument obligatoire | Gênant | vérifié |
| `;` se comporte comme `&&`, seule la sortie de la dernière commande lancée revient (phase 1) | Gênant | lu |
| Console bloquée pendant une longue commande `trusted` (D3.6) | Accepté | lu |
| Glob refusé dans un argument, même entre quotes : un nom de fichier qui contient `*?[{` ne peut pas être passé en `path` | Faible | vérifié |
| Installeurs qui écrivent à la racine du projet : échec (lecture seule) ; pnpm demande `--store-dir` | Faible, documenté | vérifié |
| Image officielle sans clippy ni rustfmt : à ajouter au Dockerfile par l'humain | Faible, documenté | vérifié |
| La console crée le point de montage d'un volume absent ; `chown` exigé dans l'image | Faible (inchangé) | lu |
| Défauts de la phase 1 : `$` refusé entre quotes simples, options usuelles absentes (`ls -l`, `head -5`…), pas de `find` ni `pwd` | Gênant à faible | lu |

### Non vérifié

| Sujet | |
|---|---|
| **Rancher Desktop** en mode « dockerd (moby) » (D2.4), jamais essayé | — |
| Windows avec un moteur Linux : la CI Windows ne lance que les tests sans moteur (D2.14) | lu |
| Score de mutation de `container/` et `commands/trusted.rs` : nightly non relancée | — |

Ces trois points sont reportés par l'utilisateur.

## Changements depuis l'état des lieux précédent

Toutes les décisions de `docs/phases/decisions/phase-3.md` sont
implémentées, en 10 commits sur `refondation` (`50257ec` à `c8f3ef4`) :
nouveaux modules `container/arguments.rs`, `container/lockfiles.rs`,
`commands/trusted.rs` ; `trusted` passe par le moteur d'exécution de la
console ; `trusted.toml` de ce dépôt avec `build`, `lint`, `fmt`, `test`,
`test-suite` et `Cargo.lock` ; Dockerfile avec clippy, rustfmt et `timeout` ;
`examples/pnpm-demo` ; documentation (`docs/README.md`).

## CI

- **CI de PR** (#48) sur `c8f3ef4` : verte, les 7 jobs.
- **Nightly** sur `refondation` : dernier lancement manuel avant la phase 2.
- **Nightly planifiée** : rouge (workflow de `main`), jusqu'à la fusion.
- `main` non protégée, pas de fichier `LICENSE` : reportés.

## Écarts entre doc et code

- `docs/README.md` : à jour pour la phase 3.
- `spec/` (`platforms.md`, `security.md`…), `ROADMAP.md`, `AGENTS.md` :
  décrivent encore `nono`, WSL2 et le format `trusted` v1.
- Le fichier de tests du conteneur s'appelle encore `phase2_trusted.rs` alors
  qu'il couvre aussi la phase 3.

## Conséquences pour la phase 4

1. Décisions de la liste de la phase 4 à trancher : forme de l'écriture
   (opération JSON, commandes de style shell, ou les deux) ; `rm` ; zones
   protégées par défaut ; sort de `sub` ; valeur du quota.
2. Le code d'écriture hérité (`FileSink`, `sed -i`, `sub`, `tee`,
   redirections) est à reprendre, pas à réactiver tel quel : écriture
   atomique (critère de la phase), ouverture confinée comme pour la lecture,
   contrôle des zones protégées.
3. Zones protégées « appliquées par la console et par le conteneur » : dans
   le conteneur, le repo est aujourd'hui entièrement en lecture seule ; la
   phase 4 décide si cela reste ainsi (les commandes `trusted` n'écrivent
   que dans les volumes) ou si une partie du repo devient inscriptible.
4. Liens avec la phase 3 : un fichier écrit par l'agent dans un lockfile
   déclenche le refus de `trusted` (comportement voulu) ; `trusted.toml`,
   `.la-console/` et `la-console.toml` sont des candidats évidents aux zones
   protégées (l'empreinte approuvée protège déjà les deux premiers).
5. Critère de sortie sur Windows (démo de correction d'un test rouge) : la
   démo Windows de la phase 2 est reportée (D2.14) ; à décider si la démo
   Windows de la phase 4 se fait sans moteur (écriture seule) ou avec.
6. Questions reportées : option facultative `--opt valeur`, `;` qui se
   comporte comme `&&`, Rancher Desktop, nightly.
