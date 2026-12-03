# Décisions — phase 4 (Modifier)

Référence : [état des lieux 04](../etat-des-lieux/04-avant-phase-4.md),
[spec des phases](../README.md#phase-4--modifier).

Statut : décisions tranchées le 2026-12-03, implémentation à venir.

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
  - Les écritures de la commande ne comptent pas dans le quota de la
    requête (elles sont bornées par le délai et les limites du conteneur).
  - Hors Unix, `writes = true` est refusé (non vérifié sous Windows).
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
