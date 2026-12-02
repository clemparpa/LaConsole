# Décisions — phase 1 (Lire)

Référence : [état des lieux 01](../etat-des-lieux/01-depart.md),
[spec des phases](../README.md#phase-1--lire).

Statut : **en attente d'arbitrage**. Aucune implémentation de la phase 1 ne
commence avant que toutes les décisions ci-dessous soient tranchées.

## D1.1 — Liste par défaut des fichiers sensibles

- **Contexte** : aujourd'hui, aucune liste par défaut. Sans `--sensibles-file`,
  `.env` est lisible.
- **Options** :
  - A. Liste courte : `.env*`, clés privées.
  - B. Liste large : A + identifiants de gestionnaires de paquets et de
    cloud.
  - C. Pas de liste par défaut, configuration obligatoire.
- **Recommandation** : **B**, intégrée au binaire, impossible à vider (le repo
  peut seulement ajouter). Proposition de contenu :
  - `.env`, `.env.*` (sauf `.env.example`, `.env.sample`, `.env.template` ?) ;
  - `*.pem`, `*.key`, `*.p12`, `*.pfx`, `id_rsa*`, `id_ed25519*`, `id_ecdsa*` ;
  - `.npmrc`, `.yarnrc.yml`, `.pypirc`, `.netrc`, `.git-credentials` ;
  - `.aws/`, `.azure/`, `.gcloud/`, `.kube/config`, `.docker/config.json` ;
  - `*.tfstate`, `*.tfvars` ;
  - `secrets.*`, `credentials.*`.
- **Sous-question** : les modèles (`.env.example`) sont-ils lisibles ?
  Recommandation : oui, l'agent en a souvent besoin pour comprendre la config.
- **Décision** : en attente.

## D1.2 — Format des motifs

- **Contexte** : aujourd'hui, une expression régulière par ligne, appliquée au
  chemin relatif, sensible à la casse selon le motif écrit.
- **Options** :
  - A. Garder les expressions régulières.
  - B. Motifs de type `.gitignore` (`*.pem`, `**/secrets/`, `.env*`).
  - C. Les deux, avec un préfixe.
- **Recommandation** : **B**. Plus lisibles, moins d'erreurs, format connu des
  développeurs. Comparaison **toujours insensible à la casse** (macOS et
  Windows ignorent la casse, et un repo Linux reste lisible depuis eux).
- **Décision** : en attente.

## D1.3 — Où le repo complète la liste

- **Contexte** : aujourd'hui, fichier passé en option de ligne de commande
  (`--sensibles-file`), donc à configurer pour chaque lancement.
- **Options** :
  - A. Option de ligne de commande seulement (actuel).
  - B. Fichier de configuration à la racine du repo, versionné (par exemple
    une section de `trusted.toml`, ou un `.la-console.toml`).
  - C. B + option de ligne de commande pour des ajouts locaux.
- **Recommandation** : **C**. Le fichier du repo ne peut qu'**ajouter** des
  motifs (jamais retirer ceux par défaut) : un agent qui le modifierait ne
  pourrait que se restreindre. En phase 1, l'écriture est désactivée de toute
  façon.
- **Sous-question** : nom du fichier. Si `trusted.toml` porte déjà la config
  du repo, une section `[sensitive]` y suffit ; mais en phase 1, `trusted` est
  désactivé. Recommandation : un seul fichier de config du repo pour tout,
  nommé dès maintenant (`la-console.toml` ?), qui contiendra aussi les
  commandes en phase 2.
- **Décision** : en attente.

## D1.4 — Comportement face à un fichier sensible

- **Contexte** : `cat .env` est refusé, mais `grep -r` le lit. Il faut une
  règle unique.
- **Options** :
  - A. Fichier nommé explicitement → refus (`denied`). Parcours récursif
    (`grep -r`, globs) → fichier **ignoré**, avec la mention « N fichiers
    sensibles ignorés » sur stderr.
  - B. Comme A, mais parcours récursif → refus de toute la commande.
  - C. Fichier sensible totalement invisible, y compris pour `ls`.
- **Recommandation** : **A**. `ls` continue d'afficher le **nom** des fichiers
  sensibles : savoir qu'un `.env` existe aide l'agent sans rien révéler de son
  contenu.
- **Décision** : en attente.

## D1.5 — Désactivation des commandes retirées

- **Contexte** : la phase 1 désactive `trusted`, l'écriture et `http`. Leur
  code sera repris dans les phases suivantes.
- **Options** :
  - A. Supprimer le code ; le réécrire ou le restaurer depuis git plus tard.
  - B. Le retirer de la table des commandes : le code reste, mais n'est plus
    accessible. Réponse `denied: commande indisponible`.
  - C. Fonctionnalités Cargo désactivées par défaut (`write`, `trusted`,
    `http`).
  - D. Option de lancement qui les réactive.
- **Recommandation** : **B**. Simple, aucun risque qu'un réglage oublié les
  réactive, et le code reste sous les yeux pour les phases 2 et 4. On écarte
  D : en mode automatique, un réglage qui rouvre l'accès finit par être activé.
- **Décision** : en attente.

## D1.6 — Fichiers à liens multiples (`node_modules` sous pnpm)

- **Contexte** : un fichier avec plusieurs liens est refusé, car il peut
  pointer vers un fichier hors du `root`. Sous pnpm, tout `node_modules` a des
  liens multiples, donc est illisible.
- **Options** :
  - A. Toujours refuser (actuel).
  - B. Autoriser la **lecture** si le fichier est sur le même disque que le
    `root` ; toujours refuser l'**écriture** (phase 4).
  - C. Autoriser la lecture seulement sous `node_modules/`.
- **Recommandation** : **B**. Le risque visé (lien vers un secret hors du
  `root`) suppose que quelqu'un ait créé ce lien ; l'agent ne peut pas le
  faire tant que l'écriture et `trusted` sont désactivés, et la liste des
  fichiers sensibles s'applique toujours au nom.
- **Décision** : en attente.

## D1.7 — Fichiers trop gros dans un `grep` récursif

- **Contexte** : un seul fichier de plus de 1 Mio fait échouer toute la
  recherche.
- **Options** :
  - A. Ignorer le fichier, mention « ignoré : trop gros » sur stderr.
  - B. Lire seulement le premier Mio.
  - C. Échec (actuel).
- **Recommandation** : **A** pour le récursif ; un fichier nommé
  explicitement garde l'erreur actuelle.
- **Sous-question** : ignorer aussi par défaut `node_modules/`, `.git/`,
  `dist/`, `target/` en récursif (comme `ripgrep`) ? Recommandation : oui,
  sauf si le chemin est demandé explicitement.
- **Décision** : en attente.

## D1.8 — Correction de la course entre vérification et ouverture

- **Contexte** : le chemin est vérifié, puis ouvert ; entre les deux, un lien
  peut être remplacé.
- **Options** :
  - A. Crate `cap-std` (Bytecode Alliance) : ouverture relative à un dossier
    racine, pas d'évasion possible, macOS et Windows.
  - B. Ouverture relative écrite à la main (`openat` et équivalent Windows).
- **Recommandation** : **A**. Code éprouvé, multiplateforme, pas d'`unsafe`
  chez nous. À vérifier : poids des dépendances et compatibilité avec la
  détection des liens.
- **Décision** : en attente.

## D1.9 — Masquage des secrets

- **Contexte** : le masquage des valeurs déclarées (`--secrets-file`) se
  contourne par transformation et n'est pas appliqué aux messages d'erreur.
- **Options** :
  - A. Le garder comme **filet**, l'appliquer aussi aux erreurs, et
    documenter qu'il ne garantit rien.
  - B. Le retirer : la vraie protection est la liste des fichiers sensibles.
- **Recommandation** : **A**.
- **Décision** : en attente.

## D1.10 — Noms réservés Windows

- **Contexte** : `CON`, `NUL`, `COM1`…, et les noms finissant par un point ou
  une espace, sont interprétés ou tronqués par Windows.
- **Options** :
  - A. Refuser ces noms sur toutes les plateformes.
  - B. Les refuser seulement sur Windows.
- **Recommandation** : **A**. Comportement identique partout, et un repo
  partagé entre Mac et Windows ne devrait pas en contenir.
- **Décision** : en attente.

## D1.11 — Repo de démonstration

- **Contexte** : la phase se clôt par une démo sur Windows et macOS.
- **Options** :
  - A. Un repo piège construit pour l'occasion (`.env`, clés, liens, gros
    fichiers, noms réservés), versionné dans les tests.
  - B. A + un vrai projet de tes utilisateurs.
- **Recommandation** : **B**. Lequel ?
- **Décision** : en attente.

## Correctifs sans décision

Ces points paraissent évidents. Ils seront faits sans arbitrage sauf
objection :

- `grep` récursif et globs passent par le contrôle des fichiers sensibles,
  via un point d'accès unique aux fichiers (ouverture directe interdite
  ailleurs, contrôlée par `clippy`).
- Les globs ne peuvent pas sortir du `root` : refus avant toute expansion.
- Fichiers spéciaux (FIFO, sockets, périphériques) refusés à l'ouverture.
- Une entrée non UTF-8 produit une réponse d'erreur au lieu d'arrêter la
  console.
- Corriger la cible de fuzz périmée et le job de mutation : nightly vert.
- Chaque défaut de lecture de l'état des lieux 01 devient un test de
  non-régression avant sa correction.

## Actions qui te reviennent

- Protéger la branche `main` sur GitHub (réglage d'administration).
- Choisir une licence.
