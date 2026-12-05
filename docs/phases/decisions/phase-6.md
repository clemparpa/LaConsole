# Décisions — phase 6 (Git en lecture)

Référence : [état des lieux 06](../etat-des-lieux/06-avant-phase-6.md),
[spec des phases](../README.md#phase-6--git-en-lecture).

Statut : décisions de cadrage tranchées le 2026-12-05 (D6.1 à D6.5),
avant l'arbitrage détaillé de la phase. Les décisions détaillées (D6.6 et
suivantes) restent à trancher.

L'état des lieux 06 a été rédigé pour une phase 6 « Outils du harness » ;
le code qu'il décrit est celui qui ouvre cette phase. Ses questions sur
Read et Edit passent à la phase 7. Un complément sur git (ce que font
aujourd'hui `trusted git-*`, leurs limites) est à ajouter avant
l'arbitrage détaillé.

| # | Sujet | Statut |
|---|---|---|
| D6.1 | Moteur des commandes git | ✅ tranchée |
| D6.2 | Ordre des phases suivantes | ✅ tranchée |
| D6.3 | Code arbitraire de l'agent (sondes) : base | ✅ tranchée (à détailler en phase 8) |
| D6.4 | WebAssembly | ✅ tranchée (gardée en tête) |
| D6.5 | Commandes intégrées dans le conteneur | ✅ tranchée |

## D6.1 — Moteur des commandes git

- **Contexte** : lire git passe aujourd'hui par `trusted git-status`,
  `git-log`, `git-diff`, `git-show`, à déclarer dans `trusted.toml` et à
  faire approuver, avec un moteur de conteneurs. Le binaire `git` peut
  lancer d'autres programmes selon la configuration du dépôt (moniteur de
  fichiers, diff externe, filtres de conversion), et lit l'historique des
  fichiers sensibles.
- **Options** : A. bibliothèque `gix` (gitoxide) dans la console ; B. `git`
  de l'hôte avec une liste fermée de sous-commandes et une configuration
  neutralisée ; C. `git` dans le conteneur, intégré sans `trusted.toml`.
- **Décision (2026-12-05)** : A. Les commandes git sont intégrées à la
  console et tournent dans son processus, hors du conteneur, comme `cat`
  ou `grep` :
  - aucun processus lancé : rien de la configuration du dépôt ne peut
    exécuter un programme ;
  - chaque fichier d'une sortie passe par la console : fichiers sensibles
    omis (y compris dans l'historique), masquage, borne de sortie ;
  - aucun moteur requis, Windows compris.
- **Motif** : même modèle que les autres commandes intégrées (la console
  fait l'action elle-même et contrôle chaque accès). Risque restant : un
  défaut de lecture de `gix` face à un `.git` piégé, limité par la
  protection de `.git` en écriture (`ALWAYS_PROTECTED`).
- Les `trusted git-*` restent possibles pour qui veut la sortie exacte de
  git dans le conteneur ; ils ne sont plus nécessaires pour lire.

## D6.2 — Ordre des phases suivantes

- **Décision (2026-12-05)** : phase 6 git en lecture, phase 7 outils Read
  et Edit du harness (D5.11), phase 8 sondes (D6.3). L'état des lieux
  final devient `09-final.md`. Plan mis à jour dans
  [README.md](../README.md#les-phases).

## D6.3 — Code arbitraire de l'agent (sondes) : base

- **Contexte** : exécuter du code écrit par l'agent (sondes, inspection en
  profondeur) est utile, mais ce code n'est relu par personne et peut être
  hostile (injection de prompt). L'approbation humaine de `trusted.toml`
  ne s'applique pas : la garantie doit venir de l'isolation seule.
- **Décision (2026-12-05)** : base retenue, à détailler en phase 8 :
  - le moteur de conteneurs existant, un conteneur neuf par appel, détruit
    après ;
  - pas de réseau ; aucune variable d'environnement de l'hôte ; aucun
    montage hors du dépôt ;
  - dépôt monté en lecture seule, fichiers sensibles recouverts, `/tmp`
    éphémère ;
  - délai, limites de CPU, de mémoire et de processus ; sortie masquée et
    bornée ;
  - capacité activée une fois par l'humain dans `la-console.toml` (il
    approuve la capacité, pas chaque code) ;
  - environnement d'exécution renforcé (gVisor ou micro-VM) en option.
- **Risques acceptés à confirmer en phase 8** : un secret dans un fichier
  non classé sensible est lisible (comme avec `cat`) ; une faille du noyau
  ou du moteur de conteneurs.

## D6.4 — WebAssembly

- **Décision (2026-12-05)** : gardé en tête pour la phase 8. Isolation
  forte dans le processus de la console, sans moteur, sur tous les OS ;
  limites : peu de langages, pas d'accès aux dépendances natives du
  projet.

## D6.5 — Commandes intégrées dans le conteneur

- **Contexte** : faire tourner aussi les commandes intégrées dans le
  conteneur ajouterait une seconde barrière en cas de défaut du resolver.
- **Décision (2026-12-05)** : non, on garde le modèle actuel. Le coût est
  trop élevé : moteur obligatoire, latence (10 à 50 fois plus lent),
  lenteur des fichiers partagés sous macOS, deux binaires et un relais ;
  aucun contrôle de la console ne serait supprimé. La garantie reste
  portée par le resolver et ses tests (évasion, proptests, mutants).
- Alternative évoquée, non retenue pour l'instant : enfermer le processus
  de la console par l'OS (Landlock, Seatbelt, AppContainer).
