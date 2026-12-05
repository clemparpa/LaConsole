# Décisions — phase 4 (Modifier)

Référence : [état des lieux 04](../etat-des-lieux/04-avant-phase-4.md),
[spec des phases](../README.md#phase-4--modifier).

Statut : décisions tranchées et implémentées le 2026-12-03. **Phase close
le 2026-12-03** (voir « Vérifications avant la clôture » à la fin du
document).

| # | Sujet | Statut |
|---|---|---|
| D4.0 | Branche de travail | ✅ tranchée |
| D4.1 | Forme de l'écriture | ✅ tranchée |
| D4.2 | Outils Read et Edit du harness | ✅ tranchée (reportée) |
| D4.3 | `rm` en mode automatique | ✅ tranchée |
| D4.4 | Zones protégées par défaut | ✅ tranchée |
| D4.5 | Sort de `sub` | ✅ tranchée |
| D4.6 | Quota d'écriture | ✅ tranchée |
| D4.7 | Repo dans le conteneur de `trusted` | ✅ tranchée |
| D4.8 | Démo Windows | ✅ tranchée |
| D4.9 | Code d'écriture hérité | ✅ tranchée |

## D4.0 — Branche de travail

- **Décision (2026-12-03)** : la phase 4 continue sur `refondation`, sans
  fusion dans `main`.

## D4.1 — Forme de l'écriture

- **Options** : A. une opération JSON dédiée ; B. des commandes de style
  shell ; C. les deux.
- **Décision (2026-12-03)** : B. La console ne gère que le bash : les
  écritures passent par des commandes de style shell dans `exec`
  (`sed -i`, redirections `>` et `>>`, `tee`, `mkdir`, `mv`, `rm`).
  L'écriture d'un contenu complet relève des outils du harness (D4.2).

## D4.2 — Outils Read et Edit du harness

- **Contexte** : le harness aura des outils Read et Edit, comme Claude Code.
  S'ils touchent le disque directement, ils contournent les fichiers
  sensibles, les zones protégées et le confinement des liens.
- **Décision (2026-12-03)** : ces outils passeront par des opérations de la
  console, pour que les mêmes règles s'appliquent partout. Elles sont
  **reportées à une phase dédiée**, où chaque outil sera discuté en détail.
  En phase 4, le critère « aucune écriture sur une zone protégée
  n'aboutit » porte sur les commandes de la console.

## D4.3 — `rm` en mode automatique

- **Options** : A. suppression réelle ; B. corbeille hors du repo ;
  C. interdite.
- **Décision (2026-12-03)** : A, fichiers seuls. Pas de `-r` : un dossier
  ne se supprime que s'il est vide. Les zones protégées sont refusées. Pour
  les fichiers suivis, git sert de filet.

## D4.4 — Zones protégées par défaut

- **Décision (2026-12-03)** : sont protégés en écriture par défaut :
  - `.git/` ;
  - la configuration de la console : `la-console.toml` et `trusted.toml` (à
    la racine), et le dossier `.la-console/` (`Dockerfile`) ;
  - les motifs de `[sensitive_files]`, déjà illisibles ;
  - les lockfiles déclarés dans `[container] lockfiles`.

  L'humain ajoute ses propres zones dans `la-console.toml`.
- **Correction (2026-12-03)** : la question posée plaçait `la-console.toml`
  et `trusted.toml` dans `.la-console/` ; ils sont à la racine. L'intention
  (protéger la configuration de la console) couvre les trois.

## D4.5 — Sort de `sub`

- **Décision (2026-12-03)** : `sub` est supprimé. `sed -i` est la seule
  façon de remplacer dans un fichier.

## D4.6 — Quota d'écriture

- **Décision (2026-12-03)** : 16 Mio au total par requête, tous fichiers
  confondus, réglable dans `la-console.toml`.

## D4.7 — Repo dans le conteneur de `trusted`

- **Options** : A. repo toujours en lecture seule ; B. repo inscriptible
  pour les commandes qui le déclarent.
- **Décision (2026-12-03)** : B. Une commande marquée `writes = true` dans
  `trusted.toml` reçoit le repo en écriture, avec les zones protégées
  remontées en lecture seule par-dessus. Sans cette marque, le repo reste
  en lecture seule.
- **Points à traiter à l'implémentation** : les zones protégées qui
  n'existent pas encore au lancement, les liens durs vers une zone
  protégée, et les lockfiles réécrits par la commande (refus de `trusted`
  jusqu'au prochain `install`).
- **Précision (2026-12-03)** : le montage ne peut pas empêcher une commande
  `writes = true` de **créer** une zone absente (un nouveau `.env.local`)
  ni de **déplacer** une zone en renommant un dossier parent. Options
  présentées : copie du repo puis application par la console ; montage et
  détection ; report. **Choix : montage et détection.**
  - Zones protégées existantes remontées en lecture seule avec leur
    contenu ; fichiers sensibles toujours recouverts par le vide.
  - Avant la commande : refus si un fichier du repo partage son contenu
    (lien dur) avec une zone protégée ou sensible. Les nouveaux liens durs
    sont impossibles (le système refuse un lien d'un montage à l'autre).
  - Avant et après : zones protégées et sensibles relevées ; une zone
    créée, déplacée ou remplacée donne un refus qui le dit. La console ne
    peut pas annuler : **exception au critère de sortie**, limitée aux
    commandes que l'humain a marquées `writes = true`.
  - **Verrouillage (2026-12-03, décision de l'humain)** : après un tel
    refus, la console refuse toute requête, lecture comprise, jusqu'à ce
    que l'humain la relance. Motif : une zone déplacée hors d'un motif
    ancré (`/config/prod/`, `web/pnpm-lock.yaml`) ne serait plus protégée
    aux requêtes suivantes ; un `.git` créé dans un sous-dossier peut faire
    exécuter du code à git ou à l'éditeur.
  - Les écritures de la commande ne comptent pas dans le quota de la
    requête (elles sont bornées par le délai et les limites du conteneur).
  - Windows : même code, identités et liens lus par
    `GetFileInformationByHandle` ; d'abord refusé, puis branché à la
    demande de l'humain (2026-12-03), non vérifié avec un moteur.
  - Un lockfile est une zone protégée : la commande ne peut pas le
    réécrire.

## D4.8 — Démo Windows

- **Décision (2026-12-03)** : dans la CI Windows, sans moteur. La lecture
  et l'écriture y sont vérifiées de bout en bout. La boucle complète, avec
  la relance du test rouge par `trusted`, se fait sur macOS.

## D4.9 — Code d'écriture hérité

- **Décision (2026-12-03)** : le code hérité (`FileSink`, `sed -i`, `tee`,
  redirections) est repris, pas réactivé tel quel (état des lieux 04) :
  - écriture atomique : fichier temporaire, puis renommage ;
  - ouverture confinée, comme pour la lecture ;
  - contrôle des zones protégées avant toute écriture.

## Implémentation (2026-12-03)

Commits sur `refondation`, chacun testé (fmt, clippy, tests du workspace ;
tests réels du conteneur sur Docker Desktop pour D4.7 et D4.8) :

| Décision | Commit | Contenu |
|---|---|---|
| D4.5, D4.4 | `6a01eb9` | `sub` supprimé ; D4.4 précisée |
| D4.4 | `f5a4d8a` | module `protected`, `[protected_files]` |
| D4.9 | `c67a57a` | module `write` : point d'accès unique, atomique, confiné |
| D4.6, D4.9 | `7847215` | redirections, `sed -i`, `tee` par `write` ; quota par requête, `[write_limits]` ; `FileSink` retiré |
| D4.1 | `7916583` | écriture disponible pour l'agent, `help` « writing files » |
| D4.3 | `f6ad760` | `mkdir`, `mv`, `rm` ; `Resolver::resolve_entry` |
| D4.7 | `0e25d59` | `writes = true` : montage et détection |
| D4.8 | `b16e0fb` | démo de sortie (sans moteur, et avec moteur) |
| D4.7 | `34614fe` | `writes = true` sous Windows (`platform::link_info`) |
| — | `637d5bf` | `trusted.toml` : commande `fmt-fix` (`writes = true`) |
| D4.7 | `ad61db6` | verrouillage de la console après une zone touchée |
| D4.7 | `a41582c` | identité d'une zone : type et `ctime`, en plus de l'inode |

### Constats de l'implémentation

- **Fichiers sensibles** : contrôlés par l'écrivain lui-même, en plus des
  zones de `Protected`, pour qu'aucune construction du contexte ne puisse
  les oublier.
- **Quota** : un seul quota par requête ; la borne par fichier (1 Mio) a
  disparu. `>>` ne compte que les octets ajoutés.
- **Liens** : `>`, `>>`, `sed -i` et `tee` écrivent la cible d'un lien
  (comme un shell) ; `rm` et `mv` agissent sur le lien lui-même. Un fichier
  à liens multiples est refusé en écriture, accepté par `rm` et `mv` (son
  contenu ne change pas).
- **Redirections** : la cible est contrôlée avant de lancer la commande,
  écrite après. `2>>` et `&>>` restent non pris en charge (parseur).
- **`trusted … > fichier`** reste refusé (D3.3 : seule `2>&1`).
- **`writes = true`** : une zone protégée qui est un lien n'est pas
  remontée (le moteur suivrait sa cible sur l'hôte) ; elle est surveillée.
  Six parcours du repo par lancement (zones protégées et sensibles avant
  et après, liens durs, recouvrement des sensibles) : à regrouper si un
  gros repo le rend lent.
- **Windows** : l'écriture est vérifiée par les tests de la CI (sans
  moteur) ; `writes = true` branché (liens durs et identités par
  `platform::link_info`), à tester avec un moteur.
- **Identité d'une zone** : l'inode seul ne suffit pas, Linux réutilise
  aussitôt le numéro d'un fichier supprimé (vu dans la CI Ubuntu). S'y
  ajoutent le type et, sous Unix, la `ctime` des fichiers et des liens ; pas
  celle des dossiers, que Docker Desktop change en les montant.
- **Ce dépôt** : `fmt-fix` (`writes = true`) ajouté à `trusted.toml` et
  approuvé par l'humain.

### Démo de sortie

- **Sans moteur** (`phase4_ecriture.rs`, macOS en local, Linux et Windows
  dans la CI) : `grep` trouve le bug, `cat` le lit, `sed -i` le corrige,
  `grep -F` vérifie.
- **Avec moteur** (`phase2_trusted.rs`, Docker Desktop sur macOS, CI
  Linux) : `trusted test` rouge (`kind: exit`), lecture, `sed -i`,
  `trusted test` vert.
- **Zones protégées** : par toutes les commandes d'écriture (`>`, `>>`,
  `2>`, `&>`, `tee`, `sed -i`, `rm`, `mv`, `mkdir`), y compris en
  majuscules et dans une suite `&&` : refus, fichiers intacts.
- **`writes = true` sur ce dépôt (2026-12-03, macOS, Docker Desktop)** :
  `fmt-fix` ajouté à `trusted.toml` (avec `phase4_ecriture` dans
  `test-suite`), approuvé par `la-console approve` à la demande de
  l'humain. Par le protocole : `sed -i` désformate `protected.rs` ;
  `trusted fmt` → `kind: exit` avec le diff ; `trusted fmt-fix` → ok ;
  `trusted fmt` → ok ; fichier identique au commit, aucune zone touchée.

### Vérifications avant la clôture (2026-12-03)

- CI de PR (#48, run `47207145317`, commit `a41582c`) verte : fmt, clippy,
  deny + audit, tests sur Linux, macOS et Windows, job `container`. Le job
  macOS a été relancé une fois (aucune machine GitHub disponible, sans
  rapport avec le code).
- En local (macOS) : 571 tests verts, 7 ignorés ; tests réels du conteneur
  verts sur Docker Desktop.
- Critères de sortie : correction d'un test rouge de bout en bout sur macOS
  (avec moteur) et dans la CI Windows (sans moteur, D4.8) ; aucune
  écriture sur une zone protégée n'aboutit, par aucune commande de la
  console. Exception bornée : une commande `writes = true` peut créer ou
  déplacer une zone ; c'est détecté, et la console se verrouille.
- Test instable connu : `container_stops_by_itself_when_the_console_is_killed`
  échoue parfois en local sous forte charge (délai), passe seul et en CI.
- **Reporté par l'humain** : nightly (mutation), Rancher Desktop, tests
  Windows avec un moteur, outils Read et Edit du harness (D4.2).
- État des lieux suivant : `docs/phases/etat-des-lieux/05-avant-phase-5.md`.
